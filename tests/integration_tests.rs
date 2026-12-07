//! End-to-end tests for the push-only exporter.
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tempfile::TempDir;
const EXE: &str = env!("CARGO_BIN_EXE_rs-linux-exporter");
struct Exporter {
    child: Child,
    _dir: TempDir,
}
impl Drop for Exporter {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn spawn_exporter(dir: TempDir) -> Exporter {
    let child = Command::new(EXE)
        .current_dir(dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn exporter");
    Exporter { child, _dir: dir }
}
#[tokio::test]
async fn push_delivers_timestamped_gzip_without_listener() {
    use bytes::Bytes;
    use http_body_util::{BodyExt as _, Empty};
    use hyper::{Method, Response, StatusCode, server::conn::http1, service::service_fn};
    use hyper_util::rt::TokioIo;

    let receiver = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind push receiver");
    let receiver_port = receiver.local_addr().expect("receiver address").port();
    let (send, mut deliveries) = tokio::sync::mpsc::channel(1);
    let receiver_task = tokio::spawn(async move {
        let (connection, _) = receiver.accept().await.expect("accept push");
        let service = service_fn(|request: hyper::Request<hyper::body::Incoming>| {
            let send = send.clone();
            async move {
                let (parts, body) = request.into_parts();
                let body = body.collect().await?.to_bytes();
                let _ = send.try_send((parts, body));
                let mut response = Response::new(Empty::<Bytes>::new());
                *response.status_mut() = StatusCode::NO_CONTENT;
                Ok::<_, hyper::Error>(response)
            }
        });
        http1::Builder::new()
            .keep_alive(false)
            .serve_connection(TokioIo::new(connection), service)
            .await
    });
    let dir = TempDir::new().expect("tempdir");
    let spool = dir.path().join("spool");
    std::fs::write(
        dir.path().join("config.toml"),
        &format!(
            "disabled_datasources = [\"ipmi\", \"conntrack\"]\n\
             push_url = \"http://127.0.0.1:{receiver_port}/api/v1/import/prometheus\"\n\
             push_interval_ms = 1000\n\
             push_timeout_ms = 10000\n\
             push_spill_after_seconds = 10\n\
             push_spool_dir = {spool:?}\n"
        ),
    )
    .expect("write config");
    let exporter = spawn_exporter(dir);
    let (parts, compressed) = tokio::time::timeout(Duration::from_secs(30), deliveries.recv())
        .await
        .expect("push delivery deadline")
        .expect("receiver closed");
    tokio::time::timeout(Duration::from_secs(5), receiver_task)
        .await
        .expect("receiver response deadline")
        .expect("receiver task")
        .expect("send acknowledgement");
    assert_eq!(parts.method, Method::POST);
    let fd_dir = format!("/proc/{}/fd", exporter.child.id());
    let sockets: std::collections::HashSet<_> = std::fs::read_dir(fd_dir)
        .expect("exporter fds")
        .filter_map(Result::ok)
        .filter_map(|entry| std::fs::read_link(entry.path()).ok())
        .filter_map(|path| {
            path.to_str()?
                .strip_prefix("socket:[")?
                .strip_suffix(']')
                .map(str::to_owned)
        })
        .collect();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let table = std::fs::read_to_string(table).expect("TCP table");
        assert!(
            !table.lines().skip(1).any(|line| {
                let fields: Vec<_> = line.split_whitespace().collect();
                fields.get(3) == Some(&"0A")
                    && fields.get(9).is_some_and(|inode| sockets.contains(*inode))
            }),
            "exporter must not listen on TCP"
        );
    }
    assert_eq!(parts.uri.path(), "/api/v1/import/prometheus");
    assert_eq!(parts.headers["content-encoding"], "gzip");
    let mut decoder = flate2::read::GzDecoder::new(compressed.as_ref());
    let mut text = String::new();
    let _read = decoder.read_to_string(&mut text).expect("decode gzip");
    let uptime = text
        .lines()
        .find(|line| line.starts_with("uptime_seconds "))
        .expect("uptime sample");
    let fields: Vec<_> = uptime.split_ascii_whitespace().collect();
    assert_eq!(fields.len(), 3);
    assert!(fields[1].parse::<f64>().expect("uptime") >= 0.0);
    assert!(fields[2].parse::<u64>().expect("timestamp") > 0);
    // Lurkmoar holds the persistent advisory lock for the lifetime of the
    // metrics worker. Successful delivery must not persist payloads or leave
    // an interrupted-write staging file.
    let mut entries = std::fs::read_dir(&spool).expect("read spool directory");
    let lock = entries
        .next()
        .expect("spool lock entry")
        .expect("spool lock");
    assert_eq!(lock.file_name(), ".lurkmoar.lock");
    assert!(lock.file_type().expect("spool lock type").is_file());
    assert!(
        entries.next().is_none(),
        "successful delivery must not write spool data"
    );
}

#[test]
fn unparseable_config_is_fatal() {
    let dir = TempDir::new().expect("tempdir");
    std::fs::write(
        dir.path().join("config.toml"),
        "push_url = [ unterminated\n",
    )
    .expect("write config");

    let output = Command::new(EXE)
        .current_dir(dir.path())
        .output()
        .expect("run exporter");

    assert!(
        !output.status.success(),
        "exporter started despite an unusable config"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Refusing to start"),
        "stderr was {stderr:?}"
    );
}
