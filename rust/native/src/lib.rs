use std::io::Cursor;
use std::num::NonZero;
use std::sync::{Mutex, mpsc};
use std::thread;

use ::rodio::buffer::SamplesBuffer;
use ::rodio::{Decoder, DeviceSinkBuilder, Player as RodioPlayer, Source};
use scarf::OwnedBytes;

enum OutputCmd {
    NewPlayer(mpsc::Sender<RodioPlayer>),
    Shutdown,
}

#[scarf::bridge]
#[allow(clippy::needless_pass_by_value)]
pub mod rodio {
    use super::{
        Cursor, Decoder, DeviceSinkBuilder, Mutex, NonZero, OutputCmd, OwnedBytes, RodioPlayer,
        SamplesBuffer, Source, mpsc, thread,
    };

    #[scarf(pod)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct AudioInfo {
        pub channels: u16,
        pub sample_rate: u32,
        pub total_samples: usize,
    }

    #[scarf(pod)]
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Sample {
        pub value: f32,
    }

    #[scarf(export)]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum RodioError {
        Device(String),
        Decode(String),
        InvalidFormat(String),
        Closed,
        BufferTooSmall { need: usize, got: usize },
    }

    #[scarf(object)]
    pub struct AudioOutput {
        tx: Mutex<Option<mpsc::Sender<OutputCmd>>>,
        thread: Mutex<Option<thread::JoinHandle<()>>>,
    }

    impl Drop for AudioOutput {
        fn drop(&mut self) {
            if let Some(tx) = self.tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = tx.send(OutputCmd::Shutdown);
            }
            if let Some(handle) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = handle.join();
            }
        }
    }

    #[scarf(object)]
    pub struct Player {
        inner: RodioPlayer,
    }

    fn open_decoder(data: &[u8]) -> Result<Decoder<Cursor<Vec<u8>>>, RodioError> {
        Decoder::new(Cursor::new(data.to_vec())).map_err(|err| RodioError::Decode(err.to_string()))
    }

    #[derive(Clone, Copy)]
    enum FastWavEncoding {
        Pcm16,
        Float32,
    }

    struct FastWav<'a> {
        channels: u16,
        sample_rate: u32,
        encoding: FastWavEncoding,
        pcm: &'a [u8],
    }

    fn parse_fast_wav(data: &[u8]) -> Option<FastWav<'_>> {
        if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
            return None;
        }
        let mut pos = 12usize;
        let mut fmt: Option<(u16, u32, FastWavEncoding)> = None;
        let mut pcm: Option<&[u8]> = None;

        while pos + 8 <= data.len() {
            let id = &data[pos..pos + 4];
            let chunk_len =
                u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]])
                    as usize;
            let body_start = pos + 8;
            let body_end = body_start.checked_add(chunk_len)?.min(data.len());
            let body = &data[body_start..body_end];

            if id == b"fmt " && body.len() >= 16 {
                let audio_format = u16::from_le_bytes([body[0], body[1]]);
                let channels = u16::from_le_bytes([body[2], body[3]]);
                let sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                let bits_per_sample = u16::from_le_bytes([body[14], body[15]]);
                if channels == 0 || sample_rate == 0 {
                    return None;
                }
                let encoding = match (audio_format, bits_per_sample) {
                    (1, 16) => FastWavEncoding::Pcm16,
                    (3, 32) => FastWavEncoding::Float32,
                    _ => return None,
                };
                fmt = Some((channels, sample_rate, encoding));
            } else if id == b"data" {
                pcm = Some(body);
                if fmt.is_some() {
                    break;
                }
            }

            // RIFF chunks are word-aligned (padded to even byte size).
            let padded = chunk_len + (chunk_len & 1);
            pos = body_start.checked_add(padded)?;
        }

        let (channels, sample_rate, encoding) = fmt?;
        let pcm = pcm?;
        Some(FastWav {
            channels,
            sample_rate,
            encoding,
            pcm,
        })
    }

    impl AudioOutput {
        #[scarf(export)]
        pub fn open_default() -> Result<Self, RodioError> {
            let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();
            let (cmd_tx, cmd_rx) = mpsc::channel::<OutputCmd>();

            let handle = thread::Builder::new()
                .name("zerocgo-rodio-output".to_string())
                .spawn(move || {
                    let mut sink = match DeviceSinkBuilder::open_default_sink() {
                        Ok(sink) => {
                            let _ = init_tx.send(Ok(()));
                            sink
                        }
                        Err(err) => {
                            let _ = init_tx.send(Err(err.to_string()));
                            return;
                        }
                    };
                    sink.log_on_drop(false);
                    while let Ok(cmd) = cmd_rx.recv() {
                        match cmd {
                            OutputCmd::NewPlayer(reply) => {
                                let _ = reply.send(RodioPlayer::connect_new(sink.mixer()));
                            }
                            OutputCmd::Shutdown => break,
                        }
                    }
                })
                .map_err(|err| RodioError::Device(err.to_string()))?;

            match init_rx.recv() {
                Ok(Ok(())) => Ok(Self {
                    tx: Mutex::new(Some(cmd_tx)),
                    thread: Mutex::new(Some(handle)),
                }),
                Ok(Err(msg)) => {
                    let _ = handle.join();
                    Err(RodioError::Device(msg))
                }
                Err(_) => {
                    let _ = handle.join();
                    Err(RodioError::Device(
                        "audio output thread exited before initialization".to_string(),
                    ))
                }
            }
        }

        #[scarf(export)]
        pub fn new_player(&self) -> Result<Player, RodioError> {
            let guard = self.tx.lock().unwrap_or_else(|e| e.into_inner());
            let Some(tx) = guard.as_ref() else {
                return Err(RodioError::Closed);
            };
            let (reply_tx, reply_rx) = mpsc::channel();
            tx.send(OutputCmd::NewPlayer(reply_tx))
                .map_err(|_| RodioError::Closed)?;
            let inner = reply_rx.recv().map_err(|_| RodioError::Closed)?;
            Ok(Player { inner })
        }
    }

    impl Player {
        #[scarf(export)]
        pub fn append_bytes(&self, data: &[u8]) -> Result<(), RodioError> {
            let decoder = open_decoder(data)?;
            self.inner.append(decoder);
            Ok(())
        }

        #[scarf(export)]
        pub fn append_pcm_f32(
            &self,
            channels: u16,
            sample_rate: u32,
            samples: &[Sample],
        ) -> Result<(), RodioError> {
            let Some(ch) = NonZero::new(channels) else {
                return Err(RodioError::InvalidFormat(
                    "channels must be non-zero".to_string(),
                ));
            };
            let Some(rate) = NonZero::new(sample_rate) else {
                return Err(RodioError::InvalidFormat(
                    "sample_rate must be non-zero".to_string(),
                ));
            };
            let raw: Vec<f32> = samples.iter().map(|s| s.value).collect();
            self.inner.append(SamplesBuffer::new(ch, rate, raw));
            Ok(())
        }

        #[scarf(export)]
        pub fn play(&self) {
            self.inner.play();
        }

        #[scarf(export)]
        pub fn pause(&self) {
            self.inner.pause();
        }

        #[scarf(export)]
        pub fn stop(&self) {
            self.inner.stop();
        }

        #[scarf(export)]
        pub fn clear(&self) {
            self.inner.clear();
        }

        #[scarf(export)]
        pub fn set_volume(&self, volume: f32) {
            self.inner.set_volume(volume);
        }

        #[scarf(export)]
        pub fn volume(&self) -> f32 {
            self.inner.volume()
        }

        #[scarf(export)]
        pub fn set_speed(&self, speed: f32) {
            self.inner.set_speed(speed);
        }

        #[scarf(export)]
        pub fn speed(&self) -> f32 {
            self.inner.speed()
        }

        #[scarf(export)]
        pub fn is_paused(&self) -> bool {
            self.inner.is_paused()
        }

        #[scarf(export)]
        pub fn is_empty(&self) -> bool {
            self.inner.empty()
        }

        #[scarf(export)]
        pub fn len(&self) -> usize {
            self.inner.len()
        }
    }

    #[scarf(export)]
    pub fn probe(data: &[u8]) -> Result<AudioInfo, RodioError> {
        if let Some(wav) = parse_fast_wav(data) {
            let total_samples = match wav.encoding {
                FastWavEncoding::Pcm16 => wav.pcm.len() / 2,
                FastWavEncoding::Float32 => wav.pcm.len() / 4,
            };
            return Ok(AudioInfo {
                channels: wav.channels,
                sample_rate: wav.sample_rate,
                total_samples,
            });
        }
        let decoder = open_decoder(data)?;
        let channels = decoder.channels().get();
        let sample_rate = decoder.sample_rate().get();
        let total_samples = match decoder.total_duration() {
            Some(dur) => {
                let frames = (dur.as_secs_f64() * f64::from(sample_rate)).round() as usize;
                frames.saturating_mul(usize::from(channels))
            }
            None => 0,
        };
        Ok(AudioInfo {
            channels,
            sample_rate,
            total_samples,
        })
    }

    #[scarf(export)]
    pub fn decode_f32_pcm(data: &[u8]) -> Result<OwnedBytes, RodioError> {
        if let Some(wav) = parse_fast_wav(data) {
            let bytes = match wav.encoding {
                FastWavEncoding::Pcm16 => {
                    let chunks = wav.pcm.as_chunks::<2>().0;
                    let mut out = Vec::with_capacity(chunks.len() * 4);
                    for &pair in chunks {
                        let sample = f32::from(i16::from_le_bytes(pair)) * (1.0 / 32768.0);
                        out.extend_from_slice(&sample.to_le_bytes());
                    }
                    out
                }
                FastWavEncoding::Float32 => {
                    let len = wav.pcm.len() & !3;
                    wav.pcm[..len].to_vec()
                }
            };
            return Ok(OwnedBytes::from(bytes));
        }
        let decoder = open_decoder(data)?;
        let mut bytes = Vec::new();
        for s in decoder {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        Ok(OwnedBytes::from(bytes))
    }

    #[scarf(export)]
    pub fn decode_f32_into(data: &[u8], dst: &mut [Sample]) -> Result<AudioInfo, RodioError> {
        if let Some(wav) = parse_fast_wav(data) {
            match wav.encoding {
                FastWavEncoding::Pcm16 => {
                    let chunks = wav.pcm.as_chunks::<2>().0;
                    if dst.len() < chunks.len() {
                        return Err(RodioError::BufferTooSmall {
                            need: chunks.len(),
                            got: dst.len(),
                        });
                    }
                    for (slot, &pair) in dst.iter_mut().zip(chunks) {
                        slot.value = f32::from(i16::from_le_bytes(pair)) * (1.0 / 32768.0);
                    }
                    return Ok(AudioInfo {
                        channels: wav.channels,
                        sample_rate: wav.sample_rate,
                        total_samples: chunks.len(),
                    });
                }
                FastWavEncoding::Float32 => {
                    let chunks = wav.pcm.as_chunks::<4>().0;
                    if dst.len() < chunks.len() {
                        return Err(RodioError::BufferTooSmall {
                            need: chunks.len(),
                            got: dst.len(),
                        });
                    }
                    for (slot, &quad) in dst.iter_mut().zip(chunks) {
                        slot.value = f32::from_le_bytes(quad);
                    }
                    return Ok(AudioInfo {
                        channels: wav.channels,
                        sample_rate: wav.sample_rate,
                        total_samples: chunks.len(),
                    });
                }
            }
        }
        let decoder = open_decoder(data)?;
        let channels = decoder.channels().get();
        let sample_rate = decoder.sample_rate().get();
        let mut written = 0usize;
        for sample in decoder {
            if let Some(slot) = dst.get_mut(written) {
                slot.value = sample;
            }
            written += 1;
        }
        if written > dst.len() {
            return Err(RodioError::BufferTooSmall {
                need: written,
                got: dst.len(),
            });
        }
        Ok(AudioInfo {
            channels,
            sample_rate,
            total_samples: written,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::rodio::*;

    fn test_wav(sample_rate: u32, samples: &[i16]) -> Vec<u8> {
        let data_len = (samples.len() * 2) as u32;
        let riff_len = 36 + data_len;
        let mut out = Vec::with_capacity((44 + data_len) as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_len.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
        out.extend_from_slice(&2u16.to_le_bytes()); // block align
        out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for &s in samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    #[test]
    fn probes_and_decodes_wav() {
        let wav = test_wav(44_100, &[0, 16_384, -16_384, 32_767]);
        let info = probe(&wav).unwrap();
        assert_eq!(info.channels, 1);
        assert_eq!(info.sample_rate, 44_100);

        let mut dst = vec![Sample { value: 0.0 }; 4];
        let decoded = decode_f32_into(&wav, &mut dst).unwrap();
        assert_eq!(decoded.total_samples, 4);
        assert!(dst[0].value.abs() < 1e-4);
        assert!((dst[1].value - 0.5).abs() < 1e-3);
        assert!((dst[2].value + 0.5).abs() < 1e-3);
        assert!(dst[3].value > 0.99);
    }
}
