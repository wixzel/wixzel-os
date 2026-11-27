//! Message transport shared by `capd`, its clients and providers.
//!
//! Every message is one `SOCK_SEQPACKET` packet holding one JSON document, so
//! there's no framing to get wrong. Handles (open file descriptors) travel in
//! the same packet as `SCM_RIGHTS`, so they always arrive with the message
//! they belong to (ADR-0007).

use std::io::{self, IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::time::Duration;

use rustix::net::{
    self, AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, SocketAddrUnix, SocketFlags, SocketType, sockopt,
};

/// Largest message accepted, in bytes.
pub const MAX_MESSAGE: usize = 64 * 1024;
/// Most handles accepted with one message.
pub const MAX_HANDLES: usize = 8;

/// One received message and the handles that came with it.
#[derive(Debug)]
pub struct Message {
    pub bytes: Vec<u8>,
    pub handles: Vec<OwnedFd>,
}

/// Credentials of the process at the other end of a socket, from the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Peer {
    pub pid: i32,
    pub uid: u32,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

/// Sends one message with its handles.
pub fn send(sock: impl AsFd, bytes: &[u8], handles: &[BorrowedFd<'_>]) -> io::Result<()> {
    if bytes.len() > MAX_MESSAGE {
        return Err(invalid("message too large"));
    }
    if handles.len() > MAX_HANDLES {
        return Err(invalid("too many handles"));
    }
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MAX_HANDLES))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if !handles.is_empty() && !control.push(SendAncillaryMessage::ScmRights(handles)) {
        return Err(invalid("too many handles"));
    }
    let sent = net::sendmsg(
        sock,
        &[IoSlice::new(bytes)],
        &mut control,
        SendFlags::NOSIGNAL,
    )?;
    if sent != bytes.len() {
        return Err(invalid("short send"));
    }
    Ok(())
}

/// Receives one message. Returns `None` when the other end has closed.
pub fn recv(sock: impl AsFd) -> io::Result<Option<Message>> {
    let mut bytes = vec![0; MAX_MESSAGE + 1];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MAX_HANDLES))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let got = net::recvmsg(
        sock,
        &mut [IoSliceMut::new(&mut bytes)],
        &mut control,
        RecvFlags::CMSG_CLOEXEC,
    )?;
    let mut handles = Vec::new();
    for message in control.drain() {
        if let RecvAncillaryMessage::ScmRights(fds) = message {
            handles.extend(fds);
        }
    }
    // Any handles received with an oversized message are closed on return.
    if got.bytes > MAX_MESSAGE || got.flags.contains(net::ReturnFlags::CTRUNC) {
        return Err(invalid("message too large"));
    }
    if got.bytes == 0 && handles.is_empty() {
        return Ok(None);
    }
    bytes.truncate(got.bytes);
    Ok(Some(Message { bytes, handles }))
}

fn new_socket() -> io::Result<OwnedFd> {
    Ok(net::socket_with(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    )?)
}

/// Binds and listens on a socket at `path`.
pub fn listen(path: &Path) -> io::Result<OwnedFd> {
    let sock = new_socket()?;
    net::bind(&sock, &SocketAddrUnix::new(path)?)?;
    net::listen(&sock, 64)?;
    Ok(sock)
}

/// Accepts one connection.
pub fn accept(listener: impl AsFd) -> io::Result<OwnedFd> {
    Ok(net::accept_with(listener, SocketFlags::CLOEXEC)?)
}

/// Connects to the socket at `path`.
pub fn connect(path: &Path) -> io::Result<OwnedFd> {
    let sock = new_socket()?;
    net::connect(&sock, &SocketAddrUnix::new(path)?)?;
    Ok(sock)
}

/// A connected pair of sockets, used to talk to a provider.
pub fn pair() -> io::Result<(OwnedFd, OwnedFd)> {
    Ok(net::socketpair(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    )?)
}

/// Makes `recv` fail with `WouldBlock` after `timeout`.
pub fn set_recv_timeout(sock: impl AsFd, timeout: Duration) -> io::Result<()> {
    Ok(sockopt::set_socket_timeout(
        sock,
        sockopt::Timeout::Recv,
        Some(timeout),
    )?)
}

/// The kernel's record of who is at the other end of `sock`.
pub fn peer(sock: impl AsFd) -> io::Result<Peer> {
    let cred = sockopt::socket_peercred(sock)?;
    Ok(Peer {
        pid: cred.pid.as_raw_nonzero().get(),
        uid: cred.uid.as_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd;

    #[test]
    fn message_and_handles_arrive_together() {
        let (a, b) = pair().unwrap();
        let (extra, _keep) = pair().unwrap();
        send(&a, b"{\"hello\":1}", &[extra.as_fd()]).unwrap();
        let got = recv(&b).unwrap().unwrap();
        assert_eq!(got.bytes, b"{\"hello\":1}");
        assert_eq!(got.handles.len(), 1);
    }

    #[test]
    fn oversized_messages_are_refused() {
        let (a, _b) = pair().unwrap();
        assert!(send(&a, &vec![b' '; MAX_MESSAGE + 1], &[]).is_err());
    }

    #[test]
    fn closed_peer_reads_as_none() {
        let (a, b) = pair().unwrap();
        drop(a);
        assert!(recv(&b).unwrap().is_none());
    }

    #[test]
    fn peer_credentials_are_ours() {
        let (a, _b) = pair().unwrap();
        let me = peer(&a).unwrap();
        assert_eq!(me.uid, rustix::process::getuid().as_raw());
        assert_eq!(me.pid, rustix::process::getpid().as_raw_nonzero().get());
    }
}
