use std::io::{self, Read};

const HEADER_LEN: usize = 27;
const CRC_OFFSET: usize = 22;

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut index = 0;
    while index < table.len() {
        let mut crc = (index as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            let polynomial = if crc & 0x8000_0000 == 0 {
                0
            } else {
                0x04c1_1db7
            };
            crc = (crc << 1) ^ polynomial;
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
}

fn checksum(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = crc_table();
    bytes.iter().fold(0, |crc, &byte| {
        (crc << 8) ^ TABLE[((crc >> 24) as u8 ^ byte) as usize]
    })
}

pub(super) fn encode(
    flags: u8,
    granule: u64,
    serial: u32,
    sequence: u32,
    lacing: &[u8],
    body: &[u8],
) -> Vec<u8> {
    let mut page = Vec::with_capacity(HEADER_LEN + lacing.len() + body.len());
    page.extend_from_slice(b"OggS");
    page.extend_from_slice(&[0, flags]);
    page.extend_from_slice(&granule.to_le_bytes());
    page.extend_from_slice(&serial.to_le_bytes());
    page.extend_from_slice(&sequence.to_le_bytes());
    page.extend_from_slice(&[0; 4]);
    page.push(lacing.len() as u8);
    page.extend_from_slice(lacing);
    page.extend_from_slice(body);
    let crc = checksum(&page);
    page[CRC_OFFSET..CRC_OFFSET + 4].copy_from_slice(&crc.to_le_bytes());
    page
}

pub(super) struct Page {
    bytes: Vec<u8>,
    body_offset: usize,
}

impl Page {
    pub fn read(input: &mut impl Read) -> io::Result<Option<Self>> {
        match Self::read_complete(input) {
            Ok(page) => Ok(Some(page)),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidData
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn read_complete(input: &mut impl Read) -> io::Result<Self> {
        let mut header = [0; HEADER_LEN];
        input.read_exact(&mut header)?;
        if &header[..5] != b"OggS\0" || header[5] & !7 != 0 {
            return Err(super::invalid("Invalid Ogg page header."));
        }
        let segments = usize::from(header[26]);
        let mut lacing = [0; 255];
        let lacing = &mut lacing[..segments];
        input.read_exact(lacing)?;
        let body_offset = HEADER_LEN + segments;
        let body_len = lacing.iter().map(|&len| usize::from(len)).sum::<usize>();

        let expected = u32::from_le_bytes(header[CRC_OFFSET..CRC_OFFSET + 4].try_into().unwrap());
        header[CRC_OFFSET..CRC_OFFSET + 4].fill(0);
        let mut bytes = Vec::with_capacity(body_offset + body_len);
        bytes.extend_from_slice(&header);
        bytes.extend_from_slice(lacing);
        bytes.resize(body_offset + body_len, 0);
        input.read_exact(&mut bytes[body_offset..])?;
        if checksum(&bytes) != expected {
            return Err(super::invalid("Ogg page checksum mismatch."));
        }
        Ok(Self { bytes, body_offset })
    }

    pub fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    pub fn flags(&self) -> u8 {
        self.bytes[5]
    }

    pub fn granule(&self) -> u64 {
        u64::from_le_bytes(self.bytes[6..14].try_into().unwrap())
    }

    pub fn serial(&self) -> u32 {
        u32::from_le_bytes(self.bytes[14..18].try_into().unwrap())
    }

    pub fn sequence(&self) -> u32 {
        u32::from_le_bytes(self.bytes[18..22].try_into().unwrap())
    }

    pub fn lacing(&self) -> &[u8] {
        &self.bytes[HEADER_LEN..self.body_offset]
    }

    pub fn body(&self) -> &[u8] {
        &self.bytes[self.body_offset..]
    }
}
