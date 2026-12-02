//! The connected peer of the Co-Producer socket on Linux: its
//! credentials from `getsockopt(SOL_SOCKET, SO_PEERCRED)`, laid out as
//! macOS's audit token (`platform_macos::peer::audit_token`), so the rest
//! of the app reads one shape.
//!
//! Linux has no pid version to go with the pid, so a pid reused after the
//! peer exits is not told apart. It does not matter for who may change a
//! song: no Linux caller is ever known (plan Ruling 8), so the facts read
//! here name only an unverified host, keyed by its path, and the composer
//! is asked.

use std::os::fd::RawFd;

/// The peer's credentials as an audit token: the uid at word 1, the gid
/// at word 2 and the pid at word 5; the rest 0. None for a descriptor that
/// is not a connected local socket.
pub fn peer_token(fd: RawFd) -> Option<[u32; 8]> {
    if fd < 0 {
        return None;
    }
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` is a writable buffer of `len` bytes and `len` a valid
    // pointer to its size, both live for the call; a bad `fd` is reported
    // by the return value, never by touching memory.
    let r = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &mut len,
        )
    };
    if r != 0 || len as usize != std::mem::size_of::<libc::ucred>() || cred.pid <= 0 {
        return None;
    }
    let mut token = [0u32; 8];
    token[1] = cred.uid;
    token[2] = cred.gid;
    token[5] = cred.pid as u32;
    Some(token)
}
