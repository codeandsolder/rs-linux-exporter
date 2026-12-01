use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with};
use std::path::Path;

/// Probe a Unix stream listener without waiting for space in its accept queue.
/// Return the original errno so callers can distinguish busy from stale paths.
pub fn probe(path: &Path) -> rustix::io::Result<()> {
    let socket = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
        None,
    )?;
    connect(&socket, &SocketAddrUnix::new(path)?)
}

#[cfg(test)]
pub fn saturated_listener(path: &Path) -> (rustix::fd::OwnedFd, std::os::unix::net::UnixStream) {
    let listener = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC,
        None,
    )
    .expect("listener");
    let address = SocketAddrUnix::new(path).expect("address");
    rustix::net::bind(&listener, &address).expect("bind");
    rustix::net::listen(&listener, 0).expect("zero backlog");
    let peer = std::os::unix::net::UnixStream::connect(path).expect("fill backlog");
    (listener, peer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::io::Errno;

    #[test]
    fn distinguishes_missing_busy_and_stale_sockets() {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("socket");
        assert_eq!(probe(&path), Err(Errno::NOENT));
        let (listener, peer) = saturated_listener(&path);
        assert_eq!(probe(&path), Err(Errno::AGAIN));
        drop(peer);
        drop(listener);
        assert_eq!(probe(&path), Err(Errno::CONNREFUSED));
    }
}
