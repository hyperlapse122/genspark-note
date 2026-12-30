//! Runs the manufacturer firmware. The files are not part of this repository, so the test is
//! ignored by default. docs/firmware.md lists the variables and the command.

use std::path::{Path, PathBuf};
use std::{env, fs};

use note_firmware::{Run, Session};

fn variable(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("set {name}, see docs/firmware.md"))
}

fn le(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .rev()
        .fold(0, |value, byte| value << 8 | u64::from(*byte))
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            crc >> 1 ^ if crc & 1 != 0 { 0xedb8_8320 } else { 0 }
        })
    })
}

/// Files in the root directory of an exFAT volume. Each must be stored in one run of clusters.
fn root_files(card: &Path) -> Vec<(String, Vec<u8>)> {
    let card = fs::read(card).unwrap();
    assert_eq!(&card[3..8], b"EXFAT");
    let sector = 1usize << card[108];
    let cluster = sector << card[109];
    let heap = le(&card[88..92]) as usize * sector;
    let at = |number: u64| heap + (number as usize - 2) * cluster;
    let root = &card[at(le(&card[96..100]))..][..cluster];

    let mut files = Vec::new();
    let mut entries = root
        .as_chunks::<32>()
        .0
        .iter()
        .take_while(|entry| entry[0] != 0);
    while let Some(entry) = entries.next() {
        if entry[0] != 0x85 {
            continue;
        }
        let stream = entries.next().unwrap();
        let name: Vec<u16> = (2..=entry[1])
            .flat_map(|_| entries.next().unwrap()[2..].as_chunks::<2>().0)
            .map(|unit| le(unit) as u16)
            .take(stream[3].into())
            .collect();
        let size = le(&stream[24..32]) as usize;
        assert!(size <= cluster, "one cluster is enough for this test");
        let data = card[at(le(&stream[20..24]))..][..size].to_vec();
        files.push((String::from_utf16(&name).unwrap(), data));
    }
    files
}

#[test]
#[ignore = "needs the firmware image, the mask ROM and Renode"]
fn the_firmware_records_a_tone_to_its_card() {
    let directory = tempfile::tempdir().unwrap();
    let card = directory.path().join("card.img");
    fs::copy(variable("NOTE_FIRMWARE_CARD"), &card).unwrap();
    assert!(
        root_files(&card).is_empty(),
        "start from a formatted, empty card"
    );
    let image = PathBuf::from(variable("NOTE_FIRMWARE_IMAGE"));
    let before = fs::read(&image).unwrap();

    Session {
        image: image.clone(),
        rom: variable("NOTE_FIRMWARE_ROM").into(),
        key: u16::from_str_radix(variable("NOTE_FIRMWARE_KEY").trim_start_matches("0x"), 16)
            .expect("NOTE_FIRMWARE_KEY is hexadecimal"),
        card: Some(card.clone()),
        registered: true,
        run: Run::Record,
    }
    .run()
    .unwrap();

    assert!(
        fs::read(&image).unwrap() == before,
        "the image must stay unmodified"
    );
    let files = root_files(&card);
    let index = files
        .iter()
        .find(|(name, _)| name == "uxfile.dat")
        .expect("the file index");
    let index = String::from_utf8(index.1.clone()).unwrap();
    let recordings: Vec<_> = files
        .iter()
        .filter(|(name, _)| name.ends_with(".raw"))
        .collect();
    let [(name, recording)] = recordings[..] else {
        panic!("expected one recording: {index}")
    };
    assert!(index.contains(&format!("\"name\":\"{name}\"")), "{index}");
    assert!(
        index.contains(&format!("\"size\":{}", recording.len())),
        "{index}"
    );
    assert!(
        index.contains(&format!("\"crc\":\"{}\"", crc32(recording))),
        "{index}"
    );

    let ogg = note_audio::ogg_from_raw(recording).expect("Opus packets of a known size");
    let duration = note_audio::duration_ms(&ogg).unwrap();
    assert!((3_000..6_000).contains(&duration), "{duration} ms");
}
