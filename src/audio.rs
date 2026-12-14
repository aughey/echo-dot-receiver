use anyhow::{Result, ensure};
use std::io::Cursor;

pub fn wav(pcm: &[u8]) -> Result<Vec<u8>> {
    ensure!(pcm.len().is_multiple_of(2), "odd PCM length");
    let mut out = Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(
            &mut out,
            hound::WavSpec {
                channels: 1,
                sample_rate: 16000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for s in pcm.as_chunks::<2>().0 {
            writer.write_sample(i16::from_le_bytes([s[0], s[1]]))?;
        }
        writer.finalize()?;
    }
    Ok(out.into_inner())
}
pub fn pcm(wav: &[u8]) -> Result<Vec<u8>> {
    let mut r = hound::WavReader::new(Cursor::new(wav))?;
    let s = r.spec();
    ensure!(
        s.channels == 1
            && s.sample_rate == 16000
            && s.bits_per_sample == 16
            && s.sample_format == hound::SampleFormat::Int,
        "requires 16kHz mono signed 16-bit WAV"
    );
    let samples: Vec<i16> = r.samples().collect::<Result<_, _>>()?;
    Ok(samples.iter().flat_map(|s| s.to_le_bytes()).collect())
}
pub fn level(pcm: &[u8]) -> f32 {
    let n = pcm.len() / 2;
    if n == 0 {
        return 0.;
    }
    (pcm.as_chunks::<2>()
        .0
        .iter()
        .map(|b| {
            let s = i16::from_le_bytes([b[0], b[1]]) as f64;
            s * s
        })
        .sum::<f64>()
        / n as f64)
        .sqrt() as f32
        / 32768.
}
