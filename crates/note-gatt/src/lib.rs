//! The recorder's GATT services over an ATT channel: the LE fixed channel of Linux or the radio
//! model of `note-firmware`. A Bluetooth daemon can generate unrelated traffic on the same link,
//! so only accept a matching reply.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use note_sdk::NoteError;
use uuid::{uuid, Uuid};

const SERVICE: Uuid = uuid!("06068d0c-6b97-11ef-b864-0240ac120002");
const COMMAND: Uuid = uuid!("06068d1c-6b97-11ef-b864-0241ac120002");
const NOTIFY: Uuid = uuid!("06068d2c-6b97-11ef-b864-0242ac120002");
const INFO: Uuid = uuid!("06068d3c-6b97-11ef-b864-0243ac120002");
const CCCD: Uuid = uuid!("00002902-0000-1000-8000-00805f9b34fb");
const MTU: u16 = 517;
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);

pub trait Channel {
    fn send(&mut self, pdu: &[u8]) -> Result<(), NoteError>;
    fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, NoteError>;
    /// The time that `wait` counts in.
    fn now(&self) -> Instant {
        Instant::now()
    }
}

pub struct Att<C> {
    socket: Option<C>,
    mtu: u16,
    peer_mtu: u16,
    command: u16,
    notify: u16,
    info: u16,
    pending: VecDeque<Vec<u8>>,
}

impl<C: Channel> Att<C> {
    pub fn open(socket: C) -> Result<Self, NoteError> {
        let mut link = Self {
            socket: Some(socket),
            mtu: 23,
            peer_mtu: MTU,
            command: 0,
            notify: 0,
            info: 0,
            pending: VecDeque::new(),
        };
        if let Some(response) = link.request(&packet(0x02, &[MTU]))? {
            let mtu = word(&response, 1).ok_or(NoteError::Corrupt)?;
            link.mtu = mtu.clamp(23, MTU);
        }
        let (first, last) = link
            .discover(1, u16::MAX, 0x10, Some(0x2800))?
            .into_iter()
            .find(|entry| is_uuid(entry.get(4..).unwrap_or_default(), SERVICE))
            .and_then(|entry| Some((word(&entry, 0)?, word(&entry, 2)?)))
            .ok_or(NoteError::Incompatible)?;

        let chars = link.discover(first, last, 0x08, Some(0x2803))?;
        let find = |uuid| {
            chars
                .iter()
                .position(|entry| is_uuid(entry.get(5..).unwrap_or_default(), uuid))
                .ok_or(NoteError::Incompatible)
        };
        let cmd = &chars[find(COMMAND)?];
        if cmd[2] & 0x04 == 0 {
            return Err(NoteError::Incompatible);
        }
        link.command = word(cmd, 3).ok_or(NoteError::Corrupt)?;
        link.info = word(&chars[find(INFO)?], 3).ok_or(NoteError::Corrupt)?;
        let notify = find(NOTIFY)?;
        link.notify = word(&chars[notify], 3).ok_or(NoteError::Corrupt)?;
        let end = chars
            .get(notify + 1)
            .and_then(|entry| word(entry, 0))
            .map_or(last, |handle| handle.saturating_sub(1));
        let cccd = link
            .discover(link.notify.saturating_add(1), end, 0x04, None)?
            .into_iter()
            .find(|entry| {
                let id = &entry[2..];
                id == [0x02, 0x29] || is_uuid(id, CCCD)
            })
            .and_then(|entry| word(&entry, 0))
            .ok_or(NoteError::Incompatible)?;
        link.request(&packet(0x12, &[cccd, 1]))?
            .ok_or(NoteError::Incompatible)?;
        Ok(link)
    }

    pub fn max_write(&self) -> u32 {
        u32::from(self.mtu.min(self.peer_mtu) - 3)
    }

    pub fn write(&mut self, data: &[u8]) -> Result<(), NoteError> {
        let mut pdu = packet(0x52, &[self.command]);
        pdu.extend_from_slice(data);
        self.send(&pdu)
    }

    pub fn receive(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, NoteError> {
        let deadline = self.now() + wait;
        while self.pending.is_empty() {
            let Some(pdu) = self.recv(deadline.saturating_duration_since(self.now()))? else {
                return Ok(None);
            };
            self.unsolicited(&pdu)?;
            if self.now() >= deadline {
                break;
            }
        }
        Ok(self.pending.pop_front())
    }

    pub fn info(&mut self) -> Option<String> {
        let reply = self.request(&packet(0x0a, &[self.info])).ok()??;
        Some(String::from_utf8_lossy(&reply[1..]).into_owned())
    }

    pub fn battery(&mut self) -> Option<u8> {
        let reply = self.request(&packet(0x08, &[1, u16::MAX, 0x2a19])).ok()??;
        (reply.get(1) == Some(&3))
            .then(|| reply.get(4).copied().filter(|level| *level <= 100))
            .flatten()
    }

    pub fn is_closed(&self) -> bool {
        self.socket.is_none()
    }

    fn now(&self) -> Instant {
        self.socket.as_ref().map_or_else(Instant::now, C::now)
    }

    fn send(&mut self, pdu: &[u8]) -> Result<(), NoteError> {
        self.socket
            .as_mut()
            .ok_or(NoteError::Disconnected)?
            .send(pdu)
    }

    fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, NoteError> {
        self.socket
            .as_mut()
            .ok_or(NoteError::Disconnected)?
            .recv(wait)
    }

    fn unsolicited(&mut self, pdu: &[u8]) -> Result<(), NoteError> {
        match pdu.first() {
            Some(0x02) => {
                self.peer_mtu = word(pdu, 1).ok_or(NoteError::Corrupt)?.clamp(23, MTU);
                self.send(&packet(0x03, &[MTU]))?;
            }
            Some(0x1b) if self.notify != 0 && word(pdu, 1) == Some(self.notify) => {
                self.pending.push_back(pdu[3..].to_vec());
            }
            _ => (),
        }
        Ok(())
    }

    fn request(&mut self, pdu: &[u8]) -> Result<Option<Vec<u8>>, NoteError> {
        self.send(pdu)?;
        let deadline = self.now() + RESPONSE_TIMEOUT;
        loop {
            let wait = deadline.saturating_duration_since(self.now());
            if wait.is_zero() {
                self.socket = None;
                return Err(NoteError::NoReply);
            }
            let Some(reply) = self.recv(wait)? else {
                self.socket = None;
                return Err(NoteError::NoReply);
            };
            match reply.as_slice() {
                [opcode, ..] if *opcode == pdu[0] + 1 => return Ok(Some(reply)),
                [0x01, opcode, _, _, error] if *opcode == pdu[0] => {
                    return match error {
                        0x06 | 0x0a => Ok(None),
                        0x05 | 0x08 | 0x0f => Err(NoteError::Permission),
                        _ => Err(NoteError::Incompatible),
                    };
                }
                _ => self.unsolicited(&reply)?,
            }
        }
    }

    fn discover(
        &mut self,
        mut first: u16,
        last: u16,
        opcode: u8,
        group: Option<u16>,
    ) -> Result<Vec<Vec<u8>>, NoteError> {
        let mut entries = Vec::new();
        while first <= last {
            let mut out = packet(opcode, &[first, last]);
            if let Some(group) = group {
                out.extend_from_slice(&group.to_le_bytes());
            }
            let Some(reply) = self.request(&out)? else {
                break;
            };
            let length = match (opcode, reply.get(1)) {
                (0x04, Some(1)) => 4,
                (0x04, Some(2)) => 18,
                (0x08, Some(7 | 21)) | (0x10, Some(6 | 20)) => reply[1] as usize,
                _ => return Err(NoteError::Corrupt),
            };
            let payload = &reply[2..];
            if payload.is_empty() || !payload.len().is_multiple_of(length) {
                return Err(NoteError::Corrupt);
            }
            for entry in payload.chunks_exact(length) {
                let handle = word(entry, 0).ok_or(NoteError::Corrupt)?;
                let end = if opcode == 0x10 {
                    word(entry, 2).ok_or(NoteError::Corrupt)?
                } else {
                    handle
                };
                if handle < first || end < handle || end > last {
                    return Err(NoteError::Corrupt);
                }
                entries.push(entry.to_vec());
                if end == last {
                    return Ok(entries);
                }
                first = end + 1;
            }
        }
        Ok(entries)
    }
}

fn packet(opcode: u8, words: &[u16]) -> Vec<u8> {
    let mut pdu = vec![opcode];
    pdu.extend(words.iter().flat_map(|value| value.to_le_bytes()));
    pdu
}

fn word(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?]))
}

fn is_uuid(bytes: &[u8], uuid: Uuid) -> bool {
    bytes == uuid.as_u128().to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Endpoint {
        expected: VecDeque<(Vec<u8>, Vec<Vec<u8>>)>,
        inbox: VecDeque<Vec<u8>>,
        dropped: Rc<RefCell<bool>>,
    }

    impl Channel for Endpoint {
        fn send(&mut self, pdu: &[u8]) -> Result<(), NoteError> {
            let (expected, replies) = self.expected.pop_front().unwrap();
            assert_eq!(pdu, expected);
            self.inbox.extend(replies);
            Ok(())
        }

        fn recv(&mut self, _: Duration) -> Result<Option<Vec<u8>>, NoteError> {
            Ok(self.inbox.pop_front())
        }
    }

    impl Drop for Endpoint {
        fn drop(&mut self) {
            *self.dropped.borrow_mut() = true;
        }
    }

    fn endpoint(expected: Vec<(Vec<u8>, Vec<Vec<u8>>)>) -> Endpoint {
        Endpoint {
            expected: expected.into(),
            inbox: VecDeque::new(),
            dropped: Rc::new(RefCell::new(false)),
        }
    }

    fn characteristic(handle: u16, property: u8, value: u16, uuid: Uuid) -> Vec<u8> {
        let mut result = packet(0x09, &[]);
        result.push(21);
        result.extend(handle.to_le_bytes());
        result.push(property);
        result.extend(value.to_le_bytes());
        result.extend(uuid.as_u128().to_le_bytes());
        result
    }

    #[test]
    fn negotiates_both_mtus_discovers_attributes_and_reads_notifications() {
        let mut long_cccd = vec![5, 2, 9, 0];
        long_cccd.extend(CCCD.as_u128().to_le_bytes());
        for cccd in [vec![5, 1, 9, 0, 2, 0x29], long_cccd] {
            verify_gatt(cccd);
        }
    }

    fn verify_gatt(cccd: Vec<u8>) {
        let socket = endpoint(vec![
            (
                vec![2, 5, 2],
                vec![vec![2, 247, 0], vec![9, 4, 1, 0, 1, 0], vec![3, 5, 2]],
            ),
            (vec![3, 5, 2], vec![]),
            (
                packet(0x10, &[1, u16::MAX, 0x2800]),
                vec![vec![0x11, 6, 1, 0, 3, 0, 0x00, 0x18]],
            ),
            (
                packet(0x10, &[4, u16::MAX, 0x2800]),
                vec![[0x11, 20, 4, 0, 11, 0]
                    .into_iter()
                    .chain(SERVICE.as_u128().to_le_bytes())
                    .collect()],
            ),
            (
                packet(0x10, &[12, u16::MAX, 0x2800]),
                vec![vec![1, 0x10, 0, 0, 10]],
            ),
            (
                packet(8, &[4, 11, 0x2803]),
                vec![characteristic(5, 4, 6, COMMAND)],
            ),
            (
                packet(8, &[6, 11, 0x2803]),
                vec![characteristic(7, 0x10, 8, NOTIFY)],
            ),
            (
                packet(8, &[8, 11, 0x2803]),
                vec![characteristic(10, 2, 11, INFO)],
            ),
            (packet(8, &[11, 11, 0x2803]), vec![vec![1, 8, 0, 0, 10]]),
            (packet(4, &[9, 9]), vec![cccd]),
            (
                packet(0x12, &[9, 1]),
                vec![vec![0x1b, 8, 0, 41], vec![0x13]],
            ),
            (
                vec![0x52, 6, 0, 7, 8],
                vec![vec![0x1b, 14, 0, 72], vec![0x1b, 8, 0, 4, 2]],
            ),
            (
                packet(0x0a, &[11]),
                vec![vec![1, 0x10, 0, 0, 10], b"\x0binfo".to_vec()],
            ),
            (
                packet(8, &[1, u16::MAX, 0x2a19]),
                vec![vec![9, 3, 14, 0, 0]],
            ),
        ]);
        let mut link = Att::open(socket).unwrap();
        assert_eq!(link.max_write(), 244);
        assert!(!link.is_closed());
        assert_eq!(
            link.receive(Duration::from_secs(1)).unwrap(),
            Some(vec![41])
        );
        link.write(&[7, 8]).unwrap();
        assert_eq!(
            link.receive(Duration::from_secs(1)).unwrap(),
            Some(vec![4, 2])
        );
        assert_eq!(link.info().as_deref(), Some("info"));
        assert_eq!(link.battery(), Some(0));
    }

    #[test]
    fn drops_the_bearer_when_mandatory_service_is_missing() {
        let socket = endpoint(vec![
            (vec![2, 5, 2], vec![vec![3, 0x17, 0]]),
            (
                packet(0x10, &[1, u16::MAX, 0x2800]),
                vec![vec![1, 0x10, 0, 0, 10]],
            ),
        ]);
        let dropped = socket.dropped.clone();
        assert!(matches!(Att::open(socket), Err(NoteError::Incompatible)));
        assert!(*dropped.borrow());
    }

    #[test]
    fn drops_the_bearer_when_request_does_not_receive_a_reply() {
        let socket = endpoint(vec![(vec![2, 5, 2], vec![])]);
        let dropped = socket.dropped.clone();
        assert!(matches!(Att::open(socket), Err(NoteError::NoReply)));
        assert!(*dropped.borrow());
    }
}
