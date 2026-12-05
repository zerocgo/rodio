#[cfg(feature = "playback")]
use std::fs::File;
#[cfg(feature = "playback")]
use std::future::Future;
use std::io::Cursor;
#[cfg(feature = "playback")]
use std::num::NonZero;
#[cfg(feature = "playback")]
use std::pin::Pin;
#[cfg(feature = "playback")]
use std::sync::{Arc, Condvar, Mutex, Weak, mpsc};
#[cfg(feature = "playback")]
use std::task::{Context, Poll, Waker};
#[cfg(feature = "playback")]
use std::thread;
#[cfg(feature = "playback")]
use std::time::Duration;

#[cfg(feature = "playback")]
use ::rodio::buffer::SamplesBuffer;
#[cfg(feature = "playback")]
use ::rodio::cpal::traits::{DeviceTrait, HostTrait};
use ::rodio::{Decoder, Source};
#[cfg(feature = "playback")]
use ::rodio::{DeviceSinkBuilder, MixerDeviceSink, Player as RodioPlayer, cpal};
use scarf::OwnedBytes;

#[cfg(feature = "playback")]
enum OutputCmd {
    NewPlayer(mpsc::Sender<RodioPlayer>),
    Shutdown,
}

#[cfg(feature = "playback")]
struct WaitInner {
    done: bool,
    cancelled: bool,
    waker: Option<Waker>,
}

#[cfg(feature = "playback")]
struct WaitShared {
    inner: Mutex<WaitInner>,
    cv: Condvar,
}

#[cfg(feature = "playback")]
struct WaitUntilEndFuture {
    player: Weak<RodioPlayer>,
    started: bool,
    shared: Arc<WaitShared>,
}

#[cfg(feature = "playback")]
impl WaitUntilEndFuture {
    fn new(player: Weak<RodioPlayer>) -> Self {
        Self {
            player,
            started: false,
            shared: Arc::new(WaitShared {
                inner: Mutex::new(WaitInner {
                    done: false,
                    cancelled: false,
                    waker: None,
                }),
                cv: Condvar::new(),
            }),
        }
    }
}

#[cfg(feature = "playback")]
impl Drop for WaitUntilEndFuture {
    fn drop(&mut self) {
        {
            let mut guard = self.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.cancelled = true;
            guard.waker = None;
        }
        self.shared.cv.notify_one();
    }
}

#[scarf::bridge]
#[allow(clippy::needless_pass_by_value)]
pub mod rodio {
    #[cfg(feature = "playback")]
    use super::{
        Arc, Context, DeviceSinkBuilder, DeviceTrait, Duration, File, Future, HostTrait,
        MixerDeviceSink, Mutex, NonZero, OutputCmd, Pin, Poll, RodioPlayer, SamplesBuffer,
        WaitUntilEndFuture, Weak, cpal, mpsc, thread,
    };
    use super::{Cursor, Decoder, OwnedBytes, Source};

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
        Seek(String),
        Io(String),
        Closed,
        BufferTooSmall { need: usize, got: usize },
    }

    #[cfg(feature = "playback")]
    impl Future for WaitUntilEndFuture {
        type Output = Result<(), RodioError>;

        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            match self.player.upgrade() {
                Some(player) if !player.empty() => {}
                _ => return Poll::Ready(Ok(())),
            }

            {
                let mut guard = self.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                if guard.done {
                    return Poll::Ready(Ok(()));
                }
                guard.waker = Some(cx.waker().clone());
            }

            if !self.started {
                self.started = true;
                let player = Weak::clone(&self.player);
                let shared = Arc::clone(&self.shared);
                if let Err(err) = thread::Builder::new()
                    .name("zerocgo-rodio-waiter".to_string())
                    .spawn(move || {
                        let mut guard = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                        while !guard.cancelled {
                            let finished = match player.upgrade() {
                                Some(p) => p.empty(),
                                None => true,
                            };
                            if finished {
                                guard.done = true;
                                let waker = guard.waker.take();
                                drop(guard);
                                if let Some(w) = waker {
                                    w.wake();
                                }
                                return;
                            }
                            let (next_guard, _) = shared
                                .cv
                                .wait_timeout(guard, Duration::from_millis(10))
                                .unwrap_or_else(|e| e.into_inner());
                            guard = next_guard;
                        }
                    })
                {
                    return Poll::Ready(Err(RodioError::Device(err.to_string())));
                }
            }

            Poll::Pending
        }
    }

    #[scarf(object)]
    pub struct AudioOutput {
        #[cfg(feature = "playback")]
        tx: Mutex<Option<mpsc::Sender<OutputCmd>>>,
        #[cfg(feature = "playback")]
        thread: Mutex<Option<thread::JoinHandle<()>>>,
    }

    #[cfg(feature = "playback")]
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
        #[cfg(feature = "playback")]
        inner: Arc<RodioPlayer>,
    }

    #[cfg(feature = "playback")]
    fn device_name(device: &::rodio::Device) -> Option<String> {
        device
            .description()
            .ok()
            .map(|desc| desc.name().to_string())
    }

    #[cfg(not(feature = "playback"))]
    fn playback_disabled() -> RodioError {
        RodioError::Device("zerocgo-rodio built without `playback` feature".to_string())
    }

    fn open_decoder(data: &[u8]) -> Result<Decoder<Cursor<Vec<u8>>>, RodioError> {
        let len = u64::try_from(data.len()).unwrap_or(u64::MAX);
        Decoder::builder()
            .with_data(Cursor::new(data.to_vec()))
            .with_byte_len(len)
            .build()
            .map_err(|err| RodioError::Decode(err.to_string()))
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
            let padded = chunk_len.checked_add(chunk_len & 1)?;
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
        #[cfg(feature = "playback")]
        fn spawn_with<F>(opener: F) -> Result<Self, RodioError>
        where
            F: FnOnce() -> Result<MixerDeviceSink, String> + Send + 'static,
        {
            let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();
            let (cmd_tx, cmd_rx) = mpsc::channel::<OutputCmd>();

            let handle = thread::Builder::new()
                .name("zerocgo-rodio-output".to_string())
                .spawn(move || {
                    let mut sink = match opener() {
                        Ok(sink) => {
                            let _ = init_tx.send(Ok(()));
                            sink
                        }
                        Err(err) => {
                            let _ = init_tx.send(Err(err));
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
        pub fn open_default() -> Result<Self, RodioError> {
            #[cfg(feature = "playback")]
            {
                Self::spawn_with(|| {
                    DeviceSinkBuilder::open_default_sink().map_err(|err| err.to_string())
                })
            }
            #[cfg(not(feature = "playback"))]
            {
                Err(playback_disabled())
            }
        }

        #[scarf(export)]
        pub fn open_device(name: &str) -> Result<Self, RodioError> {
            #[cfg(feature = "playback")]
            {
                let target = name.to_string();
                Self::spawn_with(move || {
                    let host = cpal::default_host();
                    let devices = host.output_devices().map_err(|err| err.to_string())?;
                    let device = devices
                        .into_iter()
                        .find(|dev| device_name(dev).as_deref() == Some(target.as_str()))
                        .ok_or_else(|| format!("output device not found: {target}"))?;
                    DeviceSinkBuilder::from_device(device)
                        .and_then(|builder| builder.open_sink_or_fallback())
                        .map_err(|err| err.to_string())
                })
            }
            #[cfg(not(feature = "playback"))]
            {
                let _ = name;
                Err(playback_disabled())
            }
        }

        #[scarf(export)]
        pub fn new_player(&self) -> Result<Player, RodioError> {
            #[cfg(feature = "playback")]
            {
                let guard = self.tx.lock().unwrap_or_else(|e| e.into_inner());
                let Some(tx) = guard.as_ref() else {
                    return Err(RodioError::Closed);
                };
                let (reply_tx, reply_rx) = mpsc::channel();
                tx.send(OutputCmd::NewPlayer(reply_tx))
                    .map_err(|_| RodioError::Closed)?;
                let inner = reply_rx.recv().map_err(|_| RodioError::Closed)?;
                Ok(Player {
                    inner: Arc::new(inner),
                })
            }
            #[cfg(not(feature = "playback"))]
            {
                Err(playback_disabled())
            }
        }
    }

    impl Player {
        #[scarf(export)]
        pub fn append_bytes(&self, data: &[u8]) -> Result<(), RodioError> {
            #[cfg(feature = "playback")]
            {
                let decoder = open_decoder(data)?;
                self.inner.append(decoder);
                Ok(())
            }
            #[cfg(not(feature = "playback"))]
            {
                let _ = data;
                Err(playback_disabled())
            }
        }

        #[scarf(export)]
        pub fn append_bytes_looped(&self, data: &[u8]) -> Result<(), RodioError> {
            #[cfg(feature = "playback")]
            {
                let decoder = open_decoder(data)?;
                self.inner.append(decoder.repeat_infinite());
                Ok(())
            }
            #[cfg(not(feature = "playback"))]
            {
                let _ = data;
                Err(playback_disabled())
            }
        }

        #[scarf(export)]
        pub fn append_bytes_fade_in(&self, data: &[u8], fade_in_ms: u64) -> Result<(), RodioError> {
            #[cfg(feature = "playback")]
            {
                let decoder = open_decoder(data)?;
                self.inner
                    .append(decoder.fade_in(Duration::from_millis(fade_in_ms)));
                Ok(())
            }
            #[cfg(not(feature = "playback"))]
            {
                let _ = (data, fade_in_ms);
                Err(playback_disabled())
            }
        }

        #[scarf(export)]
        pub fn append_file(&self, path: &str) -> Result<(), RodioError> {
            #[cfg(feature = "playback")]
            {
                let file = File::open(path).map_err(|err| RodioError::Io(err.to_string()))?;
                let decoder =
                    Decoder::try_from(file).map_err(|err| RodioError::Decode(err.to_string()))?;
                self.inner.append(decoder);
                Ok(())
            }
            #[cfg(not(feature = "playback"))]
            {
                let _ = path;
                Err(playback_disabled())
            }
        }

        #[scarf(export)]
        pub fn append_pcm_f32(
            &self,
            channels: u16,
            sample_rate: u32,
            samples: &[Sample],
        ) -> Result<(), RodioError> {
            #[cfg(feature = "playback")]
            {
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
            #[cfg(not(feature = "playback"))]
            {
                let _ = (channels, sample_rate, samples);
                Err(playback_disabled())
            }
        }

        #[scarf(export)]
        pub fn play(&self) {
            #[cfg(feature = "playback")]
            self.inner.play();
        }

        #[scarf(export)]
        pub fn pause(&self) {
            #[cfg(feature = "playback")]
            self.inner.pause();
        }

        #[scarf(export)]
        pub fn stop(&self) {
            #[cfg(feature = "playback")]
            self.inner.stop();
        }

        #[scarf(export)]
        pub fn clear(&self) {
            #[cfg(feature = "playback")]
            self.inner.clear();
        }

        #[scarf(export)]
        pub fn set_volume(&self, volume: f32) {
            #[cfg(feature = "playback")]
            self.inner.set_volume(volume);
            #[cfg(not(feature = "playback"))]
            let _ = volume;
        }

        #[scarf(export)]
        pub fn volume(&self) -> f32 {
            #[cfg(feature = "playback")]
            {
                self.inner.volume()
            }
            #[cfg(not(feature = "playback"))]
            {
                0.0
            }
        }

        #[scarf(export)]
        pub fn set_speed(&self, speed: f32) {
            #[cfg(feature = "playback")]
            self.inner.set_speed(speed);
            #[cfg(not(feature = "playback"))]
            let _ = speed;
        }

        #[scarf(export)]
        pub fn speed(&self) -> f32 {
            #[cfg(feature = "playback")]
            {
                self.inner.speed()
            }
            #[cfg(not(feature = "playback"))]
            {
                0.0
            }
        }

        #[scarf(export)]
        pub fn position_ms(&self) -> u64 {
            #[cfg(feature = "playback")]
            {
                u64::try_from(self.inner.get_pos().as_millis()).unwrap_or(u64::MAX)
            }
            #[cfg(not(feature = "playback"))]
            {
                0
            }
        }

        #[scarf(export)]
        pub fn try_seek_ms(&self, ms: u64) -> Result<(), RodioError> {
            #[cfg(feature = "playback")]
            {
                self.inner
                    .try_seek(Duration::from_millis(ms))
                    .map_err(|err| RodioError::Seek(err.to_string()))
            }
            #[cfg(not(feature = "playback"))]
            {
                let _ = ms;
                Err(playback_disabled())
            }
        }

        #[scarf(export)]
        pub fn is_paused(&self) -> bool {
            #[cfg(feature = "playback")]
            {
                self.inner.is_paused()
            }
            #[cfg(not(feature = "playback"))]
            {
                true
            }
        }

        #[scarf(export)]
        pub fn is_empty(&self) -> bool {
            #[cfg(feature = "playback")]
            {
                self.inner.empty()
            }
            #[cfg(not(feature = "playback"))]
            {
                true
            }
        }

        #[scarf(export)]
        pub fn len(&self) -> usize {
            #[cfg(feature = "playback")]
            {
                self.inner.len()
            }
            #[cfg(not(feature = "playback"))]
            {
                0
            }
        }

        #[scarf(export)]
        pub async fn wait_until_end_async(&self) -> Result<(), RodioError> {
            #[cfg(feature = "playback")]
            {
                if self.inner.empty() {
                    return Ok(());
                }
                WaitUntilEndFuture::new(Arc::downgrade(&self.inner)).await
            }
            #[cfg(not(feature = "playback"))]
            {
                Err(playback_disabled())
            }
        }
    }

    #[scarf(export)]
    pub fn list_output_devices() -> Result<Vec<String>, RodioError> {
        #[cfg(feature = "playback")]
        {
            let host = cpal::default_host();
            let devices = host
                .output_devices()
                .map_err(|err| RodioError::Device(err.to_string()))?;
            let mut names = Vec::new();
            for device in devices {
                if let Some(name) = device_name(&device) {
                    names.push(name);
                }
            }
            Ok(names)
        }
        #[cfg(not(feature = "playback"))]
        {
            Err(playback_disabled())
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
    use super::rodio::{
        RodioError, Sample, decode_f32_into, decode_f32_pcm, list_output_devices, probe,
    };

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

    fn test_pcm8_wav(sample_rate: u32, samples: &[u8]) -> Vec<u8> {
        let data_len = samples.len() as u32;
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
        out.extend_from_slice(&sample_rate.to_le_bytes()); // byte rate
        out.extend_from_slice(&1u16.to_le_bytes()); // block align
        out.extend_from_slice(&8u16.to_le_bytes()); // bits per sample
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(samples);
        out
    }

    #[test]
    fn probes_and_decodes_wav() {
        let wav = test_wav(44_100, &[0, 16_384, -16_384, 32_767]);
        let info = probe(&wav).unwrap();
        assert_eq!(info.channels, 1);
        assert_eq!(info.sample_rate, 44_100);
        assert_eq!(info.total_samples, 4);

        let mut dst = vec![Sample { value: 0.0 }; 4];
        let decoded = decode_f32_into(&wav, &mut dst).unwrap();
        assert_eq!(decoded.total_samples, 4);
        assert!(dst[0].value.abs() < 1e-4);
        assert!((dst[1].value - 0.5).abs() < 1e-3);
        assert!((dst[2].value + 0.5).abs() < 1e-3);
        assert!(dst[3].value > 0.99);

        let pcm = decode_f32_pcm(&wav).unwrap();
        assert_eq!(pcm.as_slice().len(), 16);
    }

    #[test]
    fn decoder_fallback_streams_non_pcm16_wav() {
        let wav = test_pcm8_wav(22_050, &[128, 192, 64, 255]);
        let info = probe(&wav).unwrap();
        assert_eq!(info.channels, 1);
        assert_eq!(info.sample_rate, 22_050);

        let err = decode_f32_into(&wav, &mut [Sample { value: 0.0 }; 2]).unwrap_err();
        assert_eq!(err, RodioError::BufferTooSmall { need: 4, got: 2 });

        let mut dst = vec![Sample { value: 0.0 }; 4];
        let decoded = decode_f32_into(&wav, &mut dst).unwrap();
        assert_eq!(decoded.total_samples, 4);
        assert!(dst[0].value.abs() < 1e-2);
        assert!(dst[1].value > 0.4);
        assert!(dst[2].value < -0.4);
    }

    #[test]
    fn list_output_devices_returns_ok_or_device_error() {
        match list_output_devices() {
            Ok(_devices) => {}
            Err(RodioError::Device(_)) => {}
            Err(other) => panic!("unexpected error: {other:?}"),
        }
    }
}
