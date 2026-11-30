use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::process::{Pid, Signal, kill_process_group};
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use wait_timeout::ChildExt;

pub const DEFAULT_MAX_OUTPUT_BYTES: u64 = 1 << 20;

struct Output<R> {
    reader: R,
    bytes: Vec<u8>,
    eof: bool,
}

impl<R: Read + AsFd> Output<R> {
    fn new(reader: R) -> io::Result<Self> {
        fcntl_setfl(&reader, fcntl_getfl(&reader)? | OFlags::NONBLOCK)?;
        Ok(Self {
            reader,
            bytes: Vec::new(),
            eof: false,
        })
    }

    fn drain_chunk(&mut self, limit: u64, description: &str) -> Result<(), String> {
        if self.eof {
            return Ok(());
        }
        let mut buffer = [0; 8192];
        match self.reader.read(&mut buffer) {
            Ok(0) => self.eof = true,
            Ok(n) => {
                if (self.bytes.len() as u64).saturating_add(n as u64) > limit {
                    return Err(format!("{description} output exceeded {limit} bytes"));
                }
                self.bytes.extend_from_slice(&buffer[..n]);
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) => {}
            Err(error) => return Err(format!("read {description} output: {error}")),
        }
        Ok(())
    }
}

fn remaining(start: Instant, timeout: Duration, description: &str) -> Result<Duration, String> {
    timeout
        .checked_sub(start.elapsed())
        .filter(|duration| !duration.is_zero())
        .ok_or_else(|| format!("{description} timed out after {} ms", timeout.as_millis()))
}

fn collect_output(
    child: &mut Child,
    start: Instant,
    timeout: Duration,
    limit: u64,
    description: &str,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>), String> {
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("{description} stdout pipe was not created"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| format!("{description} stderr pipe was not created"))?;
    let mut stdout =
        Output::new(stdout).map_err(|error| format!("configure {description} stdout: {error}"))?;
    let mut stderr =
        Output::new(stderr).map_err(|error| format!("configure {description} stderr: {error}"))?;
    let stdout_description = format!("{description} stdout");
    let stderr_description = format!("{description} stderr");
    // A descendant can inherit either pipe even after the direct child exits.
    // Poll both pipes under one deadline; never join a potentially blocked reader.
    while !stdout.eof || !stderr.eof {
        let duration = remaining(start, timeout, description)?;
        let timespec = Timespec::try_from(duration)
            .map_err(|error| format!("{description} timeout: {error}"))?;
        let mut fds = [
            PollFd::new(&stdout.reader, PollFlags::IN),
            PollFd::new(&stderr.reader, PollFlags::IN),
        ];
        let active = match (stdout.eof, stderr.eof) {
            (true, _) => &mut fds[1..],
            (_, true) => &mut fds[..1],
            _ => &mut fds[..],
        };
        match poll(active, Some(&timespec)) {
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(format!("poll {description} output: {error}")),
        }
        stdout.drain_chunk(limit, &stdout_description)?;
        stderr.drain_chunk(limit, &stderr_description)?;
    }

    let duration = remaining(start, timeout, description)?;
    let status = child
        .wait_timeout(duration)
        .map_err(|error| format!("wait for {description}: {error}"))?
        .ok_or_else(|| format!("{description} timed out after {} ms", timeout.as_millis()))?;
    Ok((status, stdout.bytes, stderr.bytes))
}

fn run_bounded_impl(
    mut command: Command,
    timeout: Duration,
    max_output_bytes: u64,
    description: &str,
    require_success: bool,
) -> Result<String, String> {
    let start = Instant::now();
    let mut child = command
        .process_group(0)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("start {description}: {error}"))?;
    let (status, stdout, stderr) =
        match collect_output(&mut child, start, timeout, max_output_bytes, description) {
            Ok(output) => output,
            Err(error) => {
                // The leader has not been reaped. Kill the group before reaping so
                // descendants holding inherited pipes are also stopped.
                let _ = kill_process_group(Pid::from_child(&child), Signal::KILL);
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
    if require_success && !status.success() {
        return Err(format!(
            "{description} exited with {status}: {}",
            String::from_utf8_lossy(&stderr).trim()
        ));
    }
    String::from_utf8(stdout)
        .map_err(|error| format!("{description} output was not UTF-8: {error}"))
}

pub fn run_bounded(
    command: Command,
    timeout: Duration,
    max_output_bytes: u64,
    description: &str,
) -> Result<String, String> {
    run_bounded_impl(command, timeout, max_output_bytes, description, true)
}

pub fn run_bounded_allow_failure(
    command: Command,
    timeout: Duration,
    max_output_bytes: u64,
    description: &str,
) -> Result<String, String> {
    run_bounded_impl(command, timeout, max_output_bytes, description, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissive_mode_returns_stdout_from_nonzero_exit() {
        let mut command = Command::new("sh");
        let _command = command.args(["-c", "printf useful; exit 2"]);
        let output =
            run_bounded_allow_failure(command, Duration::from_secs(1), 1024, "nonzero command")
                .expect("nonzero status should be permitted");
        assert_eq!(output, "useful");
    }

    #[test]
    fn returns_stdout() {
        let mut command = Command::new("sh");
        let _command = command.args(["-c", "printf hello"]);
        let output = run_bounded(command, Duration::from_secs(1), 1024, "test command")
            .expect("command should succeed");
        assert_eq!(output, "hello");
    }

    #[test]
    fn enforces_timeout() {
        let mut command = Command::new("sh");
        let _command = command.args(["-c", "sleep 1"]);
        let error = run_bounded(command, Duration::from_millis(10), 1024, "slow command")
            .expect_err("command should time out");
        assert!(error.contains("timed out"), "{error}");
    }

    #[test]
    fn inherited_pipe_cannot_extend_deadline() {
        let mut command = Command::new("sh");
        let _command = command.args(["-c", "sleep 3 & exit 0"]);
        let start = Instant::now();
        let error = run_bounded(command, Duration::from_millis(50), 1024, "inherited pipe")
            .expect_err("inherited pipe must time out");
        assert!(error.contains("timed out"), "{error}");
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn enforces_output_limit_without_pipe_deadlock() {
        let mut command = Command::new("sh");
        let _command = command.args(["-c", "yes x | head -c 4096"]);
        let error = run_bounded(command, Duration::from_secs(1), 128, "large command")
            .expect_err("command should exceed output cap");
        assert!(error.contains("exceeded 128 bytes"), "{error}");
    }
}
