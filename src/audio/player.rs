use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::source::SeekError;
use rodio::{OutputStream, OutputStreamHandle, Sink, Source};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

struct SeekablePcmSource {
    samples: Arc<Vec<f32>>,
    channels: u16,
    sample_rate: u32,
    cursor: usize,
    looping: bool,
    played_frames: Arc<AtomicUsize>,
}

impl Iterator for SeekablePcmSource {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        if self.samples.is_empty() {
            return None;
        }
        if self.cursor >= self.samples.len() {
            if self.looping {
                self.cursor = 0;
                self.played_frames.store(0, Ordering::Relaxed);
            } else {
                return None;
            }
        }
        let sample = self.samples[self.cursor];
        self.cursor += 1;
        let ch = self.channels.max(1) as usize;
        if self.cursor % ch == 0 {
            let frame = self.cursor / ch;
            if frame & 0xFF == 0 || self.cursor >= self.samples.len() {
                self.played_frames.store(frame, Ordering::Relaxed);
            }
        }
        Some(sample)
    }
}

impl Source for SeekablePcmSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        let ch = self.channels.max(1) as u64;
        let sr = self.sample_rate.max(1) as u64;
        Some(Duration::from_secs_f64(
            (self.samples.len() as u64 / ch) as f64 / sr as f64,
        ))
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let ch = self.channels.max(1) as usize;
        let target_frame = (pos.as_secs_f64() * self.sample_rate as f64).round() as usize;
        let max_frame = self.samples.len() / ch;
        let clamped_frame = target_frame.min(max_frame);
        self.cursor = clamped_frame * ch;
        self.played_frames.store(clamped_frame, Ordering::Relaxed);
        Ok(())
    }
}

pub struct AudioPlayer {
    _stream: Option<OutputStream>,
    stream_handle: Option<OutputStreamHandle>,
    sink: Option<Sink>,
    current_path: Option<PathBuf>,
    current_pcm: Option<(Arc<Vec<f32>>, u16, u32)>,
    current_sample_rate: u32,
    played_frames: Arc<AtomicUsize>,
    volume: f32,
    looping: bool,
    init_error: Option<String>,
    current_device_name: Option<String>,
    last_device_check: Instant,
}

fn default_output_device_name() -> Option<String> {
    rodio::cpal::default_host()
        .default_output_device()
        .and_then(|d| d.name().ok())
}

impl AudioPlayer {
    pub fn new() -> Self {
        let device_name = default_output_device_name();
        match OutputStream::try_default() {
            Ok((stream, handle)) => Self {
                _stream: Some(stream),
                stream_handle: Some(handle),
                sink: None,
                current_path: None,
                current_pcm: None,
                current_sample_rate: 44_100,
                played_frames: Arc::new(AtomicUsize::new(0)),
                volume: 0.85,
                looping: false,
                init_error: None,
                current_device_name: device_name,
                last_device_check: Instant::now(),
            },
            Err(e) => Self {
                _stream: None,
                stream_handle: None,
                sink: None,
                current_path: None,
                current_pcm: None,
                current_sample_rate: 44_100,
                played_frames: Arc::new(AtomicUsize::new(0)),
                volume: 0.85,
                looping: false,
                init_error: Some(format!("Audio output unavailable: {e}")),
                current_device_name: device_name,
                last_device_check: Instant::now(),
            },
        }
    }

    /// Check if the system default audio output device changed (throttled to every 500 ms).
    pub fn poll_device_change(&mut self) {
        if self.last_device_check.elapsed() >= Duration::from_millis(500) {
            self.ensure_default_output();
        }
    }

    fn ensure_default_output(&mut self) {
        self.last_device_check = Instant::now();
        let latest_name = default_output_device_name();
        if latest_name == self.current_device_name && self.stream_handle.is_some() {
            return;
        }
        self.current_device_name = latest_name;

        let was_playing = self.is_playing();
        let was_paused = self.is_paused();
        let resume_frames = self.played_frames.load(Ordering::Relaxed);

        if let Some(old) = self.sink.take() {
            old.stop();
        }
        self._stream = None;
        self.stream_handle = None;

        match OutputStream::try_default() {
            Ok((stream, handle)) => {
                self._stream = Some(stream);
                self.stream_handle = Some(handle);
                self.init_error = None;

                if (was_playing || was_paused) && self.current_pcm.is_some() {
                    if let (Some((samples, channels, sample_rate)), Some(h)) =
                        (&self.current_pcm, &self.stream_handle)
                    {
                        let ch = (*channels).max(1) as usize;
                        let max_frames = samples.len() / ch;
                        let clamped_frames = resume_frames.min(max_frames);
                        let played_frames = Arc::new(AtomicUsize::new(clamped_frames));
                        let source = SeekablePcmSource {
                            samples: Arc::clone(samples),
                            channels: *channels,
                            sample_rate: *sample_rate,
                            cursor: clamped_frames * ch,
                            looping: self.looping,
                            played_frames: Arc::clone(&played_frames),
                        };
                        if let Ok(sink) = Sink::try_new(h) {
                            sink.set_volume(self.volume);
                            sink.append(source);
                            if was_paused {
                                sink.pause();
                            }
                            self.sink = Some(sink);
                            self.played_frames = played_frames;
                        }
                    }
                }
            }
            Err(e) => {
                self.init_error = Some(format!("Audio output unavailable: {e}"));
            }
        }
    }

    pub fn init_error(&self) -> Option<&str> {
        self.init_error.as_deref()
    }

    pub fn play_file(&mut self, path: &Path) -> Result<(), String> {
        if self.stream_handle.is_none()
            || self.last_device_check.elapsed() >= Duration::from_millis(500)
        {
            self.ensure_default_output();
        }
        let handle = self
            .stream_handle
            .as_ref()
            .ok_or_else(|| "No audio output device".to_string())?;

        if let Some(old) = self.sink.take() {
            old.stop();
        }

        let (samples, channels, sample_rate) = decode_interleaved(path)?;
        let samples_arc = Arc::new(samples);
        let played_frames = Arc::new(AtomicUsize::new(0));
        let source = SeekablePcmSource {
            samples: Arc::clone(&samples_arc),
            channels,
            sample_rate,
            cursor: 0,
            looping: self.looping,
            played_frames: Arc::clone(&played_frames),
        };

        let sink = Sink::try_new(handle).map_err(|e| format!("Audio sink error: {e}"))?;
        sink.set_volume(self.volume);
        sink.append(source);

        self.sink = Some(sink);
        self.current_path = Some(path.to_path_buf());
        self.current_pcm = Some((samples_arc, channels, sample_rate));
        self.current_sample_rate = sample_rate.max(1);
        self.played_frames = played_frames;
        Ok(())
    }

    pub fn toggle_pause(&mut self) {
        if let Some(sink) = &self.sink {
            if sink.is_paused() {
                sink.play();
            } else {
                sink.pause();
            }
        }
    }

    pub fn stop(&mut self) {
        if let Some(sink) = self.sink.take() {
            sink.stop();
        }
        self.current_path = None;
        self.current_pcm = None;
        self.played_frames.store(0, Ordering::Relaxed);
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        if let Some(sink) = &self.sink {
            sink.set_volume(self.volume);
        }
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    pub fn is_looping(&self) -> bool {
        self.looping
    }

    pub fn is_playing(&self) -> bool {
        self.sink
            .as_ref()
            .is_some_and(|s| !s.empty() && !s.is_paused())
    }

    pub fn is_paused(&self) -> bool {
        self.sink
            .as_ref()
            .is_some_and(|s| !s.empty() && s.is_paused())
    }

    pub fn is_finished(&self) -> bool {
        self.current_path.is_some()
            && self.sink.as_ref().is_some_and(|s| s.empty())
    }

    pub fn position(&self) -> Duration {
        let frames = self.played_frames.load(Ordering::Relaxed);
        Duration::from_secs_f64(frames as f64 / self.current_sample_rate.max(1) as f64)
    }

    pub fn seek(&mut self, pos: Duration) {
        if let Some(sink) = &self.sink {
            let _ = sink.try_seek(pos);
        }
    }

    pub fn current_path(&self) -> Option<&Path> {
        self.current_path.as_deref()
    }
}

fn decode_interleaved(path: &Path) -> Result<(Vec<f32>, u16, u32), String> {
    let file = File::open(path).map_err(|e| format!("Failed to open audio file: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("Unsupported or invalid audio format: {e}"))?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "No default audio track found".to_string())?;

    let track_id = track.id;
    let codec_params = track.codec_params.clone();
    let sample_rate = codec_params.sample_rate.unwrap_or(44_100);
    let mut channels = codec_params.channels.map(|c| c.count() as u16).unwrap_or(2).max(1);

    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Failed to create decoder: {e}"))?;

    let mut interleaved = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        };

        let spec = *decoded.spec();
        channels = spec.channels.count().max(1) as u16;

        let buf = sample_buf.get_or_insert_with(|| {
            SampleBuffer::<f32>::new(decoded.capacity() as u64, spec)
        });
        if buf.capacity() < decoded.frames() * channels as usize {
            *buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        }

        buf.copy_interleaved_ref(decoded);
        interleaved.extend_from_slice(buf.samples());
    }

    Ok((interleaved, channels, sample_rate))
}
