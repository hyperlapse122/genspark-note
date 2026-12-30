use crate::{Device, NoteError};
use aes::{
    cipher::{BlockEncrypt, KeyInit},
    Aes128,
};
use rand::{rngs::OsRng, RngCore};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) struct Credentials {
    app: [u8; 16],
    key: [u8; 16],
}

impl Credentials {
    pub fn parse(app: &str, hex: &str) -> Result<Self, NoteError> {
        if app.len() != 16
            || !app.bytes().all(|b| (32..=126).contains(&b))
            || hex.len() != 32
            || !hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(NoteError::InvalidInput);
        }
        let mut key = [0; 16];
        for (i, byte) in key.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)
                .map_err(|_| NoteError::InvalidInput)?;
        }
        Ok(Self {
            app: app.as_bytes().try_into().unwrap(),
            key,
        })
    }

    fn packet(&self, iv: [u8; 16]) -> [u8; 32] {
        // One unpadded CBC block. The recorder expects the IV first.
        let mut block = self.app;
        for (v, k) in block.iter_mut().zip(iv) {
            *v ^= k;
        }
        Aes128::new(&self.key.into()).encrypt_block((&mut block).into());
        let mut out = [0; 32];
        out[..16].copy_from_slice(&iv);
        out[16..].copy_from_slice(&block);
        out
    }

    pub fn handshake(&self, device: &Device) -> Result<Vec<Vec<u8>>, NoteError> {
        let mut frames = vec![];
        let setup = device.sku == "602";
        if setup {
            frames.push(b"*APP#switch#".to_vec());
        }
        frames.push(binary(b"*APP#appkey#", |iv| self.packet(iv))?);
        if setup || device.abilities & (1 << 27) != 0 {
            frames.push(binary(b"*APP#algkey#", |iv| iv)?);
        }
        if setup || device.abilities & (1 << 25) != 0 {
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| NoteError::InvalidInput)?;
            frames.push(format!("*APP#rtc#{}#", time.as_secs()).into_bytes());
        }
        frames.push(b"*APP#ostype#0#".to_vec());
        Ok(frames)
    }
}

fn binary<const N: usize>(
    prefix: &[u8],
    encode: impl Fn([u8; 16]) -> [u8; N],
) -> Result<Vec<u8>, NoteError> {
    for _ in 0..64 {
        let mut iv = [0; 16];
        OsRng.try_fill_bytes(&mut iv).map_err(|_| NoteError::Io)?;
        let body = encode(iv);
        if !body.contains(&b'#') {
            return Ok([prefix, &body, b"#"].concat());
        }
    }
    Err(NoteError::Io)
}

pub fn record(action: u8, quality: u8) -> Vec<u8> {
    format!("*APP#record#{action}#{quality}#1#").into_bytes()
}

#[derive(Debug, PartialEq)]
pub enum Frame {
    AppKey(bool),
    Bound(bool),
    Button(u8, u8),
    Record(u8, Option<String>, u64),
    Audio(Vec<Vec<u8>>),
    Storage(Vec<u8>),
    Other,
}

#[derive(Default)]
pub struct Decoder {
    buffer: Vec<u8>,
    /// The rest of an abandoned message can still arrive. It is dropped up to the next message.
    skipping: bool,
    received: u64,
}

const LEAD: &[u8] = b"*DEV#";

/// Messages whose fields the client reads. The recorder also sends others.
const PARSED: [&[u8]; 14] = [
    b"appkey",
    b"bound",
    b"devrec",
    b"record",
    b"stream",
    b"wifi",
    b"mem",
    b"listreq",
    b"flist",
    b"opusfile",
    b"delfile",
    b"fmtret",
    b"unbound",
    b"default",
];

/// The length after `*DEV#<name>#` of a message that the client ignores. It can have no fields at all, and
/// `algkey` carries 16 arbitrary bytes. Such a message ends at the next one or with its notification.
fn other_length(name: &[u8], rest: &[u8]) -> Option<usize> {
    if name == b"algkey" && rest.get(16) == Some(&b'#') {
        return Some(17);
    }
    rest.windows(5)
        .position(|bytes| bytes == b"*DEV#")
        .or_else(|| (rest.last().is_none_or(|b| *b == b'#')).then_some(rest.len()))
}

impl Decoder {
    pub fn push(&mut self, data: &[u8]) -> Result<(), NoteError> {
        self.received += data.len() as u64;
        let mut data = data;
        if self.skipping {
            let Some(start) = data.windows(LEAD.len()).position(|bytes| bytes == LEAD) else {
                return Ok(());
            };
            data = &data[start..];
            self.skipping = false;
        }
        if self.buffer.len().saturating_add(data.len()) > 2 * 1024 * 1024 {
            self.buffer.clear();
            return Err(NoteError::Corrupt);
        }
        self.buffer.extend_from_slice(data);
        Ok(())
    }

    /// Drops the current fragment and whatever still arrives of it.
    pub fn abandon(&mut self) {
        self.buffer.clear();
        self.skipping = true;
    }

    /// The bytes received so far, if a message is still incomplete.
    pub fn incoming(&self) -> Option<u64> {
        (self.skipping || !self.buffer.is_empty()).then_some(self.received)
    }

    pub fn next(&mut self) -> Result<Option<Frame>, NoteError> {
        self.read(false)
    }

    pub fn after_gap(&mut self) -> Result<Option<Frame>, NoteError> {
        self.read(true)
    }

    fn read(&mut self, gap: bool) -> Result<Option<Frame>, NoteError> {
        let result = self.decode(gap);
        if result.is_err() {
            self.buffer.clear()
        }
        result
    }

    fn decode(&mut self, gap: bool) -> Result<Option<Frame>, NoteError> {
        let data = &self.buffer[..];
        if b"*DEV#".starts_with(data) {
            return Ok(None);
        }
        if !data.starts_with(b"*DEV#") {
            return Err(NoteError::Corrupt);
        }
        if let Some(end) = data[5..].iter().position(|b| *b == b'#') {
            if !PARSED.contains(&&data[5..5 + end]) {
                return match other_length(&data[5..5 + end], &data[6 + end..]) {
                    Some(length) => {
                        self.buffer.drain(..6 + end + length);
                        Ok(Some(Frame::Other))
                    }
                    None if data.len() <= 512 => Ok(None),
                    None => Err(NoteError::Corrupt),
                };
            }
        }
        let mut fields = Vec::with_capacity(9);
        let mut at = 5;
        let mut goal = 2;
        while fields.len() < goal {
            let Some(len) = data[at..].iter().position(|b| *b == b'#') else {
                return if data.len() <= 512 {
                    Ok(None)
                } else {
                    Err(NoteError::Corrupt)
                };
            };
            if at + len > 512 {
                return Err(NoteError::Corrupt);
            }
            let value = std::str::from_utf8(&data[at..at + len]).map_err(|_| NoteError::Corrupt)?;
            fields.push(value);
            at += len + 1;
            goal = match fields[0] {
                "stream" | "bound" | "mem" | "flist" | "unbound" => 3,
                "devrec" | "listreq" | "delfile" => 4,
                "opusfile" => 6,
                "record" => 8,
                "wifi" if fields.get(1) == Some(&"1") => 8,
                "fmtret" if fields.get(1) == Some(&"0") => 4,
                _ => 2,
            };
            // Some versions omit the name or trailing button status.
            if matches!((fields[0], fields.len()), ("record", 6) | ("devrec", 3))
                && ((gap && at == data.len()) || data[at..].starts_with(b"*DEV#"))
            {
                break;
            }
        }
        if fields[0] == "fmtret"
            && fields.get(1) == Some(&"0")
            && at < data.len()
            && data[at].is_ascii_digit()
        {
            let Some((i, _)) = data[at..]
                .iter()
                .enumerate()
                .filter(|(_, v)| **v == b'#')
                .nth(2)
            else {
                return Ok(None);
            };
            at += i + 1;
        }
        let number = |index: usize| {
            fields[index]
                .parse::<usize>()
                .map_err(|_| NoteError::Corrupt)
        };
        let payload = match fields[0] {
            "stream" => number(1)?,
            "listreq" => number(2)?,
            "opusfile" => number(4)?,
            _ => 0,
        };
        if payload > 1 << 20 {
            return Err(NoteError::Corrupt);
        }
        let Some(body) = data.get(at..at + payload) else {
            return Ok(None);
        };
        let frame = match fields[0] {
            "appkey" => Frame::AppKey(fields[1] == "0"),
            "bound" => Frame::Bound(fields[1] == "0" && fields[2] == "1"),
            "record" | "devrec" => {
                let action = number(1)?;
                if action > 3 {
                    return Err(NoteError::Corrupt);
                }
                if fields[0] == "devrec" {
                    let quality = number(2)?;
                    if quality > 2 {
                        return Err(NoteError::Corrupt);
                    }
                    Frame::Button(action as u8, quality as u8)
                } else {
                    let file = fields
                        .get(7)
                        .filter(|s| {
                            !s.is_empty()
                                && s.len() <= 60
                                && s.bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                                && fields[6].parse::<u64>().is_ok()
                        })
                        .map(|s| s.to_string());
                    if fields.len() == 8 && file.is_none() {
                        return Err(NoteError::Corrupt);
                    }
                    let elapsed = fields[5].parse().map_err(|_| NoteError::Corrupt)?;
                    Frame::Record(action as u8, file, elapsed)
                }
            }
            "stream" => {
                let size = number(2)?;
                if size == 0 || size > 1275 || body.is_empty() || body.len() % size != 0 {
                    return Err(NoteError::Corrupt);
                }
                Frame::Audio(body.chunks_exact(size).map(<[u8]>::to_vec).collect())
            }
            "wifi" | "mem" | "listreq" | "flist" | "opusfile" | "delfile" | "fmtret"
            | "unbound" | "default" => Frame::Storage(data[..at + payload].to_vec()),
            _ => return Err(NoteError::Corrupt),
        };
        self.buffer.drain(..at + payload);
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse_device, ScanResult};

    fn scan() -> ScanResult {
        ScanResult {
            handle: "host-uuid".into(),
            name: "SecondBrain Note".into(),
            manufacturer: b"602\x02\0\0\0\0\x01GSPKHW\x40\xd2\x46\0\0\x18A1NV".to_vec(),
            rssi: -60,
        }
    }
    #[test]
    fn advertisement_uses_wire_order_and_separate_handle() {
        let d = parse_device(scan()).unwrap();
        assert_eq!(d.handle, "host-uuid");
        assert_eq!(d.address, "02:00:00:00:00:01");
        assert_eq!((d.protocol, d.abilities, d.bound), (24, 0xd2460000, true));
        for i in 0..25 {
            let mut s = scan();
            s.manufacturer.truncate(i);
            assert!(parse_device(s).is_err());
        }
        let mut s = scan();
        s.manufacturer[20] = 20;
        assert!(parse_device(s.clone()).is_err());
        s.manufacturer[20] = 21;
        s.manufacturer[15] = 0;
        assert!(!parse_device(s.clone()).unwrap().bound);
        s.manufacturer[23] = 0;
        assert!(parse_device(s).is_err());
    }

    #[test]
    fn public_keys_and_frame_delimiters() {
        let credentials =
            Credentials::parse("0123456789abcdef", "000102030405060708090a0b0c0d0e0f").unwrap();
        let device = parse_device(scan()).unwrap();
        for _ in 0..200 {
            let frames = credentials.handshake(&device).unwrap();
            assert_eq!(&frames[0], b"*APP#switch#");
            assert_eq!(frames[1].len(), 45);
            assert!(frames[1].starts_with(b"*APP#appkey#"));
            assert!(!frames[1][12..44].contains(&b'#'));
            assert!(frames[2].starts_with(b"*APP#algkey#"));
            assert!(frames[3].starts_with(b"*APP#rtc#"));
            assert_eq!(&frames[4], b"*APP#ostype#0#");
        }
        assert!(Credentials::parse("abcdefghijklmnop", "___").is_err());
        assert!(Credentials::parse("abcdefghijklmn❤", "000102030405060708090a0b0c0d0e0f").is_err());
    }

    #[test]
    fn every_audio_boundary_including_binary_delimiters() {
        let burst = [
            &b"*DEV#stream#80#40#"[..],
            &[b'#'; 40],
            &[0; 40],
            b"*DEV#appkey#0#",
        ]
        .concat();
        for i in 0..=burst.len() {
            let mut d = Decoder::default();
            let mut got = Vec::new();
            for part in [&burst[..i], &burst[i..]] {
                d.push(part).unwrap();
                while let Some(f) = d.next().unwrap() {
                    got.push(f)
                }
            }
            assert_eq!(
                got,
                vec![
                    Frame::Audio(vec![vec![b'#'; 40], vec![0; 40]]),
                    Frame::AppKey(true)
                ]
            );
        }
    }

    #[test]
    fn bounded_stream_recovers_after_malformed_lengths() {
        let mut d = Decoder::default();
        for data in [
            b"*DEV#stream#1048577#1#".as_slice(),
            b"*DEV#stream#1#0#x",
            b"*DEV#stream#2#3#ab",
        ] {
            d.push(data).unwrap();
            assert_eq!(d.next(), Err(NoteError::Corrupt));
        }
        d.push(b"*DEV#devrec#1#2#0#*DEV#record#1#0#1084752896#1#0#7#test.raw#")
            .unwrap();
        assert_eq!(d.next().unwrap(), Some(Frame::Button(1, 2)));
        assert_eq!(
            d.next().unwrap(),
            Some(Frame::Record(1, Some("test.raw".into()), 0))
        );
    }

    #[test]
    fn replies_that_the_client_ignores_do_not_disturb_the_next_message() {
        // A recorder with protocol 24 answers the setup commands this way. Its algkey bytes are not UTF-8.
        let mut algkey = b"*DEV#algkey#".to_vec();
        algkey.extend([
            0x59, 0x23, 0xf0, 0x3c, 0x94, 0x03, 0xbd, 0x92, 0xec, 0x59, 0x47, 0x80, 0x52, 0xb8,
            0x19, 0xff,
        ]);
        algkey.push(b'#');
        let button = b"*DEV#devrec#1#2#0#";
        for other in [
            &algkey[..],
            b"*DEV#rtc#0#1735689600#",
            b"*DEV#ostype#",
            b"*DEV#version#a#b#",
        ] {
            let mut together = Decoder::default();
            together.push(&[other, button].concat()).unwrap();
            assert_eq!(together.next().unwrap(), Some(Frame::Other));
            assert_eq!(together.next().unwrap(), Some(Frame::Button(1, 2)));

            let mut apart = Decoder::default();
            apart.push(other).unwrap();
            assert_eq!(apart.next().unwrap(), Some(Frame::Other));
            assert_eq!(apart.next().unwrap(), None);
            apart.push(button).unwrap();
            assert_eq!(apart.next().unwrap(), Some(Frame::Button(1, 2)));
        }
    }

    #[test]
    fn optional_identity_can_start_in_a_later_notification() {
        for action in 0..=3 {
            let text = format!("*DEV#record#{action}#0#1084752896#1#20#7#test.raw#");
            for cut in 0..text.len() {
                let mut d = Decoder::default();
                d.push(&text.as_bytes()[..cut]).unwrap();
                assert_eq!(d.next().unwrap(), None);
                d.push(&text.as_bytes()[cut..]).unwrap();
                assert_eq!(
                    d.next().unwrap(),
                    Some(Frame::Record(action, Some("test.raw".into()), 20))
                );
            }
        }
        let mut d = Decoder::default();
        d.push(b"*DEV#record#0#0#1084752896#1#0#").unwrap();
        assert_eq!(d.next().unwrap(), None);
        assert_eq!(d.after_gap().unwrap(), Some(Frame::Record(0, None, 0)));
    }

    #[test]
    fn compatible_with_an_independent_aes_cbc_block() {
        let credentials =
            Credentials::parse("0123456789abcdef", "000102030405060708090a0b0c0d0e0f").unwrap();
        let iv = std::array::from_fn(|i| 16 + i as u8);
        let packet = credentials.packet(iv);
        assert_eq!(&packet[..16], &iv);
        assert_eq!(
            &packet[16..],
            &[
                0xeb, 0x9e, 0x5b, 0xa4, 0x1b, 0x90, 0x2d, 0xb8, 0x25, 0x29, 0x82, 0xaa, 0x1a, 0x23,
                0xf4, 0xbe
            ]
        );
    }
}

#[test]
#[ignore = "requires protected credentials at runtime"]
fn vendor_credentials_build_a_valid_packet() {
    let app = std::env::var("NOTE_APP_KEY").expect("Missing NOTE_APP_KEY");
    let hex = std::env::var("NOTE_AUTH_AES_KEY_HEX").expect("Missing NOTE_AUTH_AES_KEY_HEX");
    let credentials = Credentials::parse(&app, &hex).expect("Invalid credentials");
    let frame = binary(b"*APP#appkey#", |iv| credentials.packet(iv)).unwrap();
    assert_eq!(frame.len(), 45);
    assert!(!frame[12..44].contains(&b'#'));
}
