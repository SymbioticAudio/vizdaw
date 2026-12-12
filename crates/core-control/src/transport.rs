//! The socket types the server and client use: the standard Unix domain
//! socket on Unix, and on Windows an AF_UNIX socket (Windows 10 1803 and
//! later) through `uds_windows`. Both offer what the control channel
//! uses: `bind`, `accept`, `connect`, `set_nonblocking`, `try_clone`,
//! `set_read_timeout`, `set_write_timeout`, `shutdown`, `Read` and
//! `Write`.

/// The listening socket.
#[cfg(unix)]
pub type Listener = std::os::unix::net::UnixListener;
/// The listening socket.
#[cfg(windows)]
pub type Listener = uds_windows::UnixListener;

/// A connection.
#[cfg(unix)]
pub type Stream = std::os::unix::net::UnixStream;
/// A connection.
#[cfg(windows)]
pub type Stream = uds_windows::UnixStream;

/// A connection's raw descriptor, as [`crate::server::PeerHook`] takes
/// it: a file descriptor on Unix, a socket on Windows.
#[cfg(unix)]
pub type RawPeer = std::os::fd::RawFd;
/// A connection's raw descriptor, as [`crate::server::PeerHook`] takes
/// it: a file descriptor on Unix, a socket on Windows.
#[cfg(windows)]
pub type RawPeer = std::os::windows::io::RawSocket;

/// `stream`'s raw descriptor.
#[cfg(unix)]
pub fn raw_peer(stream: &Stream) -> RawPeer {
    std::os::fd::AsRawFd::as_raw_fd(stream)
}

/// `stream`'s raw descriptor.
#[cfg(windows)]
pub fn raw_peer(stream: &Stream) -> RawPeer {
    std::os::windows::io::AsRawSocket::as_raw_socket(stream)
}
