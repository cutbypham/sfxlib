use std::borrow::Cow;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use ort::session::Session;
use ort::value::TensorRef;
use realfft::{RealFftPlanner, RealToComplex};
use rustfft::num_complex::Complex32;

const N_FFT: usize = 6144;
const HOP: usize = 1024;
const DIM_F: usize = 3072;
const DIM_T: usize = 256;
// 256 frames * 1024 hop = 262,144 samples (~5.94s at 44.1 kHz)
const CHUNK_SAMPLES: usize = DIM_T * HOP;

static MDX_SESSION: Mutex<Option<Session>> = Mutex::new(None);
static MDX_LOAD_FAILED: AtomicBool = AtomicBool::new(false);
static MDX_STFT_CACHE: OnceLock<(Arc<dyn RealToComplex<f32>>, Vec<f32>)> = OnceLock::new();

struct StftScratch {
    padded: Vec<f32>,
    in_buf: Vec<f32>,
    out_buf: Vec<Complex32>,
    fft_scratch: Vec<Complex32>,
    data: Vec<f32>,
}

thread_local! {
    static STFT_SCRATCH: RefCell<Option<StftScratch>> = const { RefCell::new(None) };
}
static STFT_DATA_POOL: Mutex<Vec<Vec<f32>>> = Mutex::new(Vec::new());

struct PooledData(Option<Vec<f32>>);

impl Drop for PooledData {
    fn drop(&mut self) {
        if let Some(buf) = self.0.take() {
            if let Ok(mut pool) = STFT_DATA_POOL.lock() {
                if pool.len() < 2 {
                    pool.push(buf);
                }
            }
        }
    }
}

fn take_data_buf() -> Vec<f32> {
    if let Ok(mut pool) = STFT_DATA_POOL.lock() {
        if let Some(buf) = pool.pop() {
            return buf;
        }
    }
    vec![0.0_f32; 4 * DIM_F * DIM_T]
}

fn create_stft_scratch() -> StftScratch {
    let (fft, _) = get_stft_resources();
    let pad = N_FFT / 2;
    StftScratch {
        padded: vec![0.0_f32; CHUNK_SAMPLES + 2 * pad],
        in_buf: fft.make_input_vec(),
        out_buf: fft.make_output_vec(),
        fft_scratch: fft.make_scratch_vec(),
        data: vec![0.0_f32; 4 * DIM_F * DIM_T],
    }
}

pub fn is_session_loaded() -> bool {
    MDX_SESSION
        .try_lock()
        .is_ok_and(|guard| guard.is_some())
}

pub fn unload_session() {
    if let Ok(mut guard) = MDX_SESSION.lock() {
        *guard = None;
    }
    MDX_LOAD_FAILED.store(false, Ordering::Relaxed);
}

fn get_stft_resources() -> &'static (Arc<dyn RealToComplex<f32>>, Vec<f32>) {
    MDX_STFT_CACHE.get_or_init(|| {
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(N_FFT);
        let hann: Vec<f32> = (0..N_FFT)
            .map(|i| {
                0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / N_FFT as f32).cos())
            })
            .collect();
        (fft, hann)
    })
}

fn find_model_path() -> Option<PathBuf> {
    let candidates = [
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("models").join("UVR_MDXNET_Main.onnx"))),
        Some(PathBuf::from("models").join("UVR_MDXNET_Main.onnx")),
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("models").join("UVR_MDXNET_Main.onnx")),
        Some(PathBuf::from(
            r"C:\Users\master\repos\sfxlib\models\UVR_MDXNET_Main.onnx",
        )),
    ];
    candidates.into_iter().flatten().find(|p| p.exists())
}

fn build_session() -> Option<Session> {
    let model_path = find_model_path()?;
    let env = ort::init().with_name("sound-browser").build().ok()?;
    let threads = std::thread::available_parallelism()
        .map(|n| (n.get() / 3).clamp(1, 3))
        .unwrap_or(2);
    Session::builder(&env)
        .ok()?
        .with_intra_threads(threads)
        .ok()?
        .commit_from_file(&model_path)
        .ok()
}

fn contains_token(haystack: &str, token: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(token) {
        let abs = start + pos;
        let before_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let end = abs + token.len();
        let after_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

pub fn vocal_hint_from_path(path: &Path) -> Option<bool> {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    const VOCAL_HINTS: &[&str] = &[
        "vocal", "vocals", "vox", "acapella", "a capella", "lyric", "lyrics", "chorus",
        "singing", "choir", "voice", "feat", "ft",
    ];
    const INST_HINTS: &[&str] = &[
        "instrumental", "inst", "karaoke", "backing", "bgm", "drum", "drums", "kick", "snare",
        "hat", "hihat", "perc", "bass", "808", "sfx", "foley", "ambient",
    ];
    if INST_HINTS.iter().any(|k| contains_token(&lower, k)) {
        return Some(false);
    }
    if VOCAL_HINTS.iter().any(|k| contains_token(&lower, k)) {
        return Some(true);
    }
    None
}

pub fn detect_vocal_slices(path: &Path, slices: &[Vec<f32>], sample_rate: u32) -> bool {
    if let Some(hint) = vocal_hint_from_path(path) {
        return hint;
    }
    slices
        .iter()
        .any(|slice| detect_vocal_audio(path, slice, sample_rate))
}

fn detect_vocal_audio(_path: &Path, samples: &[f32], sample_rate: u32) -> bool {

    if samples.len() < sample_rate as usize * 2 {
        return false;
    }

    if MDX_LOAD_FAILED.load(Ordering::Relaxed) {
        return false;
    }

    // Resample to 44.1 kHz if needed (MDX-Net is trained at 44.1 kHz).
    let pcm_44k = resample_to_44k(samples, sample_rate);
    if pcm_44k.len() < CHUNK_SAMPLES {
        return false;
    }

    // Take a ~5.94s window from the middle of the provided slice.
    let start = (pcm_44k.len() - CHUNK_SAMPLES) / 2;
    let window = &pcm_44k[start..start + CHUNK_SAMPLES];

    let (input_rms, vocal_band_frac, data_guard) = STFT_SCRATCH.with(|cell| {
        let mut scratch_guard = cell.borrow_mut();
        let scratch = scratch_guard.get_or_insert_with(create_stft_scratch);
        let (input_rms, vocal_band_frac) = build_mdx_stft_input(window, scratch);
        if input_rms < 1e-4 || vocal_band_frac < 0.02 {
            return (input_rms, vocal_band_frac, PooledData(None));
        }
        let next_buf = take_data_buf();
        let filled = std::mem::replace(&mut scratch.data, next_buf);
        (input_rms, vocal_band_frac, PooledData(Some(filled)))
    });
    if input_rms < 1e-4 || vocal_band_frac < 0.02 {
        return false;
    }
    let _ = vocal_band_frac;

    let Some(data_slice) = data_guard.0.as_deref() else {
        return false;
    };
    let Ok(input_tensor) = TensorRef::from_array_view(([1usize, 4, DIM_F, DIM_T], data_slice))
    else {
        return false;
    };

    let Ok(mut session_guard) = MDX_SESSION.lock() else {
        return false;
    };
    if session_guard.is_none() {
        match build_session() {
            Some(s) => *session_guard = Some(s),
            None => {
                MDX_LOAD_FAILED.store(true, Ordering::Relaxed);
                return false;
            }
        }
    }
    let Some(session) = session_guard.as_mut() else {
        return false;
    };

    let Ok(outputs) = session.run(ort::inputs![
        "input" => input_tensor,
    ]) else {
        return false;
    };

    let Ok((_, out_slice)) = outputs["output"].try_extract_tensor::<f32>() else {
        return false;
    };

    // Compare output vocal-band STFT energy against input STFT energy.
    // Channels 0,1 = Left real,imag; 2,3 = Right real,imag.
    let stride = DIM_F * DIM_T;
    if out_slice.len() < 4 * stride {
        return false;
    }

    let mut vocal_energy = 0.0_f64;
    let mut active_frames = 0usize;
    // Focus on 150 Hz - 5000 Hz bins (bins ~21..700 at 44.1 kHz / 6144 FFT)
    let bin_start = 20usize;
    let bin_end = 700usize;

    for t in 0..DIM_T {
        let mut frame_e = 0.0_f64;
        for f in bin_start..bin_end {
            let idx = f * DIM_T + t;
            let lr = out_slice[idx] as f64;
            let li = out_slice[stride + idx] as f64;
            frame_e += lr * lr + li * li;
        }
        vocal_energy += frame_e;
        let frame_rms = (frame_e / (bin_end - bin_start) as f64).sqrt();
        if frame_rms > input_rms as f64 * 0.25 {
            active_frames += 1;
        }
    }

    let vocal_rms = (vocal_energy / (DIM_T * (bin_end - bin_start)) as f64).sqrt() as f32;
    let ratio = vocal_rms / input_rms.max(1e-6);
    let active_frac = active_frames as f32 / DIM_T as f32;

    #[cfg(test)]
    println!(
        "  MDX stats ({:?}): input_rms={:.4} vocal_rms={:.4} ratio={:.3} active_frac={:.3}",
        _path.file_name().unwrap_or_default(),
        input_rms,
        vocal_rms,
        ratio,
        active_frac
    );

    ratio > 0.20 && active_frac > 0.15
}

fn build_mdx_stft_input(samples: &[f32], scratch: &mut StftScratch) -> (f32, f32) {
    let (fft, hann) = get_stft_resources();

    // Zero-pad input by N_FFT/2 on both sides so we get DIM_T centered frames
    let pad = N_FFT / 2;
    let required_padded = samples.len() + 2 * pad;
    if scratch.padded.len() != required_padded {
        scratch.padded.resize(required_padded, 0.0);
    }
    scratch.padded[..pad].fill(0.0);
    scratch.padded[pad..pad + samples.len()].copy_from_slice(samples);
    scratch.padded[pad + samples.len()..].fill(0.0);

    let stride = DIM_F * DIM_T;
    let mut vocal_energy = 0.0_f64;
    let mut total_energy = 0.0_f64;
    let bin_start = 20usize;
    let bin_end = 700usize;

    for t in 0..DIM_T {
        let offset = t * HOP;
        for i in 0..N_FFT {
            let s = scratch.padded.get(offset + i).copied().unwrap_or(0.0);
            scratch.in_buf[i] = s * hann[i];
        }
        let _ = fft.process_with_scratch(
            &mut scratch.in_buf,
            &mut scratch.out_buf,
            &mut scratch.fft_scratch,
        );

        for f in 0..DIM_F {
            let c = scratch.out_buf[f];
            let idx = f * DIM_T + t;
            scratch.data[idx] = c.re;
            scratch.data[stride + idx] = c.im;
            scratch.data[2 * stride + idx] = c.re;
            scratch.data[3 * stride + idx] = c.im;
            let e = (c.re * c.re + c.im * c.im) as f64;
            total_energy += e;
            if (bin_start..bin_end).contains(&f) {
                vocal_energy += e;
            }
        }
    }

    let input_rms = (vocal_energy / (DIM_T * (bin_end - bin_start)) as f64).sqrt() as f32;
    let vocal_band_frac = (vocal_energy / total_energy.max(1e-12)) as f32;
    (input_rms, vocal_band_frac)
}

fn resample_to_44k(samples: &[f32], src_rate: u32) -> Cow<'_, [f32]> {
    if src_rate == 0 || samples.is_empty() {
        return Cow::Borrowed(&[]);
    }
    if src_rate == 44_100 {
        return Cow::Borrowed(samples);
    }
    let ratio = src_rate as f64 / 44_100.0;
    let out_len = ((samples.len() as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let s0 = samples[idx];
        let s1 = samples.get(idx + 1).copied().unwrap_or(s0);
        out.push(s0 + (s1 - s0) * frac);
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_mdx_on_neffex() {
        let vocal_paths = [
            Path::new(r"F:\Sound\YouTube Audio library\Happy\A Year Ago - NEFFEX.wav"),
            Path::new(r"E:\music\Heavenly.mp3"),
            Path::new(r"E:\music\Love Is a Bitch.mp3"),
            Path::new(r"E:\music\Sunsetz.mp3"),
            Path::new(r"E:\music\Jorja Smith - Blue Lights ｜ A COLORS SHOW.mp3"),
            Path::new(r"E:\music\Tate McRae - revolving door ⧸ sports car (VMA Live Studio Version).mp3"),
            Path::new(r"E:\music\What Was I Made For？ [From The Motion Picture ＂Barbie＂].mp3"),
        ];
        for p in vocal_paths {
            if p.exists() {
                let res = crate::audio::analysis::analyze_file(p).unwrap();
                println!("{:?} -> has_vocal={:?}", p.file_name().unwrap(), res.has_vocal);
                assert_eq!(res.has_vocal, Some(true), "expected vocal for {:?}", p);
            }
        }
        let inst_paths = [
            Path::new(r"F:\Sound\YouTube Audio library\Happy\Believe (Instrumental) - NEFFEX.wav"),
            Path::new(r"F:\Sound\YouTube Audio library\Dark\Alias - Anno Domini Beats.wav"),
        ];
        for p in inst_paths {
            if p.exists() {
                let res = crate::audio::analysis::analyze_file(p).unwrap();
                println!("{:?} -> has_vocal={:?}", p.file_name().unwrap(), res.has_vocal);
                assert_eq!(res.has_vocal, Some(false), "expected inst for {:?}", p);
            }
        }
    }
}
