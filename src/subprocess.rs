use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::process::{Pid, Signal, kill_process_group};
use std::fmt;
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::string::FromUtf8Error;
use std::time::{Duration, Instant};
use wait_timeout::ChildExt;

pub const DEFAULT_MAX_OUTPUT_BYTES: u64 = 1 << 20;

#[derive(Debug)]
enum Failure {
    Io(io::Error),
    Timeout(Duration),
    OutputLimit(u64),
    MissingPipe,
    InvalidUtf8(FromUtf8Error),
    Exit { status: ExitStatus, stderr: String },
}

/// A failed command retains its exit status and underlying I/O/decoding cause.
#[derive(Debug)]
pub struct CommandError {
    context: String,
    failure: Failure,
}

impl CommandError {
    fn new(context: &str, failure: Failure) -> Self {
        Self {
            context: context.to_owned(),
            failure,
        }
    }

    fn io(context: String, error: impl Into<io::Error>) -> Self {
        Self {
            context,
            failure: Failure::Io(error.into()),
        }
    }

    pub fn exit_code(&self) -> Option<i32> {
        match &self.failure {
            Failure::Exit { status, .. } => status.code(),
            _ => None,
        }
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let context = &self.context;
        match &self.failure {
            Failure::Io(error) => write!(formatter, "{context}: {error}"),
            Failure::Timeout(timeout) => write!(
                formatter,
                "{context} timed out after {} ms",
                timeout.as_millis()
            ),
            Failure::OutputLimit(limit) => {
                write!(formatter, "{context} output exceeded {limit} bytes")
            }
            Failure::MissingPipe => write!(formatter, "{context} pipe was not created"),
            Failure::InvalidUtf8(error) => {
                write!(formatter, "{context} output was not UTF-8: {error}")
            }
            Failure::Exit { status, stderr } => {
                write!(formatter, "{context} exited with {status}: {stderr}")
            }
        }
    }
}

impl std::error::Error for CommandError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.failure {
            Failure::Io(error) => Some(error),
            Failure::InvalidUtf8(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct CommandOutput {
    pub status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl CommandOutput {
    pub fn into_exit_error(self, description: &str) -> CommandError {
        CommandError::new(
            description,
            Failure::Exit {
                status: self.status,
                stderr: String::from_utf8_lossy(&self.stderr).trim().to_owned(),
            },
        )
    }

    pub fn into_stdout(self, description: &str) -> Result<String, CommandError> {
        String::from_utf8(self.stdout)
            .map_err(|error| CommandError::new(description, Failure::InvalidUtf8(error)))
    }
}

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

    fn drain_chunk(&mut self, limit: u64, description: &str) -> Result<(), CommandError> {
        if self.eof {
            return Ok(());
        }
        let mut buffer = [0; 8192];
        match self.reader.read(&mut buffer) {
            Ok(0) => self.eof = true,
            Ok(n) => {
                if (self.bytes.len() as u64).saturating_add(n as u64) > limit {
                    return Err(CommandError::new(description, Failure::OutputLimit(limit)));
                }
                self.bytes.extend_from_slice(&buffer[..n]);
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) => {}
            Err(error) => {
                return Err(CommandError::io(
                    format!("read {description} output"),
                    error,
                ));
            }
        }
        Ok(())
    }
}

fn remaining(
    start: Instant,
    timeout: Duration,
    description: &str,
) -> Result<Duration, CommandError> {
    timeout
        .checked_sub(start.elapsed())
        .filter(|duration| !duration.is_zero())
        .ok_or_else(|| CommandError::new(description, Failure::Timeout(timeout)))
}

fn collect_output(
    child: &mut Child,
    start: Instant,
    timeout: Duration,
    limit: u64,
    description: &str,
) -> Result<CommandOutput, CommandError> {
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| CommandError::new(&format!("{description} stdout"), Failure::MissingPipe))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| CommandError::new(&format!("{description} stderr"), Failure::MissingPipe))?;
    let mut stdout = Output::new(stdout)
        .map_err(|error| CommandError::io(format!("configure {description} stdout"), error))?;
    let mut stderr = Output::new(stderr)
        .map_err(|error| CommandError::io(format!("configure {description} stderr"), error))?;
    let stdout_description = format!("{description} stdout");
    let stderr_description = format!("{description} stderr");
    // A descendant can inherit either pipe even after the direct child exits.
    // Poll both pipes under one deadline; never join a potentially blocked reader.
    while !stdout.eof || !stderr.eof {
        let duration = remaining(start, timeout, description)?;
        let timespec = Timespec::try_from(duration).map_err(|error| {
            CommandError::io(format!("{description} timeout"), io::Error::other(error))
        })?;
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
            Err(error) => {
                return Err(CommandError::io(
                    format!("poll {description} output"),
                    error,
                ));
            }
        }
        stdout.drain_chunk(limit, &stdout_description)?;
        stderr.drain_chunk(limit, &stderr_description)?;
    }

    let duration = remaining(start, timeout, description)?;
    let status = child
        .wait_timeout(duration)
        .map_err(|error| CommandError::io(format!("wait for {description}"), error))?
        .ok_or_else(|| CommandError::new(description, Failure::Timeout(timeout)))?;
    Ok(CommandOutput {
        status,
        stdout: stdout.bytes,
        stderr: stderr.bytes,
    })
}

pub fn run_bounded_output(
    mut command: Command,
    timeout: Duration,
    max_output_bytes: u64,
    description: &str,
) -> Result<CommandOutput, CommandError> {
    let start = Instant::now();
    let mut child = command
        .process_group(0)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| CommandError::io(format!("start {description}"), error))?;
    match collect_output(&mut child, start, timeout, max_output_bytes, description) {
        Ok(output) => Ok(output),
        Err(error) => {
            // The leader has not been reaped. Kill the group before reaping so
            // descendants holding inherited pipes are also stopped.
            let _ = kill_process_group(Pid::from_child(&child), Signal::KILL);
            let _ = child.kill();
            let _ = child.wait();
            Err(error)
        }
    }
}

pub fn run_bounded(
    command: Command,
    timeout: Duration,
    max_output_bytes: u64,
    description: &str,
) -> Result<String, CommandError> {
    let output = run_bounded_output(command, timeout, max_output_bytes, description)?;
    if !output.status.success() {
        return Err(output.into_exit_error(description));
    }
    output.into_stdout(description)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_retains_stdout_and_exit_status() {
        let mut command = Command::new("sh");
        let _command = command.args(["-c", "printf useful; exit 2"]);
        let output = run_bounded_output(command, Duration::from_secs(1), 1024, "nonzero command")
            .expect("nonzero status should be permitted");
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(
            output.into_stdout("nonzero command").expect("valid text"),
            "useful"
        );
    }

    #[test]
    fn exit_status_is_not_inferred_from_error_text() {
        let mut command = Command::new("sh");
        let _command = command.args(["-c", "printf 'timed out' >&2; exit 2"]);
        let error = run_bounded(command, Duration::from_secs(1), 1024, "test command")
            .expect_err("nonzero exit");
        assert_eq!(error.exit_code(), Some(2));

        let command = Command::new("/nonexistent/rsle-test-command");
        let error = run_bounded(
            command,
            Duration::from_secs(1),
            1024,
            "exited with status 1",
        )
        .expect_err("missing command");
        assert_eq!(error.exit_code(), None);
        assert!(std::error::Error::source(&error).is_some());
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
        assert!(matches!(error.failure, Failure::Timeout(_)), "{error}");
    }

    #[test]
    fn inherited_pipe_cannot_extend_deadline() {
        let mut command = Command::new("sh");
        let _command = command.args(["-c", "sleep 3 & exit 0"]);
        let start = Instant::now();
        let error = run_bounded(command, Duration::from_millis(50), 1024, "inherited pipe")
            .expect_err("inherited pipe must time out");
        assert!(matches!(error.failure, Failure::Timeout(_)), "{error}");
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn enforces_output_limit_without_pipe_deadlock() {
        let mut command = Command::new("sh");
        let _command = command.args(["-c", "yes x | head -c 4096"]);
        let error = run_bounded(command, Duration::from_secs(1), 128, "large command")
            .expect_err("command should exceed output cap");
        assert!(
            matches!(error.failure, Failure::OutputLimit(128)),
            "{error}"
        );
    }
}
