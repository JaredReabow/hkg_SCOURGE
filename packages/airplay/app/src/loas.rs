// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Minimal LOAS/LATM and ADTS framing for the two audio codings the receiver
//! can pass to the vendor `aacparse`/`avdec_aac` pipeline.
//!
//! The AirPlay mirror stream sends raw AAC-ELD access units. They have no
//! start code and no sample rate of their own, so a byte-stream decoder cannot
//! find their boundaries. LOAS supplies both: a syncword, a length and a
//! StreamMuxConfig carrying the AudioSpecificConfig. HLS sends AAC-LC, for
//! which ADTS is the smaller, conventional wrapper.

use anyhow::{Result, bail};
use rust_airplay::{AudioCodec, AudioConfig};

#[derive(Debug)]
pub enum AudioMuxer {
    Loas(LoasMuxer),
    Adts(AdtsMuxer),
}

impl AudioMuxer {
    pub fn new(config: &AudioConfig) -> Result<Self> {
        match config.codec {
            AudioCodec::AacEld => Ok(Self::Loas(LoasMuxer::new(config)?)),
            AudioCodec::AacLc => Ok(Self::Adts(AdtsMuxer::new(config)?)),
            AudioCodec::Alac => bail!("ALAC audio is not supported by this renderer"),
            _ => bail!("unsupported audio coding"),
        }
    }

    pub fn frame(&self, payload: &[u8]) -> Result<Vec<u8>> {
        match self {
            Self::Loas(muxer) => muxer.frame(payload),
            Self::Adts(muxer) => muxer.frame(payload),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LoasMuxer {
    sampling_frequency_index: u8,
    channels: u8,
    frame_length_480: bool,
}

/// The 4-byte AudioSpecificConfig for the ELD stream. The appsrc helper needs
/// it as `codec_data`; the LOAS muxer writes the same fields inline.
pub fn eld_asc(config: &AudioConfig) -> Result<[u8; 4]> {
    let muxer = LoasMuxer::new(config)?;
    let mut bits = BitWriter::default();
    bits.write(31, 5);
    bits.write(39 - 32, 6);
    bits.write(u32::from(muxer.sampling_frequency_index), 4);
    bits.write(u32::from(muxer.channels), 4);
    bits.write(u32::from(muxer.frame_length_480), 1);
    bits.write(0, 1); // dependsOnCoreCoder
    bits.write(0, 1); // extensionFlag
    bits.write(0, 10); // ELD-specific config, all disabled
    let bytes = bits.finish();
    if bytes.len() != 4 {
        bail!("AAC-ELD AudioSpecificConfig is not four bytes");
    }
    let mut asc = [0u8; 4];
    asc.copy_from_slice(&bytes);
    Ok(asc)
}

impl LoasMuxer {
    pub fn new(config: &AudioConfig) -> Result<Self> {
        let sampling_frequency_index = frequency_index(config.sample_rate)
            .ok_or_else(|| anyhow::anyhow!("unsupported AAC sample rate {}", config.sample_rate))?;
        if config.channels == 0 || config.channels > 7 {
            bail!("unsupported AAC channel count {}", config.channels);
        }
        let frame_length_480 = match config.samples_per_frame {
            480 => true,
            512 => false,
            other => bail!("unsupported AAC-ELD frame length {other}"),
        };
        Ok(Self {
            sampling_frequency_index,
            channels: config.channels,
            frame_length_480,
        })
    }

    pub fn frame(&self, payload: &[u8]) -> Result<Vec<u8>> {
        if payload.is_empty() {
            bail!("empty AAC frame");
        }
        if payload.len() > 0x1fff {
            bail!("AAC frame is too large for one LOAS element");
        }
        let mut bits = BitWriter::default();
        // AudioMuxElement: useSameStreamMux = 0, then a complete StreamMuxConfig.
        bits.write(0, 1);
        // StreamMuxConfig
        bits.write(0, 1); // audioMuxVersion = 0
        bits.write(1, 1); // allStreamsSameTimeFraming
        bits.write(0, 6); // numSubFrames
        bits.write(0, 4); // numProgram
        bits.write(0, 3); // numLayer
        // AudioSpecificConfig, matching LIVI's 32-bit ELD config:
        // AOT escape + AOT 39, frequency index, channels, frameLengthFlag,
        // then zeroed ELD-specific/depends/extension fields.
        bits.write(31, 5);
        bits.write(39 - 32, 6);
        bits.write(u32::from(self.sampling_frequency_index), 4);
        bits.write(u32::from(self.channels), 4);
        bits.write(u32::from(self.frame_length_480), 1);
        bits.write(0, 1); // dependsOnCoreCoder
        bits.write(0, 1); // extensionFlag
        bits.write(0, 10); // ELD-specific config, all disabled
        // StreamMuxConfig continuation.
        bits.write(0, 3); // frameLengthType = 0
        bits.write(0xff, 8); // latmBufferFullness
        bits.write(0, 1); // otherDataPresent
        bits.write(0, 1); // crcCheckPresent
        // PayloadLengthInfo. A length of 255 or more is escaped by 0xff.
        let mut remaining = payload.len();
        while remaining >= 255 {
            bits.write(255, 8);
            remaining -= 255;
        }
        bits.write(remaining as u32, 8);
        let mut body = bits.finish();
        body.extend_from_slice(payload);
        if body.len() > 0x1fff {
            bail!("AAC LOAS element is too large");
        }

        let mut out = Vec::with_capacity(3 + body.len());
        let mut header = BitWriter::default();
        header.write(0x2b7, 11);
        header.write(body.len() as u32, 13);
        out.extend_from_slice(&header.finish());
        out.extend_from_slice(&body);
        Ok(out)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AdtsMuxer {
    sampling_frequency_index: u8,
    channels: u8,
}

impl AdtsMuxer {
    pub fn new(config: &AudioConfig) -> Result<Self> {
        let sampling_frequency_index = frequency_index(config.sample_rate)
            .ok_or_else(|| anyhow::anyhow!("unsupported AAC sample rate {}", config.sample_rate))?;
        if config.channels == 0 || config.channels > 7 {
            bail!("unsupported AAC channel count {}", config.channels);
        }
        Ok(Self {
            sampling_frequency_index,
            channels: config.channels,
        })
    }

    pub fn frame(&self, payload: &[u8]) -> Result<Vec<u8>> {
        if payload.is_empty() {
            bail!("empty AAC frame");
        }
        let frame_length = payload.len() + 7;
        if frame_length > 0x1fff {
            bail!("AAC frame is too large for one ADTS frame");
        }
        let mut out = Vec::with_capacity(frame_length);
        out.push(0xff);
        out.push(0xf1); // MPEG-4, layer 0, no CRC
        let profile = 1u8; // AAC-LC
        out.push((profile << 6) | (self.sampling_frequency_index << 2) | (self.channels >> 2));
        out.push(((self.channels & 0x03) << 6) | ((frame_length >> 11) as u8 & 0x03));
        out.push((frame_length >> 3) as u8);
        out.push(((frame_length & 0x07) as u8) << 5 | 0x1f);
        out.push(0xfc);
        out.extend_from_slice(payload);
        Ok(out)
    }
}

fn frequency_index(rate: u32) -> Option<u8> {
    Some(match rate {
        96_000 => 0,
        88_200 => 1,
        64_000 => 2,
        48_000 => 3,
        44_100 => 4,
        32_000 => 5,
        24_000 => 6,
        22_050 => 7,
        16_000 => 8,
        12_000 => 9,
        11_025 => 10,
        8_000 => 11,
        7_350 => 12,
        _ => return None,
    })
}

#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    current: u8,
    filled: u8,
}

impl BitWriter {
    fn write(&mut self, value: u32, bits: u8) {
        for shift in (0..bits).rev() {
            let bit = ((value >> shift) & 1) as u8;
            self.current = (self.current << 1) | bit;
            self.filled += 1;
            if self.filled == 8 {
                self.bytes.push(self.current);
                self.current = 0;
                self.filled = 0;
            }
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.filled > 0 {
            self.current <<= 8 - self.filled;
            self.bytes.push(self.current);
        }
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eld() -> AudioConfig {
        AudioConfig {
            codec: AudioCodec::AacEld,
            sample_rate: 44_100,
            channels: 2,
            samples_per_frame: 480,
        }
    }

    #[test]
    fn the_eld_config_matches_the_vendor_formula() {
        let muxer = LoasMuxer::new(&eld()).unwrap();
        let frame = muxer.frame(&[1, 2, 3]).unwrap();
        let sync = ((u32::from(frame[0]) << 3) | (u32::from(frame[1]) >> 5)) & 0x7ff;
        assert_eq!(sync, 0x2b7);
        let body_len = (((frame[1] as usize & 0x1f) << 8) | frame[2] as usize) as usize;
        assert_eq!(body_len, frame.len() - 3);
        // The AudioSpecificConfig starts after useSameStreamMux and the first
        // fifteen StreamMuxConfig bits, i.e. at body byte 2 / frame byte 5.
        // Its first 32 bits are f8e85000 for 44.1 kHz stereo ELD with the
        // 480-sample frame flag.
        let mut bits = 0u64;
        for index in 0..32 {
            let byte = frame[5 + index / 8];
            bits = (bits << 1) | u64::from((byte >> (7 - index % 8)) & 1);
        }
        assert_eq!(bits as u32, 0xf8e8_5000);
        assert_eq!(eld_asc(&eld()).unwrap(), [0xf8, 0xe8, 0x50, 0x00]);
        let mut config = eld();
        config.sample_rate = 48_000;
        assert_eq!(eld_asc(&config).unwrap(), [0xf8, 0xe6, 0x50, 0x00]);
    }

    #[test]
    fn a_long_payload_is_split_across_length_bytes() {
        let muxer = LoasMuxer::new(&eld()).unwrap();
        let payload = vec![0u8; 600];
        let frame = muxer.frame(&payload).unwrap();
        let body_len = (((frame[1] as usize & 0x1f) << 8) | frame[2] as usize) as usize;
        assert_eq!(body_len, frame.len() - 3);
        // 61 bits of StreamMuxConfig (8 bytes), three length bytes, then the
        // 600-byte payload, behind the three-byte LOAS header.
        assert_eq!(frame.len(), 3 + 8 + 3 + 600);
    }

    #[test]
    fn adts_lc_header_is_well_formed() {
        let config = AudioConfig {
            codec: AudioCodec::AacLc,
            sample_rate: 44_100,
            channels: 2,
            samples_per_frame: 1024,
        };
        let muxer = AdtsMuxer::new(&config).unwrap();
        let frame = muxer.frame(&[9u8; 100]).unwrap();
        assert_eq!(&frame[..2], &[0xff, 0xf1]);
        assert_eq!((frame[2] >> 2) & 0x0f, 4);
        let length = (((frame[3] as usize & 0x03) << 11)
            | ((frame[4] as usize) << 3)
            | ((frame[5] as usize) >> 5)) as usize;
        assert_eq!(length, 107);
    }

    #[test]
    fn unsupported_rate_and_alac_are_refused() {
        let mut config = eld();
        config.sample_rate = 12345;
        assert!(LoasMuxer::new(&config).is_err());
        config = eld();
        config.codec = AudioCodec::Alac;
        assert!(AudioMuxer::new(&config).is_err());
    }
}
