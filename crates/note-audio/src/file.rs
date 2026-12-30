use std::{
    fs::{File, FileTimes, OpenOptions},
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};

use crate::{invalid, page, page::Page, OggOpusWriter, SAMPLES_PER_MS};

/// Writes a new recording to disk. Dropping it before finish leaves synced pages for recovery.
pub struct PartialRecording(OggOpusWriter<DurableFile>);

impl PartialRecording {
    pub fn create(path: &Path, channels: u8, input_rate: u32) -> io::Result<Self> {
        if !(1..=2).contains(&channels) {
            return Err(invalid("Opus needs one or two channels."));
        }
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        OggOpusWriter::new(DurableFile(file), channels, input_rate).map(Self)
    }

    pub fn append(&mut self, packet: &[u8]) -> io::Result<()> {
        self.0.append(packet)
    }

    /// Syncs the end-of-stream page and returns the duration in milliseconds.
    pub fn finish(self) -> io::Result<u64> {
        let duration = self.0.duration_ms();
        self.0.finish()?;
        Ok(duration)
    }
}

struct DurableFile(File);

impl Write for DurableFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.sync_all()
    }
}

struct Tail {
    valid_bytes: u64,
    granule: u64,
    serial: u32,
    sequence: u32,
    ended: bool,
}

fn read_tail(input: &mut impl Read) -> io::Result<(u16, Tail)> {
    let head = Page::read(input)?.ok_or_else(|| invalid("Missing OpusHead page."))?;
    let body = head.body();
    if head.flags() != 2
        || head.sequence() != 0
        || head.granule() != 0
        || head.lacing() != [19]
        || !body.starts_with(b"OpusHead")
        || body[8] != 1
        || !(1..=2).contains(&body[9])
        || body[18] != 0
    {
        return Err(invalid("Invalid OpusHead page."));
    }
    let pre_skip = u16::from_le_bytes([body[10], body[11]]);
    let tags = Page::read(input)?.ok_or_else(|| invalid("Missing OpusTags page."))?;
    if tags.flags() != 0
        || tags.sequence() != 1
        || tags.serial() != head.serial()
        || tags.granule() != 0
        || !tags.body().starts_with(b"OpusTags")
        || tags.lacing().last().is_none_or(|&last| last == 255)
    {
        return Err(invalid("Invalid OpusTags page."));
    }
    let mut tail = Tail {
        valid_bytes: head.len() + tags.len(),
        granule: 0,
        serial: head.serial(),
        sequence: 1,
        ended: false,
    };
    let mut next_sequence = 2;
    let mut offset = tail.valid_bytes;
    let mut continued = false;
    while let Some(page) = Page::read(input)? {
        if page.serial() != tail.serial
            || page.sequence() != next_sequence
            || page.flags() & 2 != 0
            || (page.flags() & 1 != 0) != continued
        {
            break;
        }
        offset += page.len();
        next_sequence = page.sequence().wrapping_add(1);
        continued = page.lacing().last() == Some(&255);
        if continued {
            continue;
        }
        let granule = page.granule();
        if granule > i64::MAX as u64 || granule < tail.granule {
            break;
        }
        tail.valid_bytes = offset;
        tail.granule = granule;
        tail.sequence = page.sequence();
        tail.ended = page.flags() & 4 != 0;
        if tail.ended {
            break;
        }
    }
    Ok((pre_skip, tail))
}

/// Returns the playable duration of a complete single-stream Note Ogg file.
pub fn duration_ms(bytes: &[u8]) -> io::Result<u64> {
    let (pre_skip, tail) = read_tail(&mut &*bytes)?;
    if !tail.ended || tail.valid_bytes != bytes.len() as u64 {
        return Err(invalid("Incomplete or corrupt Ogg recording."));
    }
    Ok(tail.granule.saturating_sub(u64::from(pre_skip)) / SAMPLES_PER_MS)
}

/// Repairs an inactive .partial file in place, returning the saved duration. Keeps the last
/// complete packet, removes any torn tail, and writes an end-of-stream page if needed.
pub fn seal_partial(path: &Path) -> io::Result<u64> {
    if path.extension().is_none_or(|ext| ext != "partial") {
        return Err(invalid("Recovery needs a .partial recording."));
    }
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let metadata = file.metadata()?;
    let (pre_skip, tail) = read_tail(&mut BufReader::new(&file))?;
    let duration = tail.granule.saturating_sub(u64::from(pre_skip)) / SAMPLES_PER_MS;

    if duration > 0 && (!tail.ended || tail.valid_bytes != metadata.len()) {
        file.set_len(tail.valid_bytes)?;
        if !tail.ended {
            file.seek(SeekFrom::Start(tail.valid_bytes))?;
            file.write_all(&page::encode(
                4,
                tail.granule,
                tail.serial,
                tail.sequence.wrapping_add(1),
                &[],
                &[],
            ))?;
        }
        if let Ok(modified) = metadata.modified() {
            file.set_times(FileTimes::new().set_modified(modified))?;
        }
        file.sync_all()?;
    }
    Ok(duration)
}
