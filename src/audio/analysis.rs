use std::fs::File;
use std::path::Path;
use std::time::Duration;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Number of peak buckets generated for the waveform preview.
pub const WAVEFORM_BUCKETS: usize = 2400;

#[derive(Clone, Debug, Default)]
pub struct AudioAnalysis {
    pub duration: Duration,
    pub bpm: Option<f32>,
    pub note: Option<DetectedNote>,
    /// Normalized `(min, max)` pairs in `[-1.0, 1.0]` for waveform rendering.
    pub waveform: Vec<(f32, f32)>,
    pub has_vocal: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct DetectedNote {
    pub name: String,
    pub cents: i32,
}

impl DetectedNote {
    pub fn format_display(&self) -> String {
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
            has_vocal: Some(false),
        });
    }

    let waveform = compute_waveform(&mono, WAVEFORM_BUCKETS);

    let max_analysis_samples = (sample_rate as usize).saturating_mul(20);
    let analysis_slice = if mono.len() > max_analysis_samples {
        &mono[..max_analysis_samples]
    } else {
        &mono[..]
    };

    let bpm = estimate_bpm(analysis_slice, sample_rate);
    let note = estimate_note(analysis_slice, sample_rate);

    Ok(AudioAnalysis {
        duration,
        bpm,
        note,
        waveform,
        has_vocal: None,
    })
}

/// Decode a ~15s mono slice from the track on demand for ONNX vocal detection,
/// seeking directly to ~1/3 of the track when possible so long files aren't decoded in full.
pub fn decode_vocal_slice(path: &Path) -> Result<(Vec<f32>, u32), String> {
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
    let vocal_len = (sample_rate as usize).saturating_mul(15);

    let mut seeked = false;
    if let Some(n_frames) = codec_params.n_frames {
        if n_frames > vocal_len as u64 {
            let start_frame = (n_frames / 3).min(n_frames.saturating_sub(vocal_len as u64));
            if format
                .seek(
                    SeekMode::Coarse,
                    SeekTo::TimeStamp {
                        ts: start_frame,
                        track_id,
                    },
                )
                .is_ok()
            {
                seeked = true;
            }
        }
    }

    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Failed to create decoder: {e}"))?;

    // If we couldn't seek, cap decoding at ~25s so long files remain bounded.
    let max_decode = if seeked {
        vocal_len
    } else {
        (sample_rate as usize).saturating_mul(25)
    };
    let mut mono = Vec::with_capacity(max_decode.min(44_100 * 25));
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    while mono.len() < max_decode {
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

        let needed = max_decode - mono.len();
        let frames = (interleaved.len() / channels).min(needed);
        mono.reserve(frames);
        for frame in interleaved.chunks_exact(channels).take(frames) {
            let sum: f32 = frame.iter().copied().sum();
            mono.push(sum / channels as f32);
        }
    }

    if !seeked && mono.len() > vocal_len {
        let start = (mono.len() / 3).min(mono.len().saturating_sub(vocal_len));
        let slice = mono[start..(start + vocal_len).min(mono.len())].to_vec();
        return Ok((slice, sample_rate));
    }

    Ok((mono, sample_rate))
}

/// Decode an audio file and compute its duration, waveform peaks, BPM, note, and vocal tag.
#[allow(dead_code)]
pub fn analyze_file(path: &Path) -> Result<AudioAnalysis, String> {
    let mut analysis = analyze_fast(path)?;
    if analysis.has_vocal.is_none() {
        if let Ok((vocal_slice, sample_rate)) = decode_vocal_slice(path) {
            analysis.has_vocal = Some(crate::audio::vocal::detect_vocal(
                path,
                &vocal_slice,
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

fn compute_waveform(samples: &[f32], buckets: usize) -> Vec<(f32, f32)> {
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
        peaks.push((min_val.clamp(-1.0, 1.0), max_val.clamp(-1.0, 1.0)));
    }

    peaks
}

/// Estimate tempo in BPM using onset-energy envelope + autocorrelation.
fn estimate_bpm(samples: &[f32], sample_rate: u32) -> Option<f32> {
    let duration_secs = samples.len() as f32 / sample_rate as f32;
    // Skip very short one-shots where BPM is not meaningful.
    if duration_secs < 1.5 {
        return None;
    }

    // 10 ms hop size for onset energy envelope (~100 Hz envelope rate).
    let hop = ((sample_rate as f32) * 0.01).round() as usize;
    if hop == 0 || samples.len() < hop * 40 {
        return None;
    }

    let env_rate = sample_rate as f32 / hop as f32;
    let mut energies = Vec::with_capacity(samples.len() / hop);
    for chunk in samples.chunks_exact(hop) {
        let rms = (chunk.iter().map(|&s| s * s).sum::<f32>() / chunk.len() as f32).sqrt();
        energies.push(rms);
    }

    // Half-wave rectified first-order difference gives onset strength.
    let mut onsets = Vec::with_capacity(energies.len());
    onsets.push(0.0);
    for i in 1..energies.len() {
        onsets.push((energies[i] - energies[i - 1]).max(0.0));
    }

    // Remove mean to improve autocorrelation contrast.
    let mean = onsets.iter().sum::<f32>() / onsets.len() as f32;
    for v in &mut onsets {
        *v -= mean;
    }

    let min_bpm = 65.0_f32;
    let max_bpm = 185.0_f32;
    let min_lag = ((60.0 / max_bpm) * env_rate).floor() as usize;
    let max_lag = ((60.0 / min_bpm) * env_rate).ceil() as usize;

    if max_lag >= onsets.len() || min_lag >= max_lag {
        return None;
    }

    let mut best_lag = 0;
    let mut best_score = f32::NEG_INFINITY;

    for lag in min_lag..=max_lag {
        let mut corr = 0.0_f32;
        let count = onsets.len() - lag;
        for i in 0..count {
            corr += onsets[i] * onsets[i + lag];
        }
        corr /= count as f32;

        // Gentle perceptual weighting centered around ~120 BPM to reduce octave errors.
        let bpm = (60.0 * env_rate) / lag as f32;
        let octave_bias = (-((bpm - 120.0) / 55.0).powi(2)).exp();
        let weighted = corr * (0.7 + 0.3 * octave_bias);

        if weighted > best_score {
            best_score = weighted;
            best_lag = lag;
        }
    }

    if best_lag == 0 || best_score <= 0.0 {
        return None;
    }

    let raw_bpm = (60.0 * env_rate) / best_lag as f32;
    // Round to nearest 0.5 BPM for clean display.
    let rounded = (raw_bpm * 2.0).round() / 2.0;
    Some(rounded)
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
