use std::{error::Error, fs, path::Path};

use note_audio::{ogg_from_packets, seal_partial, PartialRecording};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let fixture = args.next().ok_or("Missing fixture path.")?;
    let output = args.next().ok_or("Missing output directory.")?;
    let packet_count = args.next().ok_or("Missing packet count.")?.parse()?;
    let channels = args.next().ok_or("Missing channel count.")?.parse()?;
    let sample_rate = args.next().ok_or("Missing sample rate.")?.parse()?;

    let bytes = fs::read(fixture)?;
    let mut input = bytes.as_slice();
    let mut packets = Vec::new();
    while !input.is_empty() {
        let (length, tail) = input
            .split_first_chunk::<2>()
            .ok_or("Truncated packet length.")?;
        let length = usize::from(u16::from_le_bytes(*length));
        let (packet, rest) = tail.split_at_checked(length).ok_or("Truncated packet.")?;
        packets.push(packet);
        input = rest;
    }
    if packets.len() != packet_count {
        return Err("Wrong fixture packet count.".into());
    }

    let output = Path::new(&output);
    let last = packets
        .len()
        .checked_sub(1)
        .ok_or("The fixture is empty.")?;
    let ranges = std::iter::once(format!("0:{last}")).chain(args);
    for (index, range) in ranges.enumerate() {
        let (first, last) = range
            .split_once(':')
            .ok_or("Expected first:last packet range.")?;
        let slice = packets
            .get(first.parse::<usize>()?..=last.parse::<usize>()?)
            .ok_or("Packet range is outside the fixture.")?;
        let ogg = ogg_from_packets(slice.iter().copied(), channels, sample_rate)?;
        fs::write(output.join(format!("file{index}.opus")), ogg)?;
    }

    let partial = output.join("recovered.partial");
    let mut recording = PartialRecording::create(&partial, channels, sample_rate)?;
    for packet in packets
        .get(..55)
        .ok_or("The fixture needs at least 55 packets.")?
    {
        recording.append(packet)?;
    }
    recording.finish()?;
    let file = fs::OpenOptions::new().write(true).open(&partial)?;
    file.set_len(file.metadata()?.len() - 7)?;
    drop(file);
    let duration = seal_partial(&partial)?;
    if duration != 1000 {
        return Err(format!("Recovered {duration} ms, expected 1000 ms.").into());
    }
    Ok(())
}
