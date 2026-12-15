//! Linux frame socket shared by the runtime and its viewers.
use crate::InterfaceLayout;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;

#[derive(Serialize, Deserialize, Debug)]
pub enum FromWorld {
    /// A new ring; its images' descriptors ride along, one per stride.
    Install {
        width: u32,
        height: u32,
        modifier: u64,
        offsets: Vec<u32>,
        strides: Vec<u32>,
    },
    Claim {
        generation: u64,
    },
    Finished {
        generation: u64,
        index: usize,
        layout: Option<InterfaceLayout>,
    },
    Clear,
    /// A read-back frame; the pixels are the message's bytes.
    Shm {
        width: u32,
        height: u32,
    },
}

#[derive(Serialize, Deserialize, Debug)]
pub enum FromView {
    Installed { generation: u64 },
    Claimed { index: Option<usize> },
    Viewport { width: u32, height: u32, scale: f32 },
    Offer { version: u64, modifiers: Vec<u64> },
    Presented,
}

// ─── Framing ────────────────────────────────────────────────────────────────
// A frame is two little-endian lengths, the JSON message and its raw bytes.
// Descriptors are attached to the header's bytes.

const MAX_FDS: usize = 8;

pub fn write_frame(
    socket: &mut UnixStream,
    message: &impl Serialize,
    fds: &[RawFd],
    bytes: &[u8],
) -> std::io::Result<()> {
    let json = serde_json::to_vec(message).map_err(std::io::Error::other)?;
    let mut header = [0u8; 8];
    header[..4].copy_from_slice(&(json.len() as u32).to_le_bytes());
    header[4..].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    send_with_fds(socket, &header, fds)?;
    socket.write_all(&json)?;
    socket.write_all(bytes)?;
    socket.flush()
}

pub fn read_frame<T: for<'de> Deserialize<'de>>(
    socket: &mut UnixStream,
) -> std::io::Result<(T, Vec<OwnedFd>, Vec<u8>)> {
    let mut header = [0u8; 8];
    let fds = recv_with_fds(socket, &mut header)?;
    let json_len = u32::from_le_bytes(header[..4].try_into().unwrap_or_default()) as usize;
    let bytes_len = u32::from_le_bytes(header[4..].try_into().unwrap_or_default()) as usize;
    let mut json = vec![0; json_len];
    socket.read_exact(&mut json)?;
    let mut bytes = vec![0; bytes_len];
    socket.read_exact(&mut bytes)?;
    let message = serde_json::from_slice(&json).map_err(std::io::Error::other)?;
    Ok((message, fds, bytes))
}

fn cmsg_space() -> usize {
    // SAFETY: CMSG_SPACE is pure arithmetic.
    unsafe { libc::CMSG_SPACE((MAX_FDS * size_of::<RawFd>()) as u32) as usize }
}

// Only retry the interrupted syscall. Replaying a whole frame after
// a short read or write would duplicate its descriptors or lose framing.
fn retry_interrupted(mut call: impl FnMut() -> isize) -> std::io::Result<usize> {
    loop {
        let n = call();
        if n >= 0 {
            return Ok(n as usize);
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn send_with_fds(socket: &UnixStream, header: &[u8; 8], fds: &[RawFd]) -> std::io::Result<()> {
    if fds.len() > MAX_FDS {
        return Err(std::io::Error::other("too many descriptors"));
    }
    let mut iov = libc::iovec {
        iov_base: header.as_ptr() as *mut libc::c_void,
        iov_len: header.len(),
    };
    let mut control = vec![0u8; cmsg_space()];
    // SAFETY: an all-zero msghdr is valid; every pointer set below outlives
    // the sendmsg call, and the control buffer is sized by CMSG_SPACE.
    let sent = unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        if !fds.is_empty() {
            let size = std::mem::size_of_val(fds);
            msg.msg_control = control.as_mut_ptr().cast();
            msg.msg_controllen = libc::CMSG_SPACE(size as u32) as _;
            let cmsg = libc::CMSG_FIRSTHDR(&msg);
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(size as u32) as _;
            std::ptr::copy_nonoverlapping(fds.as_ptr(), libc::CMSG_DATA(cmsg).cast(), fds.len());
        }
        retry_interrupted(|| libc::sendmsg(socket.as_raw_fd(), &msg, libc::MSG_NOSIGNAL))?
    };
    match sent {
        n if n == header.len() => Ok(()),
        // The descriptors went with the first byte; the rest is plain.
        n => {
            let mut rest = socket;
            rest.write_all(&header[n..])
        }
    }
}

fn recv_with_fds(socket: &UnixStream, header: &mut [u8; 8]) -> std::io::Result<Vec<OwnedFd>> {
    let mut iov = libc::iovec {
        iov_base: header.as_mut_ptr().cast(),
        iov_len: header.len(),
    };
    let mut control = vec![0u8; cmsg_space()];
    let mut fds = Vec::new();
    // SAFETY: as in `send_with_fds`; each descriptor the kernel hands over is
    // new to this process, so owning it is sound.
    let received = unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = control.len() as _;
        let n = retry_interrupted(|| {
            libc::recvmsg(socket.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC)
        })?;
        if n > 0 {
            let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
            while !cmsg.is_null() {
                if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                    let data = libc::CMSG_DATA(cmsg).cast::<RawFd>();
                    let count = ((*cmsg).cmsg_len as usize - libc::CMSG_LEN(0) as usize)
                        / size_of::<RawFd>();
                    for i in 0..count {
                        fds.push(OwnedFd::from_raw_fd(data.add(i).read_unaligned()));
                    }
                }
                cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
            }
        }
        n
    };
    match received {
        0 => Err(std::io::ErrorKind::UnexpectedEof.into()),
        n => {
            let mut rest = socket;
            rest.read_exact(&mut header[n..])?;
            Ok(fds)
        }
    }
}
