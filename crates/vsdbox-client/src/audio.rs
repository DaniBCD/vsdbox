//! Zero-asset procedural PCM WAV synthesizer and cross-platform non-blocking SFX player.
//! Synthesizes sound effects mathematically in pure Rust (zero external audio crates or WAV files).

use std::collections::HashMap;
use std::path::PathBuf;

pub const SAMPLE_RATE: u32 = 22_050;

/// Deterministic xorshift32 noise generator for explosions and impacts.
struct NoiseRng(u32);

impl NoiseRng {
    fn next_f32(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        ((x as f32) / (u32::MAX as f32)) * 2.0 - 1.0
    }
}

/// Synthesize a 16-bit mono PCM WAV buffer in memory for the given SFX preset.
pub fn synthesize_sfx_wav(kind: &str, pitch: f32, volume: f32) -> Vec<u8> {
    let p = pitch.clamp(0.35, 3.0);
    let vol = volume.clamp(0.0, 1.0);
    let sr = SAMPLE_RATE as f32;
    let tau = std::f32::consts::TAU;

    let dur_secs: f32 = match kind {
        "explosion" | "boom" => 0.52,
        "win" | "fanfare" => 0.56,
        "pickup" | "coin" | "relic" => 0.28,
        "laser" | "shoot" | "pew" => 0.16,
        "jump" => 0.16,
        "hit" | "impact" => 0.13,
        _ => 0.07,
    };

    let num_samples = ((dur_secs * sr).round() as usize).max(256);
    let mut samples = Vec::with_capacity(num_samples);
    let mut rng = NoiseRng(0xA511_E9B3);
    let mut lp_state = 0.0f32;
    let mut phase = 0.0f32;
    let mut phase2 = 0.0f32;

    for i in 0..num_samples {
        let t = i as f32 / sr;
        let u = i as f32 / num_samples as f32;

        let raw = match kind {
            "explosion" | "boom" => {
                // Deep low-pass filtered noise roar + dropping sub-bass punch
                let n = rng.next_f32();
                let cutoff = (0.38 * (1.0 - u * 0.82)).clamp(0.03, 0.45);
                lp_state += cutoff * (n - lp_state);
                let sub_freq = (74.0 * p) * (1.0 - 0.68 * u).max(0.28);
                phase += tau * sub_freq / sr;
                let sub = phase.sin() * (1.0 - u).powf(1.4);
                let crack = if t < 0.03 { n * (1.0 - t / 0.03) * 0.65 } else { 0.0 };
                let env = (1.0 - u).powf(1.8) * (t * 140.0).min(1.0);
                (lp_state * 1.45 + sub * 0.85 + crack) * env
            }
            "laser" | "shoot" | "pew" => {
                // Crisp FM saw/sine downward sweep
                let freq = (960.0 * p) * (0.18 + 0.82 * (1.0 - u).powi(2));
                phase += tau * freq / sr;
                let saw = 1.0 - 2.0 * ((phase / tau).fract());
                let body = phase.sin() * 0.65 + saw * 0.35;
                let env = (1.0 - u).powf(1.5) * (t * 220.0).min(1.0);
                body * env
            }
            "jump" => {
                // Bouncy upward sine/triangle chirp
                let freq = (210.0 * p) * (1.0 + 1.65 * u.powf(0.7));
                phase += tau * freq / sr;
                let tri = (2.0 / std::f32::consts::PI) * (phase.sin()).asin();
                let env = (1.0 - u).powf(1.2) * (t * 180.0).min(1.0);
                (phase.sin() * 0.65 + tri * 0.35) * env
            }
            "pickup" | "coin" | "relic" => {
                // Bright 3-note chime arpeggio (C6 -> E6 -> G6)
                let note = if u < 0.30 {
                    1046.5
                } else if u < 0.60 {
                    1318.5
                } else {
                    1568.0
                } * p;
                phase += tau * note / sr;
                phase2 += tau * (note * 2.0) / sr;
                let env = (1.0 - u).powf(1.1) * (t * 240.0).min(1.0);
                (phase.sin() * 0.72 + phase2.sin() * 0.28) * env
            }
            "hit" | "impact" => {
                // Punchy thud + short metallic transient
                let freq = (195.0 * p) * (1.0 - 0.65 * u);
                phase += tau * freq / sr;
                let n = rng.next_f32();
                let snap = if t < 0.025 { n * (1.0 - t / 0.025) * 0.75 } else { 0.0 };
                let env = (1.0 - u).powf(2.0);
                (phase.sin() * 0.85 + snap) * env
            }
            "win" | "fanfare" => {
                // Ascending major triad fanfare (C5 -> E5 -> G5 -> C6)
                let note = if u < 0.22 {
                    523.25
                } else if u < 0.44 {
                    659.25
                } else if u < 0.66 {
                    783.99
                } else {
                    1046.50
                } * p;
                phase += tau * note / sr;
                phase2 += tau * (note * 1.5) / sr;
                let env = (1.0 - u * 0.82).powf(1.1) * (t * 120.0).min(1.0);
                (phase.sin() * 0.68 + phase2.sin() * 0.24) * env
            }
            _ => {
                // Crisp UI click / tick
                let freq = 740.0 * p;
                phase += tau * freq / sr;
                let env = (1.0 - u).powf(2.6);
                phase.sin() * env * 0.7
            }
        };

        // Soft tanh limiter to prevent harsh digital clipping
        let shaped = (raw * vol * 1.25).tanh();
        let s16 = (shaped.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        samples.push(s16);
    }

    encode_pcm16_wav(&samples, SAMPLE_RATE)
}

fn encode_pcm16_wav(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let byte_rate = sample_rate * 2;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Non-blocking cross-platform procedural SFX engine with on-disk WAV cache (`~/.vsdbox/sfx_cache/`).
pub struct ProceduralAudio {
    cache_dir: PathBuf,
    cached: HashMap<String, PathBuf>,
    pub muted: bool,
    #[cfg(target_os = "linux")]
    linux_player: Option<&'static str>,
}

impl ProceduralAudio {
    pub fn new(root_dir: PathBuf) -> Self {
        let cache_dir = root_dir.join("sfx_cache");
        let _ = std::fs::create_dir_all(&cache_dir);
        Self {
            cache_dir,
            cached: HashMap::new(),
            muted: false,
            #[cfg(target_os = "linux")]
            linux_player: detect_linux_audio_player(),
        }
    }

    pub fn play(&mut self, kind: &str, pitch: f32, volume: f32) {
        if self.muted || volume <= 0.01 {
            return;
        }
        let pq = (pitch.clamp(0.35, 3.0) * 10.0).round() as i32;
        let vq = (volume.clamp(0.0, 1.0) * 10.0).round() as i32;
        let clean_kind: String = kind
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let key = format!("{}_p{}_v{}", clean_kind, pq, vq);

        let wav_path = if let Some(existing) = self.cached.get(&key) {
            existing.clone()
        } else {
            let p = self.cache_dir.join(format!("{}.wav", key));
            if !p.exists() {
                let wav = synthesize_sfx_wav(kind, pq as f32 / 10.0, vq as f32 / 10.0);
                if std::fs::write(&p, wav).is_err() {
                    return;
                }
            }
            self.cached.insert(key, p.clone());
            p
        };

        play_wav_nonblocking(
            &wav_path,
            #[cfg(target_os = "linux")]
            self.linux_player,
        );
    }
}

#[cfg(target_os = "linux")]
fn detect_linux_audio_player() -> Option<&'static str> {
    for bin in ["pw-play", "paplay", "aplay"] {
        if std::process::Command::new("which")
            .arg(bin)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            return Some(bin);
        }
    }
    None
}

#[cfg(target_os = "windows")]
#[link(name = "winmm")]
unsafe extern "system" {
    fn PlaySoundW(
        psz_sound: *const u16,
        hmod: *mut core::ffi::c_void,
        fdw_sound: u32,
    ) -> i32;
}

#[cfg(target_os = "windows")]
fn play_wav_nonblocking(path: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt;
    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_FILENAME: u32 = 0x0002_0000;
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is a valid NUL-terminated UTF-16 path string; PlaySoundW copies filename flags safely.
    unsafe {
        PlaySoundW(
            wide.as_ptr(),
            core::ptr::null_mut(),
            SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

#[cfg(target_os = "macos")]
fn play_wav_nonblocking(path: &std::path::Path) {
    let _ = std::process::Command::new("afplay")
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(target_os = "linux")]
fn play_wav_nonblocking(path: &std::path::Path, player: Option<&'static str>) {
    let Some(bin) = player else {
        return;
    };
    let mut cmd = std::process::Command::new(bin);
    if bin == "aplay" {
        cmd.arg("-q");
    }
    let _ = cmd
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn play_wav_nonblocking(_path: &std::path::Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_sfx_synthesizer_emits_valid_non_silent_wavs() {
        for preset in ["explosion", "laser", "jump", "pickup", "hit", "win", "click"] {
            let wav1 = synthesize_sfx_wav(preset, 1.0, 0.85);
            let wav2 = synthesize_sfx_wav(preset, 1.0, 0.85);
            assert_eq!(wav1, wav2, "synth for '{}' must be deterministic", preset);
            assert_eq!(&wav1[0..4], b"RIFF");
            assert_eq!(&wav1[8..12], b"WAVE");
            assert_eq!(&wav1[36..40], b"data");
            assert!(wav1.len() > 1000, "preset '{}' too short", preset);

            // Verify non-silent audio energy
            let mut peak = 0i32;
            for chunk in wav1[44..].chunks_exact(2) {
                let s = i16::from_le_bytes([chunk[0], chunk[1]]) as i32;
                peak = peak.max(s.abs());
            }
            assert!(peak > 4000, "preset '{}' peak {} too quiet", preset, peak);
        }
    }
}
