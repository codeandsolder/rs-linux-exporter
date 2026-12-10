use std::sync::OnceLock;

static DEBUG_ENABLED: OnceLock<bool> = OnceLock::new();

fn parse_debug_flag() -> bool {
    std::env::args().any(|arg| arg == "-d" || arg == "--debug")
}

pub fn init() {
    let _ = DEBUG_ENABLED.set(parse_debug_flag());
}

pub fn debug_enabled() -> bool {
    *DEBUG_ENABLED.get_or_init(parse_debug_flag)
}

/// Announce successful initialization to systemd without a listening endpoint.
/// The manager may provide either a pathname or a Linux abstract socket.
pub fn notify_ready() -> std::io::Result<()> {
    if let Some(socket) = std::env::var_os("NOTIFY_SOCKET") {
        send_ready(&socket)?;
    }
    Ok(())
}

fn send_ready(socket: &std::ffi::OsStr) -> std::io::Result<()> {
    use std::os::linux::net::SocketAddrExt as _;
    use std::os::unix::{
        ffi::OsStrExt as _,
        net::{SocketAddr, UnixDatagram},
    };
    let address = match socket.as_bytes().strip_prefix(b"@") {
        Some(name) => SocketAddr::from_abstract_name(name)?,
        None => SocketAddr::from_pathname(socket)?,
    };
    let _sent = UnixDatagram::unbound()?.send_to_addr(b"READY=1", &address)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::send_ready;
    use std::os::linux::net::SocketAddrExt as _;
    use std::os::unix::net::{SocketAddr, UnixDatagram};
    use std::time::Duration;

    #[test]
    fn announces_readiness_to_pathname_and_abstract_systemd_sockets() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("notify.sock");
        let name = format!("rs-linux-exporter-ready-{}", std::process::id());
        let abstract_address = SocketAddr::from_abstract_name(name.as_bytes())?;
        let abstract_name = format!("@{name}");
        for (socket, address) in [
            (UnixDatagram::bind(&path)?, path.as_os_str()),
            (
                UnixDatagram::bind_addr(&abstract_address)?,
                std::ffi::OsStr::new(&abstract_name),
            ),
        ] {
            socket.set_read_timeout(Some(Duration::from_secs(1)))?;
            send_ready(address)?;
            let mut message = [0; 32];
            let read = socket.recv(&mut message)?;
            assert_eq!(&message[..read], b"READY=1");
        }
        Ok(())
    }
}
