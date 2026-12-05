//! A finite generated WAV reader; samples are produced on demand, without a file.

use std::io::{self, Read};

pub fn tone() -> impl Read + Send + Sync {
    let samples = 48_000 * 3;
    let data_size = samples * 2u32;
    let mut header = b"RIFF".to_vec();
    header.extend((36 + data_size).to_le_bytes());
    header.extend(b"WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00");
    header.extend(48_000u32.to_le_bytes());
    header.extend(96_000u32.to_le_bytes());
    header.extend(b"\x02\x00\x10\x00data");
    header.extend(data_size.to_le_bytes());
    io::Cursor::new(header).chain(Tone {
        byte: 0,
        length: data_size as usize,
    })
}

struct Tone {
    byte: usize,
    length: usize,
}

impl Read for Tone {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let count = output.len().min(self.length - self.byte);
        for byte in &mut output[..count] {
            let phase = (self.byte / 2) as f64 * 440.0 * std::f64::consts::TAU / 48_000.0;
            let sample = (phase.sin() * 2000.0) as i16;
            *byte = sample.to_le_bytes()[self.byte % 2];
            self.byte += 1;
        }
        Ok(count)
    }
}
