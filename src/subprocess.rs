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
    Spawn(io::Error),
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

    pub fn spawn_not_found(&self) -> bool {
        matches!(&self.failure, Failure::Spawn(error) if error.kind() == io::ErrorKind::NotFound)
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
            Failure::Io(error) | Failure::Spawn(error) => write!(formatter, "{context}: {error}"),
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
            Failure::Io(error) | Failure::Spawn(error) => Some(error),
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

struct Output<'a, R> {
    reader: R,
    bytes: &'a mut Vec<u8>,
    eof: bool,
}

impl<'a, R: Read + AsFd> Output<'a, R> {
    fn new(reader: R, bytes: &'a mut Vec<u8>) -> io::Result<Self> {
        fcntl_setfl(&reader, fcntl_getfl(&reader)? | OFlags::NONBLOCK)?;
        Ok(Self {
            reader,
            bytes,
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
                let available = usize::try_from(limit.saturating_sub(self.bytes.len() as u64))
                    .unwrap_or(usize::MAX);
                let captured = n.min(available);
                self.bytes.extend_from_slice(&buffer[..captured]);
                if captured < n {
                    return Err(CommandError::new(description, Failure::OutputLimit(limit)));
                }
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
    pipes: &mut CapturedPipes,
) -> Result<ExitStatus, CommandError> {
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| CommandError::new(&format!("{description} stdout"), Failure::MissingPipe))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| CommandError::new(&format!("{description} stderr"), Failure::MissingPipe))?;
    let mut stdout = Output::new(stdout, &mut pipes.stdout)
        .map_err(|error| CommandError::io(format!("configure {description} stdout"), error))?;
    let mut stderr = Output::new(stderr, &mut pipes.stderr)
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
    child
        .wait_timeout(duration)
        .map_err(|error| CommandError::io(format!("wait for {description}"), error))?
        .ok_or_else(|| CommandError::new(description, Failure::Timeout(timeout)))
}

#[derive(Default)]
struct CapturedPipes {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

struct Capture {
    pipes: CapturedPipes,
    status: Result<ExitStatus, CommandError>,
}

fn run_capture(
    mut command: Command,
    timeout: Duration,
    max_output_bytes: u64,
    description: &str,
) -> Result<Capture, CommandError> {
    let start = Instant::now();
    let mut child = command
        .process_group(0)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            CommandError::new(&format!("start {description}"), Failure::Spawn(error))
        })?;
    let mut pipes = CapturedPipes::default();
    let status = collect_output(
        &mut child,
        start,
        timeout,
        max_output_bytes,
        description,
        &mut pipes,
    );
    if status.is_err() {
        // The leader has not been reaped. Kill the group before reaping so
        // descendants holding inherited pipes are also stopped.
        let _ = kill_process_group(Pid::from_child(&child), Signal::KILL);
        let _ = child.kill();
        let _ = child.wait();
    }
    Ok(Capture { pipes, status })
}

pub fn run_bounded_output(
    command: Command,
    timeout: Duration,
    max_output_bytes: u64,
    description: &str,
) -> Result<CommandOutput, CommandError> {
    let Capture { pipes, status } = run_capture(command, timeout, max_output_bytes, description)?;
    Ok(CommandOutput {
        status: status?,
        stdout: pipes.stdout,
        stderr: pipes.stderr,
    })
}

/// Captured stdout prefix and the independent command completion result.
/// Consumers must only commit complete, validated records from the prefix.
/// A timeout, byte cap or nonzero exit never discards already captured bytes.
#[derive(Debug)]
pub struct CommandPrefix {
    pub stdout: Vec<u8>,
    pub completion: Result<(), CommandError>,
}

pub fn run_bounded_prefix(
    command: Command,
    timeout: Duration,
    max_output_bytes: u64,
    description: &str,
) -> Result<CommandPrefix, CommandError> {
    let Capture { pipes, status } = run_capture(command, timeout, max_output_bytes, description)?;
    let completion = match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(CommandError::new(
            description,
            Failure::Exit {
                status,
                stderr: String::from_utf8_lossy(&pipes.stderr).trim().to_owned(),
            },
        )),
        Err(error) => Err(error),
    };
    Ok(CommandPrefix {
        stdout: pipes.stdout,
        completion,
    })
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
    fn distinguishes_missing_executable_from_command_failure() {
        let missing = run_bounded(
            Command::new("/nonexistent/rsle-test-command"),
            Duration::from_secs(1),
            1024,
            "test",
        )
        .expect_err("missing");
        assert!(missing.spawn_not_found());
        let mut command = Command::new("sh");
        let _args = command.args(["-c", "echo 'not found' >&2; exit 127"]);
        let failed = run_bounded(command, Duration::from_secs(1), 1024, "test").expect_err("exit");
        assert!(!failed.spawn_not_found());
        assert_eq!(failed.exit_code(), Some(127));
    }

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
    fn bounded_prefix_preserves_captured_bytes_on_limit_and_nonzero_exit() {
        let mut command = Command::new("sh");
        let _args = command.args(["-c", "printf 123456789"]);
        let prefix = run_bounded_prefix(command, Duration::from_secs(1), 5, "limited command")
            .expect("spawn");
        assert_eq!(prefix.stdout, b"12345");
        assert!(matches!(
            prefix.completion.expect_err("limited").failure,
            Failure::OutputLimit(5)
        ));

        let mut command = Command::new("sh");
        let _args = command.args(["-c", "printf useful; exit 2"]);
        let prefix = run_bounded_prefix(command, Duration::from_secs(1), 1024, "failed command")
            .expect("spawn");
        assert_eq!(prefix.stdout, b"useful");
        assert_eq!(prefix.completion.expect_err("nonzero").exit_code(), Some(2));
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
