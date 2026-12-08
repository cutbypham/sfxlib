use std::fs::File;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use realfft::{RealFftPlanner, RealToComplex};

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

/// Number of peak buckets generated for the waveform preview.
pub const WAVEFORM_BUCKETS: usize = 2400;
/// Number of precomputed bars for table-row mini-waveforms.
pub const MINI_WAVEFORM_BARS: usize = 60;

#[derive(Clone, Debug, Default)]
pub struct AudioAnalysis {
    pub duration: Duration,
    pub bpm: Option<f32>,
    pub note: Option<DetectedNote>,
    /// Quantized `(min, max)` pairs in `[-127, 127]` for compact waveform rendering.
    pub waveform: Vec<(i8, i8)>,
    /// Pre-decimated `0..=127` peak amplitudes for fast mini-waveform rendering.
    pub mini_waveform: Vec<u8>,
    pub has_vocal: Option<bool>,
}

pub fn compute_mini_waveform(peaks: &[(i8, i8)], bars: usize) -> Vec<u8> {
    if peaks.is_empty() || bars == 0 {
        return Vec::new();
    }
    let bucket_step = peaks.len() as f32 / bars as f32;
    let mut out = Vec::with_capacity(bars);
    for i in 0..bars {
        let start = ((i as f32) * bucket_step) as usize;
        let end = (((i + 1) as f32) * bucket_step).ceil() as usize;
        let end = end.min(peaks.len()).max(start + 1);
        let mut amp_q = 0_u8;
        for &(mn, mx) in &peaks[start..end] {
            amp_q = amp_q.max(mn.unsigned_abs()).max(mx.unsigned_abs());
        }
        out.push(amp_q);
    }
    out
}

#[derive(Clone, Debug)]
pub struct DetectedNote {
    pub name: String,
    pub cents: i32,
}

impl DetectedNote {
    pub fn format_display(&self) -> String {
        if self.name.contains(' ') {
            return self.name.clone();
        }
        if self.cents >= 0 {
            format!("{} +{}", self.name, self.cents)
        } else {
            format!("{} {}", self.name, self.cents)
        }
    }
}

/// Format a `Duration` as `MM:SS.mmm` (e.g., `03:38.082`).
pub fn format_duration(duration: Duration) -> String {
    let total_millis = duration.as_millis();
    let minutes = total_millis / 60_000;
    let seconds = (total_millis % 60_000) / 1_000;
    let millis = total_millis % 1_000;
    format!("{:02}:{:02}.{:03}", minutes, seconds, millis)
}

/// Fast pass: decode audio and compute waveform, duration, BPM, and note (~15 ms).
pub fn analyze_fast(path: &Path) -> Result<AudioAnalysis, String> {
    let (mono, sample_rate, duration) = decode_mono(path)?;
    if mono.is_empty() || sample_rate == 0 {
        return Ok(AudioAnalysis {
            duration,
            bpm: None,
            note: None,
            waveform: Vec::new(),
            mini_waveform: Vec::new(),
            has_vocal: Some(false),
        });
    }

    let waveform = compute_waveform(&mono, WAVEFORM_BUCKETS);
    let mini_waveform = compute_mini_waveform(&waveform, MINI_WAVEFORM_BARS);

    // Use up to 30s from the middle of longer tracks to skip quiet intros.
    let max_analysis_samples = (sample_rate as usize).saturating_mul(30);
    let analysis_slice = if mono.len() > max_analysis_samples {
        let start = (mono.len() - max_analysis_samples) / 2;
        &mono[start..start + max_analysis_samples]
    } else {
        &mono[..]
    };

    let bpm = analyze_tempo(analysis_slice, sample_rate);
    let chroma_key = estimate_key_from_samples(analysis_slice, sample_rate);
    let note = chroma_key.or_else(|| estimate_note(analysis_slice, sample_rate));

    Ok(AudioAnalysis {
        duration,
        bpm,
        note,
        waveform,
        mini_waveform,
        has_vocal: None,
    })
}

/// Decode up to 3 ~6.5s mono slices (at ~22%, 48%, 72%) on demand for ONNX vocal detection,
/// avoiding full-file decodes while catching vocals even when a track has instrumental breaks.
pub fn decode_vocal_slices(path: &Path) -> Result<(Vec<Vec<f32>>, u32), String> {
    let file = File::open(path).map_err(|e| format!("Failed to open file: {e}"))?;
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
    let vocal_len = (sample_rate as usize).saturating_mul(65) / 10;

    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Failed to create decoder: {e}"))?;

    let total_secs = codec_params
        .n_frames
        .filter(|_| sample_rate > 0)
        .map(|n| n as f64 / sample_rate as f64)
        .unwrap_or(0.0);

    let mut slices = Vec::new();
    if total_secs >= 20.0 {
        for frac in [0.22_f64, 0.48, 0.72] {
            let target = (total_secs * frac).min((total_secs - 7.0).max(0.0));
            let time = Time::new(target.trunc() as u64, target.fract());
            if format
                .seek(
                    SeekMode::Coarse,
                    SeekTo::Time {
                        time,
                        track_id: Some(track_id),
                    },
                )
                .is_ok()
            {
                decoder.reset();
                let window = decode_window(&mut *format, &mut *decoder, track_id, vocal_len);
                if !window.is_empty() {
                    slices.push(window);
                }
            } else {
                break;
            }
        }
    }

    if slices.is_empty() {
        let max_decode = (sample_rate as usize).saturating_mul(14);
        let mono = decode_window(&mut *format, &mut *decoder, track_id, max_decode);
        if !mono.is_empty() {
            slices.push(mono);
        }
    }

    Ok((slices, sample_rate))
}

fn decode_window(
    format: &mut dyn symphonia::core::formats::FormatReader,
    decoder: &mut dyn symphonia::core::codecs::Decoder,
    track_id: u32,
    max_frames: usize,
) -> Vec<f32> {
    let mut mono = Vec::with_capacity(max_frames.min(48_000 * 14));
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    while mono.len() < max_frames {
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
        let channels = spec.channels.count().max(1);

        let buf = sample_buf.get_or_insert_with(|| {
            SampleBuffer::<f32>::new(decoded.capacity() as u64, spec)
        });
        if buf.capacity() < decoded.frames() * channels {
            *buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        }

        buf.copy_interleaved_ref(decoded);
        let interleaved = buf.samples();

        let needed = max_frames - mono.len();
        let frames = (interleaved.len() / channels).min(needed);
        mono.reserve(frames);
        for frame in interleaved.chunks_exact(channels).take(frames) {
            let sum: f32 = frame.iter().copied().sum();
            mono.push(sum / channels as f32);
        }
    }

    mono
}

/// Decode an audio file and compute its duration, waveform peaks, BPM, note, and vocal tag.
#[allow(dead_code)]
pub fn analyze_file(path: &Path) -> Result<AudioAnalysis, String> {
    let mut analysis = analyze_fast(path)?;
    if analysis.has_vocal.is_none() {
        if let Ok((slices, sample_rate)) = decode_vocal_slices(path) {
            analysis.has_vocal = Some(crate::audio::vocal::detect_vocal_slices(
                path,
                &slices,
                sample_rate,
            ));
        } else {
            analysis.has_vocal = Some(false);
        }
    }
    Ok(analysis)
}

fn decode_mono(path: &Path) -> Result<(Vec<f32>, u32, Duration), String> {
    let file = File::open(path).map_err(|e| format!("Failed to open file: {e}"))?;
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

    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Failed to create decoder: {e}"))?;

    let mut mono = if let Some(n_frames) = codec_params.n_frames {
        Vec::with_capacity((n_frames as usize).min(48_000 * 600))
    } else {
        Vec::new()
    };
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
        let channels = spec.channels.count().max(1);

        let buf = sample_buf.get_or_insert_with(|| {
            SampleBuffer::<f32>::new(decoded.capacity() as u64, spec)
        });
        if buf.capacity() < decoded.frames() * channels {
            *buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        }

        buf.copy_interleaved_ref(decoded);
        let interleaved = buf.samples();

        mono.reserve(interleaved.len() / channels);
        for frame in interleaved.chunks_exact(channels) {
            let sum: f32 = frame.iter().copied().sum();
            mono.push(sum / channels as f32);
        }
    }

    let duration = if sample_rate > 0 {
        Duration::from_secs_f64(mono.len() as f64 / sample_rate as f64)
    } else {
        Duration::ZERO
    };

    Ok((mono, sample_rate, duration))
}

pub fn quantize_peak(v: f32) -> i8 {
    (v.clamp(-1.0, 1.0) * 127.0).round() as i8
}

pub fn dequantize_peak(v: i8) -> f32 {
    (v as f32) / 127.0
}

fn compute_waveform(samples: &[f32], buckets: usize) -> Vec<(i8, i8)> {
    if samples.is_empty() || buckets == 0 {
        return Vec::new();
    }

    let step = (samples.len() as f32 / buckets as f32).max(1.0);
    let mut peaks = Vec::with_capacity(buckets);

    for i in 0..buckets {
        let start = ((i as f32) * step) as usize;
        let end = (((i + 1) as f32) * step).ceil() as usize;
        let end = end.min(samples.len()).max(start + 1);
        if start >= samples.len() {
            break;
        }

        let mut min_val = 0.0_f32;
        let mut max_val = 0.0_f32;
        for &s in &samples[start..end] {
            if s < min_val {
                min_val = s;
            }
            if s > max_val {
                max_val = s;
            }
        }
        peaks.push((quantize_peak(min_val), quantize_peak(max_val)));
    }

    peaks
}

const ANALYSIS_FFT_SIZE: usize = 1024;
const KEY_FFT_SIZE: usize = 4096;

fn get_analysis_stft() -> &'static (Arc<dyn RealToComplex<f32>>, Vec<f32>) {
    static STFT: OnceLock<(Arc<dyn RealToComplex<f32>>, Vec<f32>)> = OnceLock::new();
    STFT.get_or_init(|| {
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(ANALYSIS_FFT_SIZE);
        let hann: Vec<f32> = (0..ANALYSIS_FFT_SIZE)
            .map(|i| {
                0.5 * (1.0
                    - (2.0 * std::f32::consts::PI * i as f32 / ANALYSIS_FFT_SIZE as f32).cos())
            })
            .collect();
        (fft, hann)
    })
}

fn get_key_stft() -> &'static (Arc<dyn RealToComplex<f32>>, Vec<f32>) {
    static KEY_STFT: OnceLock<(Arc<dyn RealToComplex<f32>>, Vec<f32>)> = OnceLock::new();
    KEY_STFT.get_or_init(|| {
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(KEY_FFT_SIZE);
        let hann: Vec<f32> = (0..KEY_FFT_SIZE)
            .map(|i| {
                0.5 * (1.0
                    - (2.0 * std::f32::consts::PI * i as f32 / KEY_FFT_SIZE as f32).cos())
            })
            .collect();
        (fft, hann)
    })
}

/// Multi-band log-compressed spectral flux + half/double-time BPM disambiguation.
fn analyze_tempo(samples: &[f32], sample_rate: u32) -> Option<f32> {
    let duration_secs = samples.len() as f32 / sample_rate as f32;
    if duration_secs < 1.5 || samples.len() < ANALYSIS_FFT_SIZE {
        return None;
    }

    let hop = ((sample_rate as f32) * 0.01).round().max(1.0) as usize;
    let num_frames = (samples.len() - ANALYSIS_FFT_SIZE) / hop + 1;
    if num_frames < 40 {
        return None;
    }

    let (fft, hann) = get_analysis_stft();
    let half_bins = ANALYSIS_FFT_SIZE / 2;
    let bin_hz = sample_rate as f32 / ANALYSIS_FFT_SIZE as f32;

    let low_end = ((220.0 / bin_hz).round() as usize).clamp(2, half_bins);
    let mid_end = ((2500.0 / bin_hz).round() as usize).clamp(low_end + 1, half_bins);
    let high_end = ((10000.0 / bin_hz).round() as usize).clamp(mid_end + 1, half_bins);

    let mut prev_mag = vec![0.0_f32; high_end];
    let mut flux_combined = Vec::with_capacity(num_frames);
    let mut flux_low = Vec::with_capacity(num_frames);
    let mut in_buf = fft.make_input_vec();
    let mut out_buf = fft.make_output_vec();
    let mut fft_scratch = fft.make_scratch_vec();

    for f in 0..num_frames {
        let offset = f * hop;
        for i in 0..ANALYSIS_FFT_SIZE {
            in_buf[i] = samples[offset + i] * hann[i];
        }
        let _ = fft.process_with_scratch(&mut in_buf, &mut out_buf, &mut fft_scratch);

        let mut f_low = 0.0_f32;
        let mut f_mid = 0.0_f32;
        let mut f_high = 0.0_f32;

        for b in 1..high_end {
            let mag = out_buf[b].norm();
            let log_mag = (1.0 + 10.0 * mag).ln();
            let diff = (log_mag - prev_mag[b]).max(0.0);
            prev_mag[b] = log_mag;

            if b < low_end {
                f_low += diff;
            } else if b < mid_end {
                f_mid += diff;
            } else {
                f_high += diff;
            }
        }

        flux_low.push(f_low);
        flux_combined.push(0.45 * f_low + 0.35 * f_mid + 0.20 * f_high);
    }

    estimate_bpm_from_flux(&flux_combined, &flux_low, sample_rate as f32 / hop as f32)
}

/// High-resolution chromagram + Krumhansl-Schmuckler key detection for tracks >= 2.0s.
/// Downsamples to ~11-12 kHz and uses a 4096-pt FFT (~2.7-2.9 Hz/bin) so low-frequency
/// bins have sub-semitone resolution and don't alias onto a fixed harmonic grid.
fn estimate_key_from_samples(samples: &[f32], sample_rate: u32) -> Option<DetectedNote> {
    let duration_secs = samples.len() as f32 / sample_rate as f32;
    if duration_secs < 2.0 || sample_rate == 0 {
        return None;
    }

    // Decimate to ~11-12 kHz so a 4096-pt FFT gives ~2.7-2.9 Hz bin resolution.
    let decimate = if sample_rate >= 44_100 {
        4
    } else if sample_rate >= 22_050 {
        2
    } else {
        1
    };

    let decimated: Vec<f32> = if decimate > 1 {
        samples
            .chunks_exact(decimate)
            .map(|c| c.iter().sum::<f32>() / decimate as f32)
            .collect()
    } else {
        samples.to_vec()
    };

    if decimated.len() < KEY_FFT_SIZE {
        return None;
    }

    let eff_sr = sample_rate as f32 / decimate as f32;
    let bin_hz = eff_sr / KEY_FFT_SIZE as f32;
    let half_bins = KEY_FFT_SIZE / 2;
    let key_bin_start = ((65.0 / bin_hz).ceil() as usize).max(1);
    let key_bin_end = ((2000.0 / bin_hz).floor() as usize).min(half_bins);
    if key_bin_start >= key_bin_end {
        return None;
    }

    // Sample up to ~64 evenly-spaced frames across the slice (min hop = KEY_FFT_SIZE / 2).
    let max_offset = decimated.len() - KEY_FFT_SIZE;
    let target_frames = 64usize;
    let hop = (max_offset / target_frames.max(1)).max(KEY_FFT_SIZE / 2);

    let (fft, hann) = get_key_stft();
    let mut in_buf = fft.make_input_vec();
    let mut out_buf = fft.make_output_vec();
    let mut fft_scratch = fft.make_scratch_vec();

    let mut chroma = [0.0_f64; 12];
    let mut offset = 0;
    while offset <= max_offset {
        for i in 0..KEY_FFT_SIZE {
            in_buf[i] = decimated[offset + i] * hann[i];
        }
        let _ = fft.process_with_scratch(&mut in_buf, &mut out_buf, &mut fft_scratch);

        let mut frame_chroma = [0.0_f64; 12];
        for b in key_bin_start..key_bin_end {
            let mag = out_buf[b].norm() as f64;
            if mag <= 1e-4 {
                continue;
            }
            let prev_mag = out_buf[b - 1].norm() as f64;
            let next_mag = out_buf[b + 1].norm() as f64;
            if mag < prev_mag || mag < next_mag {
                continue;
            }

            // Parabolic interpolation for sub-bin frequency accuracy (eliminates leakage).
            let denom = prev_mag - 2.0 * mag + next_mag;
            let delta = if denom.abs() > 1e-9 {
                (0.5 * (prev_mag - next_mag) / denom).clamp(-0.5, 0.5)
            } else {
                0.0
            };

            let freq = (b as f64 + delta) * bin_hz as f64;
            if freq < 60.0 {
                continue;
            }
            let midi = 69.0 + 12.0 * (freq / 440.0).log2();
            let pc = (midi.round() as i32).rem_euclid(12) as usize;
            frame_chroma[pc] += mag;
        }

        let frame_sum: f64 = frame_chroma.iter().sum();
        if frame_sum > 1e-6 {
            for i in 0..12 {
                chroma[i] += frame_chroma[i] / frame_sum;
            }
        }

        offset += hop;
    }

    estimate_key_from_chroma(&chroma)
}

fn normalize_onset_envelope(raw: &[f32]) -> Vec<f32> {
    let n = raw.len();
    let mut out = vec![0.0_f32; n];
    // Subtract local 7-frame moving average to sharpen transient peaks.
    for i in 0..n {
        let start = i.saturating_sub(3);
        let end = (i + 4).min(n);
        let local_mean: f32 = raw[start..end].iter().sum::<f32>() / (end - start) as f32;
        out[i] = (raw[i] - local_mean).max(0.0);
    }
    let mean = out.iter().sum::<f32>() / n.max(1) as f32;
    for v in &mut out {
        *v -= mean;
    }
    out
}

fn autocorr_at_lag(env: &[f32], lag: usize) -> f32 {
    if lag == 0 || lag >= env.len() {
        return 0.0;
    }
    let count = env.len() - lag;
    let mut sum = 0.0_f32;
    for i in 0..count {
        sum += env[i] * env[i + lag];
    }
    sum / count as f32
}

fn estimate_bpm_from_flux(flux_all: &[f32], flux_low: &[f32], env_rate: f32) -> Option<f32> {
    let onsets = normalize_onset_envelope(flux_all);
    let low_onsets = normalize_onset_envelope(flux_low);

    let min_bpm = 60.0_f32;
    let max_bpm = 190.0_f32;
    let min_lag = ((60.0 / max_bpm) * env_rate).floor() as usize;
    let max_lag = ((60.0 / min_bpm) * env_rate).ceil() as usize;

    if max_lag >= onsets.len() || min_lag >= max_lag {
        return None;
    }

    let mut scores = vec![0.0_f32; max_lag + 1];
    let mut best_lag = 0;
    let mut best_score = f32::NEG_INFINITY;

    for lag in min_lag..=max_lag {
        let corr = autocorr_at_lag(&onsets, lag);
        let low_corr = autocorr_at_lag(&low_onsets, lag).max(0.0);
        let bpm = (60.0 * env_rate) / lag as f32;
        let octave_bias = (-((bpm - 122.0) / 52.0).powi(2)).exp();
        let combined = (corr + 0.35 * low_corr) * (0.72 + 0.28 * octave_bias);
        scores[lag] = combined;
        if combined > best_score {
            best_score = combined;
            best_lag = lag;
        }
    }

    if best_lag == 0 || best_score <= 0.0 {
        return None;
    }

    // Half-time / double-time disambiguation: check lag*2 and lag/2.
    let mut chosen_lag = best_lag;
    let best_bpm = (60.0 * env_rate) / best_lag as f32;

    let half_bpm_lag = best_lag * 2;
    if half_bpm_lag <= max_lag && best_bpm > 135.0 {
        let half_low = autocorr_at_lag(&low_onsets, half_bpm_lag);
        let cur_low = autocorr_at_lag(&low_onsets, best_lag);
        if scores[half_bpm_lag] > best_score * 0.82 && half_low > cur_low * 1.15 {
            chosen_lag = half_bpm_lag;
        }
    }

    let double_bpm_lag = best_lag / 2;
    if double_bpm_lag >= min_lag && best_bpm < 82.0 {
        if scores[double_bpm_lag] > best_score * 0.88 {
            chosen_lag = double_bpm_lag;
        }
    }

    let raw_bpm = (60.0 * env_rate) / chosen_lag as f32;
    let rounded = (raw_bpm * 2.0).round() / 2.0;
    Some(rounded)
}

/// Krumhansl-Schmuckler key detection from a 12-bin chromagram.
fn estimate_key_from_chroma(chroma: &[f64; 12]) -> Option<DetectedNote> {
    const NOTE_NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    const MAJOR_PROFILE: [f64; 12] = [
        6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
    ];
    const MINOR_PROFILE: [f64; 12] = [
        6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
    ];

    let total: f64 = chroma.iter().sum();
    if total <= 1e-6 {
        return None;
    }

    let c_mean = total / 12.0;
    let c_var: f64 = chroma.iter().map(|&v| (v - c_mean).powi(2)).sum();
    if c_var <= 1e-9 {
        return None;
    }
    let c_std = c_var.sqrt();

    let correlate = |profile: &[f64; 12], root: usize| -> f64 {
        let p_mean = profile.iter().sum::<f64>() / 12.0;
        let p_std = profile
            .iter()
            .map(|&v| (v - p_mean).powi(2))
            .sum::<f64>()
            .sqrt();
        let mut num = 0.0_f64;
        for i in 0..12 {
            let c_val = chroma[(root + i) % 12] - c_mean;
            let p_val = profile[i] - p_mean;
            num += c_val * p_val;
        }
        num / (c_std * p_std).max(1e-9)
    };

    let mut best_corr = f64::NEG_INFINITY;
    let mut best_name = String::new();

    for root in 0..12 {
        let maj = correlate(&MAJOR_PROFILE, root);
        if maj > best_corr {
            best_corr = maj;
            best_name = format!("{} maj", NOTE_NAMES[root]);
        }
        let min = correlate(&MINOR_PROFILE, root);
        if min > best_corr {
            best_corr = min;
            best_name = format!("{} min", NOTE_NAMES[root]);
        }
    }

    if best_corr > 0.35 {
        Some(DetectedNote {
            name: best_name,
            cents: 0,
        })
    } else {
        None
    }
}

/// Estimate the dominant musical note using a YIN-style difference function
/// on the highest-energy tonal window.
fn estimate_note(samples: &[f32], sample_rate: u32) -> Option<DetectedNote> {
    let win_size = (sample_rate as usize / 22).clamp(1024, 2048);
    if samples.len() < win_size {
        return None;
    }

    // Find the loudest window so we analyze the main body rather than leading silence.
    let step = win_size / 2;
    let mut best_start = 0;
    let mut best_energy = 0.0_f32;
    let mut pos = 0;
    while pos + win_size <= samples.len() {
        let energy: f32 = samples[pos..pos + win_size].iter().map(|&s| s * s).sum();
        if energy > best_energy {
            best_energy = energy;
            best_start = pos;
        }
        pos += step;
    }

    let rms = (best_energy / win_size as f32).sqrt();
    if rms < 0.005 {
        return None;
    }

    let window = &samples[best_start..best_start + win_size];
    let min_freq = 40.0_f32; // ~E1
    let max_freq = 2000.0_f32; // ~B6
    let min_tau = ((sample_rate as f32) / max_freq).floor() as usize;
    let max_tau = ((sample_rate as f32) / min_freq).ceil().min((win_size / 2) as f32) as usize;

    if min_tau >= max_tau {
        return None;
    }

    // YIN difference function + cumulative mean normalized difference (CMND).
    let mut diff = vec![0.0_f32; max_tau + 1];
    for tau in 1..=max_tau {
        let mut sum = 0.0_f32;
        for j in 0..(win_size - max_tau) {
            let d = window[j] - window[j + tau];
            sum += d * d;
        }
        diff[tau] = sum;
    }

    let mut cmnd = vec![1.0_f32; max_tau + 1];
    let mut running_sum = 0.0_f32;
    for tau in 1..=max_tau {
        running_sum += diff[tau];
        if running_sum > 0.0 {
            cmnd[tau] = diff[tau] * (tau as f32) / running_sum;
        }
    }

    let threshold = 0.22_f32;
    let mut tau_est = None;
    for tau in min_tau..max_tau {
        if cmnd[tau] < threshold {
            let mut t = tau;
            while t + 1 <= max_tau && cmnd[t + 1] < cmnd[t] {
                t += 1;
            }
            tau_est = Some(t);
            break;
        }
    }

    // Fallback to global minimum if no dip crossed the threshold.
    let tau = tau_est.or_else(|| {
        (min_tau..=max_tau)
            .min_by(|&a, &b| cmnd[a].total_cmp(&cmnd[b]))
            .filter(|&t| cmnd[t] < 0.45)
    })?;

    // Parabolic interpolation around `tau` for sub-sample accuracy.
    let better_tau = if tau > 1 && tau < max_tau {
        let s0 = cmnd[tau - 1];
        let s1 = cmnd[tau];
        let s2 = cmnd[tau + 1];
        let denom = 2.0 * (2.0 * s1 - s2 - s0);
        if denom.abs() > 1e-6 {
            tau as f32 + (s2 - s0) / denom
        } else {
            tau as f32
        }
    } else {
        tau as f32
    };

    let freq = sample_rate as f32 / better_tau;
    if !(min_freq..=max_freq).contains(&freq) {
        return None;
    }

    Some(freq_to_note(freq))
}

fn freq_to_note(freq: f32) -> DetectedNote {
    const NOTE_NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let midi_float = 69.0 + 12.0 * (freq / 440.0).log2();
    let midi_round = midi_float.round() as i32;
    let cents = ((midi_float - midi_round as f32) * 100.0).round() as i32;

    let note_idx = midi_round.rem_euclid(12) as usize;
    let octave = (midi_round / 12) - 1;

    DetectedNote {
        name: format!("{}{}", NOTE_NAMES[note_idx], octave),
        cents,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_chord(freqs: &[f32], sample_rate: u32, secs: f32) -> Vec<f32> {
        let n = (sample_rate as f32 * secs) as usize;
        (0..n)
            .map(|i| {
                let t = i as f32 / sample_rate as f32;
                let sum: f32 = freqs
                    .iter()
                    .map(|&f| (2.0 * std::f32::consts::PI * f * t).sin())
                    .sum();
                sum / freqs.len().max(1) as f32 * 0.5
            })
            .collect()
    }

    #[test]
    fn detects_various_keys_at_48khz() {
        // C major: C3, E3, G3, C4
        let c_maj = synth_chord(&[130.81, 164.81, 196.00, 261.63], 48_000, 3.0);
        assert_eq!(
            estimate_key_from_samples(&c_maj, 48_000).map(|n| n.name),
            Some("C maj".to_string())
        );

        // A minor: A2, C3, E3, A3
        let a_min = synth_chord(&[110.00, 130.81, 164.81, 220.00], 48_000, 3.0);
        assert_eq!(
            estimate_key_from_samples(&a_min, 48_000).map(|n| n.name),
            Some("A min".to_string())
        );

        // D major: D3, F#3, A3, D4
        let d_maj = synth_chord(&[146.83, 185.00, 220.00, 293.66], 48_000, 3.0);
        assert_eq!(
            estimate_key_from_samples(&d_maj, 48_000).map(|n| n.name),
            Some("D maj".to_string())
        );

        // G minor: G2, A#2, D3, G3
        let g_min = synth_chord(&[98.00, 116.54, 146.83, 196.00], 48_000, 3.0);
        assert_eq!(
            estimate_key_from_samples(&g_min, 48_000).map(|n| n.name),
            Some("G min".to_string())
        );
    }

    #[test]
    fn no_fsharp_bias_on_48khz_pinkish_noise_with_c_bass() {
        // Strong C2 bass (65.41 Hz) + C3 (130.81 Hz) + G3 (196 Hz) + E4 (329.63 Hz)
        let samples = synth_chord(&[65.41, 130.81, 196.00, 329.63], 48_000, 3.0);
        let key = estimate_key_from_samples(&samples, 48_000).map(|n| n.name);
        assert_eq!(key, Some("C maj".to_string()));
    }
}
