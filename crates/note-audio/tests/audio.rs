use std::fs::{self, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::PathBuf;

use note_audio::{
    duration_ms, ogg_from_packets, ogg_from_raw, packet_samples, seal_partial, stored_format,
    PartialRecording, StoredFormat,
};

#[test]
fn raw_mono_and_stereo_use_packet_toc_and_keep_the_packets() {
    for (toc, width, format) in [
        (0xf8, 40, StoredFormat::Mono),
        (0xfc, 80, StoredFormat::Stereo),
    ] {
        let mut packet = vec![0; width];
        packet[0] = toc;
        packet[width / 2] = toc;
        let raw = packet.repeat(2);
        assert_eq!(stored_format(&raw), Ok(format));
        let ogg = ogg_from_raw(&raw).unwrap();
        assert_eq!(ogg[37], format.channels());
        assert_eq!(&ogg[ogg.len() - raw.len()..], raw);
        assert_eq!(duration_ms(&ogg).unwrap(), 40);
    }
}

#[test]
fn rejects_bad_stored_packets_without_dropping_bytes() {
    assert!(ogg_from_raw(&[]).is_err());
    assert!(ogg_from_raw(&[0xf8; 41]).is_err());
    let mut raw = [0xf8; 80];
    raw[40] = 0xfc;
    assert!(ogg_from_raw(&raw).is_err());
    raw[40] = 0xf0;
    assert!(ogg_from_raw(&raw).is_err());
    raw[40] = 0xf9;
    assert!(ogg_from_raw(&raw).is_err());
}

#[test]
fn packet_clock_accounts_for_opus_frame_count() {
    assert_eq!(packet_samples(&[0xf8]), Ok(960));
    assert_eq!(packet_samples(&[0xf9]), Ok(1920));
    assert_eq!(packet_samples(&[0xfb, 6]), Ok(5760));
    assert!(packet_samples(&[0xfb, 7]).is_err());
    assert!(packet_samples(&[0xfb, 0]).is_err());
    assert!(packet_samples(&[0xfb]).is_err());
}

fn temp_recording() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "note-audio-{}-{:?}.partial",
        std::process::id(),
        std::thread::current().id()
    ));
    assert!(!path.exists());
    path
}

#[test]
fn seals_a_crashed_recording_and_is_idempotent() -> io::Result<()> {
    let path = temp_recording();
    let packet = [0xf8; 40];
    let mut recording = PartialRecording::create(&path, 1, 16_000)?;
    for _ in 0..75 {
        recording.append(&packet)?;
    }
    drop(recording);
    assert!(PartialRecording::create(&path, 1, 16_000).is_err());

    OpenOptions::new()
        .append(true)
        .open(&path)?
        .write_all(b"OggS\0\x04")?;
    assert!(duration_ms(&fs::read(&path)?).is_err());
    assert_eq!(seal_partial(&path)?, 1000);
    let repaired = fs::read(&path)?;
    assert_eq!(duration_ms(&repaired)?, 1000);
    assert_eq!(seal_partial(&path)?, 1000);
    assert_eq!(fs::read(&path)?, repaired);
    fs::remove_file(path)
}

#[test]
fn discards_a_complete_last_page_with_bad_crc() -> io::Result<()> {
    let path = temp_recording();
    let mut recording = PartialRecording::create(&path, 2, 32_000)?;
    for _ in 0..75 {
        recording.append(&[0xfc; 80])?;
    }
    assert_eq!(recording.finish()?, 1500);

    let mut file = OpenOptions::new().write(true).open(&path)?;
    file.seek(SeekFrom::End(-1))?;
    file.write_all(&[0])?;
    drop(file);
    assert!(duration_ms(&fs::read(&path)?).is_err());
    assert_eq!(seal_partial(&path)?, 1000);
    assert_eq!(duration_ms(&fs::read(&path)?)?, 1000);
    fs::remove_file(path)
}

#[test]
fn headers_only_partial_is_preserved() -> io::Result<()> {
    let path = temp_recording();
    drop(PartialRecording::create(&path, 1, 16_000)?);
    let bytes = fs::read(&path)?;
    assert_eq!(seal_partial(&path)?, 0);
    assert_eq!(fs::read(&path)?, bytes);
    fs::remove_file(path)
}

#[test]
fn calculates_duration_for_exact_page_boundaries() -> io::Result<()> {
    let packet = [0xf8; 40];
    let ogg = ogg_from_packets(std::iter::repeat_n(packet.as_slice(), 50), 1, 16_000)?;
    assert_eq!(duration_ms(&ogg)?, 1000);
    let mut trailing = ogg;
    trailing.extend_from_slice(b"OggS");
    assert!(duration_ms(&trailing).is_err());
    Ok(())
}

#[test]
fn a_short_write_cannot_be_retried_over_a_torn_page() -> io::Result<()> {
    use std::cell::Cell;

    struct LimitedOutput<'a> {
        remaining: usize,
        written: &'a Cell<usize>,
    }

    impl Write for LimitedOutput<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let count = self.remaining.min(bytes.len());
            self.remaining -= count;
            self.written.set(self.written.get() + count);
            Ok(count)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let written = Cell::new(0);
    let mut recorder = note_audio::OggOpusWriter::new(
        LimitedOutput {
            remaining: 110,
            written: &written,
        },
        1,
        16_000,
    )?;
    let packet = [0xf8; 40];
    for _ in 0..49 {
        recorder.append(&packet)?;
    }
    assert_eq!(
        recorder.append(&packet).unwrap_err().kind(),
        io::ErrorKind::WriteZero
    );
    assert_eq!(written.get(), 110);
    assert!(recorder.append(&packet).is_err());
    assert!(recorder.finish().is_err());
    assert_eq!(written.get(), 110);
    Ok(())
}
