use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use btleplug::api::{AddressType, Central, Peripheral as _};
use btleplug::platform::{Adapter, Peripheral};
use note_sdk::NoteError;
use tokio::runtime::Runtime;
use tokio::time::timeout;

use super::att::{Att, Channel};
use super::{deadline, CLOSE, CONTROL};

pub(super) struct Link {
    att: Att<Socket>,
    peripheral: Peripheral,
}

impl Link {
    pub(super) fn open(
        runtime: &Runtime,
        adapter: Adapter,
        peripheral: Peripheral,
    ) -> Result<Self, NoteError> {
        let local = runtime.block_on(deadline(adapter.adapter_address()))?;
        let properties = runtime
            .block_on(deadline(peripheral.properties()))?
            .ok_or(NoteError::Disconnected)?;
        let local = local.map(Into::into).unwrap_or([0; 6]);
        let address: [u8; 6] = properties.address.into();
        let random = properties.address_type == Some(AddressType::Random);
        let socket = Socket::open(local, address, random)?;
        match Att::open(socket) {
            Ok(att) => Ok(Self { att, peripheral }),
            Err(error) => {
                release(runtime, &peripheral);
                Err(error)
            }
        }
    }

    pub(super) fn max_write(&self) -> u32 {
        self.att.max_write()
    }

    pub(super) fn write(&mut self, _runtime: &Runtime, data: &[u8]) -> Result<(), NoteError> {
        self.att.write(data)
    }

    pub(super) fn receive(
        &mut self,
        _runtime: &Runtime,
        timeout_ms: u32,
    ) -> Result<Option<Vec<u8>>, NoteError> {
        self.att.receive(Duration::from_millis(timeout_ms.into()))
    }

    pub(super) fn info(&mut self, runtime: &Runtime) -> Option<String> {
        let result = self.att.info();
        if self.att.is_closed() {
            release(runtime, &self.peripheral);
        }
        result
    }

    pub(super) fn battery(&mut self, runtime: &Runtime) -> Option<u8> {
        let result = self.att.battery();
        if self.att.is_closed() {
            release(runtime, &self.peripheral);
        }
        result
    }

    pub(super) fn close(self, runtime: &Runtime) {
        drop(self.att);
        release(runtime, &self.peripheral);
    }
}

fn release(runtime: &Runtime, peripheral: &Peripheral) {
    // BlueZ can hold its own reference to the physical link after the socket closes.
    let _ = runtime.block_on(async { timeout(CLOSE, peripheral.disconnect()).await });
}

#[repr(C)]
struct L2Address {
    family: libc::sa_family_t,
    psm: u16,
    address: [u8; 6],
    cid: u16,
    kind: u8,
}

impl L2Address {
    fn le(mut address: [u8; 6], random: bool) -> Self {
        address.reverse();
        Self {
            family: libc::AF_BLUETOOTH as _,
            psm: 0,
            address,
            cid: 4_u16.to_le(),
            kind: if random { 2 } else { 1 },
        }
    }

    fn as_ptr(&self) -> *const libc::sockaddr {
        std::ptr::from_ref(self).cast()
    }
}

struct Socket(OwnedFd);

impl Socket {
    fn open(local: [u8; 6], peer: [u8; 6], random: bool) -> Result<Self, NoteError> {
        // SOCK_SEQPACKET preserves the boundaries of individual ATT PDUs.
        let raw = unsafe {
            libc::socket(
                libc::AF_BLUETOOTH,
                libc::SOCK_SEQPACKET | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                0,
            )
        };
        if raw < 0 {
            return Err(socket_error());
        }
        // socket() returned a new owned descriptor.
        let socket = Self(unsafe { OwnedFd::from_raw_fd(raw) });
        let local = L2Address::le(local, false);
        let dest = L2Address::le(peer, random);
        let length = std::mem::size_of::<L2Address>() as libc::socklen_t;
        // Both pointers refer to fully initialized sockaddr_l2 values of length bytes.
        if unsafe { libc::bind(raw, local.as_ptr(), length) } < 0 {
            return Err(socket_error());
        }
        if unsafe { libc::connect(raw, dest.as_ptr(), length) } < 0 {
            if io::Error::last_os_error().raw_os_error() != Some(libc::EINPROGRESS) {
                return Err(socket_error());
            }
            if !socket.ready(libc::POLLOUT, CONTROL)? {
                return Err(NoteError::NoReply);
            }
            let mut error = 0i32;
            let mut size = std::mem::size_of_val(&error) as libc::socklen_t;
            // SO_ERROR writes a native int to error and its size to size.
            if unsafe {
                libc::getsockopt(
                    raw,
                    libc::SOL_SOCKET,
                    libc::SO_ERROR,
                    std::ptr::from_mut(&mut error).cast(),
                    &mut size,
                )
            } < 0
            {
                return Err(socket_error());
            }
            if error != 0 {
                return Err(map_errno(Some(error)));
            }
        }
        Ok(socket)
    }

    fn ready(&self, events: i16, wait: Duration) -> Result<bool, NoteError> {
        let deadline = Instant::now() + wait;
        let mut poll = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events,
            revents: 0,
        };
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let millis = i32::try_from(remaining.as_millis()).unwrap_or(i32::MAX);
            // poll points to one initialized pollfd and self holds its descriptor open.
            let status = unsafe { libc::poll(&mut poll, 1, millis) };
            if status >= 0 {
                if poll.revents & events != 0 {
                    return Ok(true);
                }
                if poll.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                    return Err(NoteError::Disconnected);
                }
                return Ok(false);
            }
            if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return Err(socket_error());
            }
            if remaining.is_zero() {
                return Ok(false);
            }
        }
    }
}

impl Channel for Socket {
    fn send(&mut self, pdu: &[u8]) -> Result<(), NoteError> {
        // send borrows the PDU for the duration of the call.
        let send = || unsafe {
            libc::send(
                self.0.as_raw_fd(),
                pdu.as_ptr().cast(),
                pdu.len(),
                libc::MSG_NOSIGNAL,
            )
        };
        let sent = send();
        if sent == pdu.len() as isize {
            return Ok(());
        }
        if sent < 0 && io::Error::last_os_error().kind() == io::ErrorKind::WouldBlock {
            if !self.ready(libc::POLLOUT, CONTROL)? {
                return Err(NoteError::NoReply);
            }
            if send() == pdu.len() as isize {
                return Ok(());
            }
        }
        Err(socket_error())
    }

    fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, NoteError> {
        if !self.ready(libc::POLLIN, wait)? {
            return Ok(None);
        }
        let mut buffer = [0u8; 517];
        // MSG_TRUNC reports the actual packet length if it exceeds the receive buffer.
        let read = unsafe {
            libc::recv(
                self.0.as_raw_fd(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                libc::MSG_TRUNC,
            )
        };
        match read {
            0 => Err(NoteError::Disconnected),
            ..=-1 => Err(socket_error()),
            length => buffer
                .get(..length as usize)
                .map(|bytes| Some(bytes.to_vec()))
                .ok_or(NoteError::Corrupt),
        }
    }
}

fn socket_error() -> NoteError {
    map_errno(io::Error::last_os_error().raw_os_error())
}

fn map_errno(errno: Option<i32>) -> NoteError {
    match errno {
        Some(libc::EACCES | libc::EPERM) => NoteError::Permission,
        Some(libc::ETIMEDOUT) => NoteError::NoReply,
        Some(libc::EBUSY | libc::EADDRINUSE) => NoteError::Busy,
        _ => NoteError::Disconnected,
    }
}
