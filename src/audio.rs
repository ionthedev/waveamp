//! Small audio engine: rodio playback with a handmade 10-band peaking EQ.
//!
//! The original program's sound engine cannot be inspected in the clean room,
//! so the EQ is our own: ten peaking biquads plus a pre-amp, updated live from
//! the sliders through atomics.  Everything else is plain rodio.

use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{self, DecoderOptions, CODEC_TYPE_AAC};
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::{Time, TimeBase};

pub const DEMO: &[u8] = include_bytes!("../assets/demo.flac");
pub const DEMO_LENGTH: f64 = 60.0 / 112.0 * 32.0;

const METER_BANDS: usize = 24;
const METER_WINDOW: u32 = 1024;

pub const BAND_HZ: [f32; 10] = [
    60.0, 170.0, 310.0, 600.0, 1_000.0, 3_000.0, 6_000.0, 12_000.0, 14_000.0, 16_000.0,
];

pub struct EqShared {
    gains: [AtomicU32; 10],
    preamp: AtomicU32,
    enabled: AtomicBool,
    balance: AtomicU32,
    meter: [AtomicU32; METER_BANDS],
}

impl EqShared {
    pub fn new() -> Self {
        Self {
            gains: std::array::from_fn(|_| AtomicU32::new(0.0f32.to_bits())),
            preamp: AtomicU32::new(0.0f32.to_bits()),
            enabled: AtomicBool::new(true),
            balance: AtomicU32::new(0.0f32.to_bits()),
            meter: std::array::from_fn(|_| AtomicU32::new(0)),
        }
    }

    pub fn set_gain(&self, band: usize, db: f32) {
        if let Some(slot) = self.gains.get(band) {
            slot.store(db.clamp(-12.0, 12.0).to_bits(), Ordering::Relaxed);
        }
    }

    pub fn set_preamp(&self, db: f32) {
        self.preamp
            .store(db.clamp(-12.0, 12.0).to_bits(), Ordering::Relaxed);
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
    }

    pub fn set_balance(&self, balance: f32) {
        self.balance
            .store(balance.clamp(-1.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn levels(&self) -> [f32; METER_BANDS] {
        std::array::from_fn(|i| f32::from_bits(self.meter[i].load(Ordering::Relaxed)))
    }

    fn read(&self) -> ([f32; 10], f32, bool, f32) {
        let gains = std::array::from_fn(|i| f32::from_bits(self.gains[i].load(Ordering::Relaxed)));
        (
            gains,
            f32::from_bits(self.preamp.load(Ordering::Relaxed)),
            self.enabled.load(Ordering::Relaxed),
            f32::from_bits(self.balance.load(Ordering::Relaxed)),
        )
    }
}

impl Default for EqShared {
    fn default() -> Self {
        Self::new()
    }
}

pub struct AudioInfo {
    pub duration: f64,
    pub rate: u32,
    pub channels: u16,
}

pub struct AudioEngine {
    sink: Option<Sink>,
    output: Option<(OutputStream, OutputStreamHandle)>,
    volume: f32,
    offset: f64,
}

impl AudioEngine {
    pub fn new() -> Self {
        Self {
            sink: None,
            output: None,
            volume: 0.62,
            offset: 0.0,
        }
    }

    pub fn load(
        &mut self,
        path: &Path,
        position: f64,
        playing: bool,
        eq: Arc<EqShared>,
    ) -> Result<AudioInfo, String> {
        let file = File::open(path).map_err(|err| format!("Could not open file: {err}"))?;
        if path
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|extension| {
                extension.eq_ignore_ascii_case("m4a") || extension.eq_ignore_ascii_case("mp4")
            })
        {
            let decoder =
                Mp4Source::new(file).map_err(|err| format!("Unsupported MP4 audio: {err}"))?;
            self.load_decoded(decoder, position, playing, eq)
        } else {
            self.load_source(BufReader::new(file), position, playing, eq)
        }
    }

    pub fn load_demo(
        &mut self,
        position: f64,
        playing: bool,
        eq: Arc<EqShared>,
    ) -> Result<AudioInfo, String> {
        self.load_source(Cursor::new(DEMO), position, playing, eq)
    }

    pub fn load_online(
        &mut self,
        bytes: Arc<[u8]>,
        position: f64,
        playing: bool,
        eq: Arc<EqShared>,
    ) -> Result<AudioInfo, String> {
        let decoder = Mp4Source::new(Cursor::new(bytes))
            .map_err(|err| format!("Could not decode YouTube Music audio: {err}"))?;
        self.load_decoded(decoder, position, playing, eq)
    }

    fn load_source<R: Read + Seek + Send + Sync + 'static>(
        &mut self,
        reader: R,
        position: f64,
        playing: bool,
        eq: Arc<EqShared>,
    ) -> Result<AudioInfo, String> {
        let decoder = Decoder::new(reader).map_err(|err| format!("Unsupported audio: {err}"))?;
        self.load_decoded(decoder, position, playing, eq)
    }

    fn load_decoded(
        &mut self,
        mut decoder: impl Source<Item = i16> + Send + 'static,
        position: f64,
        playing: bool,
        eq: Arc<EqShared>,
    ) -> Result<AudioInfo, String> {
        let info = AudioInfo {
            duration: decoder
                .total_duration()
                .map_or(0.0, |value| value.as_secs_f64()),
            rate: decoder.sample_rate(),
            channels: decoder.channels(),
        };
        if position > 0.0 && decoder.try_seek(Duration::from_secs_f64(position)).is_err() {
            // Some decoders only stream forward. Advance a fresh decoder by whole frames.
            let frames = (position * f64::from(info.rate)) as usize;
            let samples = frames.saturating_mul(usize::from(info.channels));
            if samples > 0 && decoder.by_ref().nth(samples - 1).is_none() {
                return Err("Could not seek to that point in this track".to_owned());
            }
        }
        if self.output.is_none() {
            self.output = Some(
                OutputStream::try_default()
                    .map_err(|err| format!("Could not open your audio output: {err}"))?,
            );
        }
        let (_, handle) = self
            .output
            .as_ref()
            .ok_or("No audio output device was found")?;
        let sink = Sink::try_new(handle).map_err(|err| format!("Audio device error: {err}"))?;
        sink.pause();
        sink.set_volume(self.volume);
        sink.append(EqSource::new(decoder, eq));

        self.stop();
        self.offset = position;
        self.sink = Some(sink);
        self.set_playing(playing);
        Ok(info)
    }

    pub fn stop(&mut self) {
        if let Some(sink) = self.sink.take() {
            sink.stop();
        }
        self.offset = 0.0;
    }

    pub fn set_playing(&self, playing: bool) {
        if let Some(sink) = &self.sink {
            if playing {
                sink.play();
            } else {
                sink.pause();
            }
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        if let Some(sink) = &self.sink {
            sink.set_volume(self.volume);
        }
    }

    pub fn seek(&mut self, seconds: f64) -> bool {
        let Some(sink) = &self.sink else { return false };
        if sink.empty() || seconds < self.offset {
            return false;
        }
        if sink.try_seek(Duration::from_secs_f64(seconds)).is_ok() {
            self.offset = 0.0;
            return true;
        }
        false
    }

    pub fn position(&self) -> Option<f64> {
        self.sink
            .as_ref()
            .map(|sink| self.offset + sink.get_pos().as_secs_f64())
    }

    pub fn ended(&self) -> bool {
        self.sink.as_ref().is_some_and(Sink::empty)
    }
}

/// Gives MP4 the source length it needs to locate metadata written after the audio.
struct Mp4Source {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn codecs::Decoder>,
    track: u32,
    time_base: TimeBase,
    duration: Option<Duration>,
    samples: Option<SampleBuffer<i16>>,
    cursor: usize,
    rate: u32,
    channels: u16,
}

impl Mp4Source {
    fn new(media: impl MediaSource + 'static) -> Result<Self, DecodeError> {
        let stream = MediaSourceStream::new(Box::new(media), Default::default());
        let mut hint = Hint::new();
        hint.with_extension("m4a");
        let format = symphonia::default::get_probe()
            .format(
                &hint,
                stream,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )?
            .format;
        let track = format
            .tracks()
            .iter()
            .find(|track| track.codec_params.codec == CODEC_TYPE_AAC)
            .ok_or(DecodeError::Unsupported("no AAC audio track"))?;
        let params = &track.codec_params;
        let time_base = params.time_base;
        let frames = params.n_frames;
        let decoder = symphonia::default::get_codecs().make(params, &DecoderOptions::default())?;
        let track = track.id;
        let mut source = Self {
            format,
            decoder,
            track,
            time_base: TimeBase::new(1, 48_000),
            duration: None,
            samples: None,
            cursor: 0,
            rate: 0,
            channels: 0,
        };
        source.refill()?;
        source.time_base = time_base.unwrap_or_else(|| TimeBase::new(1, source.rate));
        source.duration = frames.map(|frames| {
            let time = source.time_base.calc_time(frames);
            Duration::from_secs_f64(time.seconds as f64 + time.frac)
        });
        Ok(source)
    }

    fn refill(&mut self) -> Result<(), DecodeError> {
        loop {
            let packet = self.format.next_packet()?;
            if packet.track_id() != self.track {
                continue;
            }
            let audio = self.decoder.decode(&packet)?;
            if audio.frames() == 0 {
                continue;
            }
            self.rate = audio.spec().rate;
            self.channels = audio.spec().channels.count() as u16;
            let required = audio.capacity() * usize::from(self.channels);
            if self
                .samples
                .as_ref()
                .is_none_or(|buffer| buffer.capacity() < required)
            {
                self.samples = Some(SampleBuffer::new(audio.capacity() as u64, *audio.spec()));
            }
            if let Some(buffer) = &mut self.samples {
                buffer.copy_interleaved_ref(audio);
            }
            self.cursor = 0;
            return Ok(());
        }
    }
}

impl Iterator for Mp4Source {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        if self
            .samples
            .as_ref()
            .is_none_or(|samples| self.cursor >= samples.len())
        {
            self.refill().ok()?;
        }
        let value = *self.samples.as_ref()?.samples().get(self.cursor)?;
        self.cursor += 1;
        Some(value)
    }
}

impl Source for Mp4Source {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        self.duration
    }

    fn try_seek(&mut self, position: Duration) -> Result<(), rodio::source::SeekError> {
        let seek = self
            .format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time: Time::new(
                        position.as_secs(),
                        f64::from(position.subsec_nanos()) / 1_000_000_000.0,
                    ),
                    track_id: Some(self.track),
                },
            )
            .map_err(|err| rodio::source::SeekError::Other(Box::new(err)))?;
        self.decoder.reset();
        self.samples = None;
        self.cursor = 0;
        let gap = self
            .time_base
            .calc_time(seek.required_ts.saturating_sub(seek.actual_ts));
        let frames = ((gap.seconds as f64 + gap.frac) * f64::from(self.rate)).round() as usize;
        let samples = frames.saturating_mul(usize::from(self.channels));
        if samples > 0 {
            let _ = self.nth(samples - 1);
        }
        Ok(())
    }
}

struct Spectrum {
    coefficients: [f32; METER_BANDS],
    previous: [f32; METER_BANDS],
    older: [f32; METER_BANDS],
    count: u32,
}

impl Spectrum {
    fn new(rate: u32) -> Self {
        let frequencies = std::array::from_fn(|band| {
            let frequency = 48.0 * 320.0_f32.powf(band as f32 / (METER_BANDS - 1) as f32);
            if frequency < rate as f32 * 0.48 {
                let hz = frequency.max(rate as f32 / METER_WINDOW as f32);
                2.0 * (std::f32::consts::TAU * hz / rate as f32).cos()
            } else {
                0.0
            }
        });
        Self {
            coefficients: frequencies,
            previous: [0.0; METER_BANDS],
            older: [0.0; METER_BANDS],
            count: 0,
        }
    }

    fn sample(&mut self, sample: f32, shared: &EqShared) {
        for (band, coefficient) in self.coefficients.iter().copied().enumerate() {
            let next = sample + coefficient * self.previous[band] - self.older[band];
            self.older[band] = self.previous[band];
            self.previous[band] = next;
        }
        self.count += 1;
        if self.count != METER_WINDOW {
            return;
        }
        for (band, coefficient) in self.coefficients.iter().copied().enumerate() {
            let a = self.previous[band];
            let b = self.older[band];
            let power = (a * a + b * b - coefficient * a * b).max(0.0);
            let strength = if coefficient == 0.0 {
                0.0
            } else {
                (power.sqrt() * 2.0 / METER_WINDOW as f32 * 11.0)
                    .sqrt()
                    .min(1.0)
            };
            shared.meter[band].store(strength.to_bits(), Ordering::Relaxed);
        }
        self.previous.fill(0.0);
        self.older.fill(0.0);
        self.count = 0;
    }
}

struct EqSource<S> {
    inner: S,
    shared: Arc<EqShared>,
    coeffs: [[f32; 5]; 10],
    states: Vec<[f32; 2]>,
    channels: u16,
    sample_rate: u32,
    balance: f32,
    preamp: f32,
    enabled: bool,
    samples_until_update: u32,
    sample_index: usize,
    spectrum: Spectrum,
    frame_sum: f32,
}

impl<S> EqSource<S>
where
    S: Source<Item = i16>,
{
    fn new(inner: S, shared: Arc<EqShared>) -> Self {
        let channels = inner.channels().max(1) as usize;
        let mut source = Self {
            channels: channels as u16,
            sample_rate: inner.sample_rate(),
            spectrum: Spectrum::new(inner.sample_rate()),
            frame_sum: 0.0,
            inner,
            shared,
            coeffs: [[1.0, 0.0, 0.0, 0.0, 0.0]; 10],
            states: vec![[0.0, 0.0]; channels * 10],
            balance: 0.0,
            preamp: 1.0,
            enabled: true,
            samples_until_update: 0,
            sample_index: 0,
        };
        source.refresh();
        source
    }

    fn refresh(&mut self) {
        let (gains, preamp_db, enabled, balance) = self.shared.read();
        self.enabled = enabled;
        self.balance = balance;
        self.preamp = if enabled {
            10f32.powf(preamp_db / 20.0)
        } else {
            1.0
        };
        let fs = self.sample_rate as f32;
        for (band, gain) in gains.iter().enumerate() {
            let f0 = BAND_HZ[band];
            self.coeffs[band] = if enabled && gain.abs() > 0.01 && f0 < fs * 0.45 {
                peaking(fs, f0, *gain, 1.4)
            } else {
                [1.0, 0.0, 0.0, 0.0, 0.0]
            };
        }
        self.samples_until_update = 512;
    }

    fn filter(&mut self, x: f32, channel: usize) -> f32 {
        let mut y = x;
        for band in 0..10 {
            let c = self.coeffs[band];
            let state = &mut self.states[channel * 10 + band];
            let out = c[0] * y + state[0];
            state[0] = c[1] * y - c[3] * out + state[1];
            state[1] = c[2] * y - c[4] * out;
            y = out;
        }
        y
    }
}

fn peaking(fs: f32, f0: f32, gain_db: f32, q: f32) -> [f32; 5] {
    let a = 10f32.powf(gain_db / 40.0);
    let w0 = 2.0 * std::f32::consts::PI * f0 / fs;
    let cos_w = w0.cos();
    let alpha = w0.sin() / (2.0 * q);
    let a0 = 1.0 + alpha / a;
    let b0 = 1.0 + alpha * a;
    let b1 = -2.0 * cos_w;
    let b2 = 1.0 - alpha * a;
    let a1 = -2.0 * cos_w;
    let a2 = 1.0 - alpha / a;
    [b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0]
}

impl<S> Iterator for EqSource<S>
where
    S: Source<Item = i16>,
{
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let raw = self.inner.next()?;
        if self.samples_until_update == 0 {
            self.refresh();
        }
        self.samples_until_update = self.samples_until_update.saturating_sub(1);

        let channels = self.channels.max(1) as usize;
        let channel = self.sample_index % channels;
        self.sample_index = self.sample_index.wrapping_add(1);

        let mut sample = raw as f32 / 32_768.0;
        if self.enabled {
            sample = self.filter(sample * self.preamp, channel).clamp(-1.0, 1.0);
        }
        if channels == 2 {
            sample *= if channel == 0 {
                1.0 - self.balance.max(0.0)
            } else {
                1.0 + self.balance.min(0.0)
            };
        }
        self.frame_sum += sample;
        if channel + 1 == channels {
            self.spectrum
                .sample(self.frame_sum / channels as f32, &self.shared);
            self.frame_sum = 0.0;
        }
        Some(sample)
    }
}

impl<S> Source for EqSource<S>
where
    S: Source<Item = i16>,
{
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }

    fn channels(&self) -> u16 {
        self.inner.channels()
    }

    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.inner.try_seek(pos)?;
        self.states.fill([0.0, 0.0]);
        self.sample_index = 0;
        self.frame_sum = 0.0;
        self.spectrum = Spectrum::new(self.sample_rate);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;

    #[test]
    fn bundled_demo_decodes_to_audible_samples_and_drives_the_meter() {
        let shared = Arc::new(EqShared::new());
        let decoder = Decoder::new(Cursor::new(DEMO)).expect("the bundled FLAC decodes");
        let duration = decoder.total_duration().expect("the demo has a duration");
        assert!((duration.as_secs_f64() - DEMO_LENGTH).abs() < 0.01);
        let mut source = EqSource::new(decoder, shared.clone());
        let samples: Vec<_> = source.by_ref().take(8192).collect();
        assert_eq!(samples.len(), 8192);
        assert!(samples.iter().any(|sample| sample.abs() > 0.1));
        assert!(shared.levels().iter().any(|&strength| strength > 0.1));
    }

    #[test]
    fn the_eq_changes_gain_and_balance_works_with_the_eq_off() {
        let shared = Arc::new(EqShared::new());
        shared.set_preamp(6.0);
        let pcm = SamplesBuffer::new(2, 44_100, vec![8192_i16; 2048]);
        let mut source = EqSource::new(pcm, shared.clone());
        assert!((source.next().expect("PCM sample") - 0.498816).abs() < 0.001);

        shared.set_enabled(false);
        shared.set_balance(1.0);
        let samples: Vec<_> = source.skip(1023).take(2).collect();
        assert_eq!(samples, [0.0, 0.25]);
    }

    #[test]
    #[ignore = "requires a real or virtual audio output device"]
    fn playback_reaches_the_output_device() {
        let mut engine = AudioEngine::new();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/demo.flac");
        let shared = Arc::new(EqShared::new());
        let info = engine
            .load(&source, 0.0, true, shared.clone())
            .expect("play local FLAC");
        assert!(info.duration > 16.0);
        std::thread::sleep(Duration::from_millis(250));
        assert!(engine.position().is_some_and(|position| position > 0.0));
        engine.set_playing(false);
        let info = engine
            .load_demo(3.0, false, shared)
            .expect("seek and pause on demo");
        assert!(info.duration > 16.0);
        assert!(engine.position().is_some_and(|position| position >= 3.0));
        if let Some(path) = std::env::var_os("WAVEAMP_TEST_ONLINE_AUDIO") {
            let bytes = std::fs::read(path).expect("encoded audio fixture");
            let mut decoder =
                Mp4Source::new(Cursor::new(bytes.clone())).expect("open seekable AAC");
            decoder
                .try_seek(Duration::from_secs(3))
                .expect("seek in buffered AAC");
            assert!(decoder.take(4096).any(|sample| sample.unsigned_abs() > 100));
            let info = engine
                .load_online(bytes.into(), 0.0, true, Arc::new(EqShared::new()))
                .expect("play buffered AAC");
            assert!(info.rate > 0 && info.channels > 0);
            std::thread::sleep(Duration::from_millis(100));
            assert!(engine.position().is_some_and(|position| position > 0.0));
        }
    }
}
