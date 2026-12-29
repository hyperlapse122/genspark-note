use std::io::{self, Write};

mod file;
mod page;

pub use file::{duration_ms, seal_partial, PartialRecording};

const CLOCK_HZ: u32 = 48_000;
const SAMPLES_PER_MS: u64 = 48;
const MAX_SEGMENTS: usize = 255;
const VENDOR: &[u8] = b"Note SDK v1";

/// Reads the total duration of an Opus packet from its TOC, on the 48 kHz clock.
pub fn packet_samples(packet: &[u8]) -> Result<u32, &'static str> {
    let toc = *packet.first().ok_or("Empty Opus packet.")?;
    let config = usize::from(toc >> 3);
    let samples_per_frame = match config {
        0..=11 => [480, 960, 1920, 2880][config % 4],
        12..=15 => [480, 960][config % 2],
        _ => [120, 240, 480, 960][config % 4],
    };
    let frames = match toc & 3 {
        0 => 1,
        3 => u32::from(packet.get(1).ok_or("Truncated Opus packet.")? & 0x3f),
        _ => 2,
    };
    let samples = samples_per_frame * frames;
    if samples == 0 || samples > 5760 {
        return Err("Invalid Opus packet duration.");
    }
    Ok(samples)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredFormat {
    Mono,
    Stereo,
}

impl StoredFormat {
    pub fn channels(self) -> u8 {
        match self {
            Self::Mono => 1,
            Self::Stereo => 2,
        }
    }

    pub fn packet_bytes(self) -> usize {
        usize::from(self.channels()) * 40
    }
}

/// Detects the fixed packet width using the TOC in every packet. Device listings can carry an
/// incorrect frame_size. A stored packet must contain one 20 ms frame.
pub fn stored_format(bytes: &[u8]) -> Result<StoredFormat, &'static str> {
    let toc = bytes.first().ok_or("The stored recording is empty.")?;
    let format = if toc & 4 == 0 {
        StoredFormat::Mono
    } else {
        StoredFormat::Stereo
    };
    let width = format.packet_bytes();
    if bytes.chunks(width).all(|packet| {
        packet.len() == width && packet[0] & 7 == toc & 4 && packet_samples(packet) == Ok(960)
    }) {
        Ok(format)
    } else {
        Err("The stored recording is not 20 ms Opus packets.")
    }
}

/// Wraps a raw device recording for playback without re-encoding it.
pub fn ogg_from_raw(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let format = stored_format(bytes)?;
    ogg_from_packets(
        bytes.chunks_exact(format.packet_bytes()),
        format.channels(),
        32_000,
    )
    .map_err(|error| error.to_string())
}

/// Wraps an ordered stream of Opus packets with the original input rate in OpusHead.
pub fn ogg_from_packets<'a>(
    packets: impl IntoIterator<Item = &'a [u8]>,
    channels: u8,
    input_rate: u32,
) -> io::Result<Vec<u8>> {
    let mut writer = OggOpusWriter::new(Vec::new(), channels, input_rate)?;
    for packet in packets {
        writer.append(packet)?;
    }
    writer.finish()
}

/// Writes Ogg pages incrementally. One second of audio or a full lacing table flushes a page.
pub struct OggOpusWriter<W> {
    output: W,
    sequence: u32,
    granule: u64,
    pending_samples: u32,
    lacing: Vec<u8>,
    body: Vec<u8>,
    failed: bool,
}

impl<W: Write> OggOpusWriter<W> {
    pub fn new(output: W, channels: u8, input_rate: u32) -> io::Result<Self> {
        if !(1..=2).contains(&channels) {
            return Err(invalid("Opus needs one or two channels."));
        }
        let mut writer = Self {
            output,
            sequence: 0,
            granule: 0,
            pending_samples: 0,
            lacing: Vec::new(),
            body: Vec::new(),
            failed: false,
        };
        let mut head = [0; 19];
        head[..8].copy_from_slice(b"OpusHead");
        head[8] = 1;
        head[9] = channels;
        head[12..16].copy_from_slice(&input_rate.to_le_bytes());
        writer.write_header(2, &head)?;

        let mut tags = b"OpusTags".to_vec();
        tags.extend_from_slice(&(VENDOR.len() as u32).to_le_bytes());
        tags.extend_from_slice(VENDOR);
        tags.extend_from_slice(&0u32.to_le_bytes());
        writer.write_header(0, &tags)?;
        Ok(writer)
    }

    pub fn duration_ms(&self) -> u64 {
        (self.granule + u64::from(self.pending_samples)) / SAMPLES_PER_MS
    }

    pub fn append(&mut self, packet: &[u8]) -> io::Result<()> {
        if self.failed {
            return Err(io::Error::other("An Ogg page write already failed."));
        }
        let samples = packet_samples(packet).map_err(invalid)?;
        let segments = packet.len() / 255 + 1;
        if segments > MAX_SEGMENTS {
            return Err(invalid("Opus packet is too large for a Note Ogg page."));
        }
        if self.lacing.len() + segments > MAX_SEGMENTS {
            self.write_page(0)?;
        }
        self.lacing.resize(self.lacing.len() + segments - 1, 255);
        self.lacing.push((packet.len() % 255) as u8);
        self.body.extend_from_slice(packet);
        self.pending_samples += samples;
        if self.pending_samples >= CLOCK_HZ || self.lacing.len() == MAX_SEGMENTS {
            self.write_page(0)?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<W> {
        self.write_page(4)?;
        Ok(self.output)
    }

    fn write_header(&mut self, flags: u8, packet: &[u8]) -> io::Result<()> {
        self.lacing.push(packet.len() as u8);
        self.body.extend_from_slice(packet);
        self.write_page(flags)
    }

    fn write_page(&mut self, flags: u8) -> io::Result<()> {
        if self.failed {
            return Err(io::Error::other("An Ogg page write already failed."));
        }
        let granule = self.granule + u64::from(self.pending_samples);
        let bytes = page::encode(flags, granule, 1, self.sequence, &self.lacing, &self.body);
        if let Err(error) = self
            .output
            .write_all(&bytes)
            .and_then(|()| self.output.flush())
        {
            self.failed = true;
            return Err(error);
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.granule = granule;
        self.pending_samples = 0;
        self.lacing.clear();
        self.body.clear();
        Ok(())
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
