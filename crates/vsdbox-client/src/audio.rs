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

/// Synthesize a seamless 4-second looping 16-bit mono PCM WAV background music track in pure Rust.
/// Supported themes: `"sanctuary"`, `"action"`, `"synthwave"`, `"chiptune"`, `"ambient"`.
pub fn synthesize_music_loop_wav(track: &str, volume: f32) -> Vec<u8> {
    let vol = volume.clamp(0.0, 1.0) * 0.55;
    let sr = SAMPLE_RATE as f32;
    let tau = std::f32::consts::TAU;
    let dur_secs = 4.0f32;
    let num_samples = (dur_secs * sr).round() as usize;
    let mut samples = Vec::with_capacity(num_samples);
    let mut rng = NoiseRng(0x5EED_CAFE);
    let mut phase_lead = 0.0f32;
    let mut phase_bass = 0.0f32;
    let mut phase_pad1 = 0.0f32;
    let mut phase_pad2 = 0.0f32;

    // 16 sixteenth-note steps over 4.0s (120 BPM-feel / 4 steps per second)
    let step_dur = dur_secs / 16.0;
    let kind = track.to_ascii_lowercase();

    let melody: [f32; 16] = match kind.as_str() {
        "action" | "combat" | "tactical" => [
            146.83, 0.0, 146.83, 174.61, 146.83, 0.0, 220.00, 196.00,
            146.83, 0.0, 146.83, 174.61, 220.00, 196.00, 174.61, 164.81,
        ],
        "synthwave" | "cyber" | "neon" => [
            220.00, 261.63, 329.63, 440.00, 329.63, 261.63, 392.00, 329.63,
            196.00, 246.94, 293.66, 392.00, 293.66, 246.94, 329.63, 293.66,
        ],
        "chiptune" | "arcade" | "retro" => [
            523.25, 659.25, 783.99, 659.25, 880.00, 783.99, 659.25, 587.33,
            523.25, 587.33, 659.25, 783.99, 1046.50, 783.99, 659.25, 523.25,
        ],
        "ambient" | "space" => [
            220.0, 0.0, 0.0, 0.0, 261.63, 0.0, 0.0, 0.0,
            293.66, 0.0, 0.0, 0.0, 246.94, 0.0, 0.0, 0.0,
        ],
        _ => [
            // "sanctuary" / warm pentatonic harp
            293.66, 329.63, 440.00, 587.33, 440.00, 392.00, 329.63, 293.66,
            261.63, 329.63, 392.00, 523.25, 440.00, 392.00, 329.63, 293.66,
        ],
    };

    let bass_notes: [f32; 4] = match kind.as_str() {
        "action" | "combat" | "tactical" => [73.42, 73.42, 87.31, 65.41],
        "synthwave" | "cyber" | "neon" => [110.0, 87.31, 98.0, 82.41],
        "chiptune" | "arcade" | "retro" => [130.81, 174.61, 196.0, 130.81],
        "ambient" | "space" => [110.0, 110.0, 98.0, 98.0],
        _ => [146.83, 130.81, 110.0, 130.81],
    };

    for i in 0..num_samples {
        let t = i as f32 / sr;
        let step_idx = ((t / step_dur) as usize).min(15);
        let step_t = (t % step_dur) / step_dur;
        let bar_idx = (step_idx / 4).min(3);

        let lead_f = melody[step_idx];
        let bass_f = bass_notes[bar_idx];

        let lead = if lead_f > 1.0 {
            phase_lead += tau * lead_f / sr;
            let env = (step_t * 26.0).min(1.0) * (1.0 - step_t * 0.85).max(0.0);
            match kind.as_str() {
                "chiptune" | "arcade" | "retro" => {
                    let sq = if phase_lead.sin() >= 0.0 { 0.55 } else { -0.55 };
                    sq * env
                }
                "synthwave" | "cyber" | "neon" => {
                    let saw = 1.0 - 2.0 * (phase_lead / tau).fract();
                    (saw * 0.45 + phase_lead.sin() * 0.55) * env
                }
                "action" | "combat" | "tactical" => {
                    let saw = 1.0 - 2.0 * (phase_lead / tau).fract();
                    (saw * 0.6 + phase_lead.sin() * 0.4) * env
                }
                _ => phase_lead.sin() * env * 0.72,
            }
        } else {
            0.0
        };

        phase_bass += tau * bass_f / sr;
        phase_pad1 += tau * (bass_f * 2.0) / sr;
        phase_pad2 += tau * (bass_f * 3.0) / sr;

        let bass_env = if matches!(kind.as_str(), "action" | "combat" | "tactical" | "synthwave" | "cyber" | "neon") {
            0.35 + 0.65 * (1.0 - step_t).powf(1.5)
        } else {
            0.75
        };
        let bass = phase_bass.sin() * 0.42 * bass_env;
        let pad = (phase_pad1.sin() * 0.20 + phase_pad2.sin() * 0.11)
            * (0.65 + 0.35 * (tau * t / dur_secs).sin());

        // Crisp rhythmic pulse for action/synthwave
        let perc = if matches!(kind.as_str(), "action" | "combat" | "tactical" | "synthwave" | "cyber" | "neon")
            && step_t < 0.16
        {
            if step_idx % 4 == 0 {
                let kick_env = (1.0 - step_t / 0.16).powi(2);
                (tau * 58.0 * step_t).sin() * kick_env * 0.48
            } else if step_idx % 4 == 2 {
                let sn_env = (1.0 - step_t / 0.16).powi(2);
                rng.next_f32() * sn_env * 0.24
            } else {
                0.0
            }
        } else {
            0.0
        };

        // Smooth edge fade (15ms) so looping is click-free
        let fade_in = (t / 0.015).min(1.0);
        let fade_out = ((dur_secs - t) / 0.015).min(1.0);
        let loop_env = fade_in.min(fade_out).clamp(0.0, 1.0);

        let mixed = ((lead * 0.55 + bass + pad + perc) * vol * loop_env).tanh();
        let s16 = (mixed.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        samples.push(s16);
    }

    encode_pcm16_wav(&samples, SAMPLE_RATE)
}

/// Non-blocking cross-platform procedural SFX & looping background music engine (`~/.vsdbox/sfx_cache/`).
pub struct ProceduralAudio {
    cache_dir: PathBuf,
    cached: HashMap<String, PathBuf>,
    pub muted: bool,
    active_music_track: Option<String>,
    music_stop_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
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
            active_music_track: None,
            music_stop_flag: None,
            #[cfg(target_os = "linux")]
            linux_player: detect_linux_audio_player(),
        }
    }

    pub fn stop_music(&mut self) {
        if let Some(flag) = self.music_stop_flag.take() {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.active_music_track = None;
    }

    pub fn play_music(&mut self, track: &str, volume: f32) {
        let clean = track.to_ascii_lowercase();
        if clean == "stop" || clean == "none" || clean.is_empty() || self.muted || volume <= 0.01 {
            self.stop_music();
            return;
        }
        if self.active_music_track.as_deref() == Some(clean.as_str()) {
            return;
        }
        self.stop_music();

        let vq = (volume.clamp(0.0, 1.0) * 10.0).round() as i32;
        let clean_key: String = clean
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let key = format!("music_{}_v{}", clean_key, vq);
        let wav_path = if let Some(existing) = self.cached.get(&key) {
            existing.clone()
        } else {
            let p = self.cache_dir.join(format!("{}.wav", key));
            if !p.exists() {
                let wav = synthesize_music_loop_wav(&clean, vq as f32 / 10.0);
                if std::fs::write(&p, wav).is_err() {
                    return;
                }
            }
            self.cached.insert(key, p.clone());
            p
        };

        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_bg = stop.clone();
        self.music_stop_flag = Some(stop);
        self.active_music_track = Some(clean);

        #[cfg(target_os = "linux")]
        let player = self.linux_player;

        std::thread::spawn(move || {
            while !stop_bg.load(std::sync::atomic::Ordering::Relaxed) {
                play_wav_blocking(
                    &wav_path,
                    #[cfg(target_os = "linux")]
                    player,
                    &stop_bg,
                );
                if stop_bg.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
            }
        });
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

impl Drop for ProceduralAudio {
    fn drop(&mut self) {
        self.stop_music();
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

#[cfg(target_os = "windows")]
fn play_wav_blocking(path: &std::path::Path, stop: &std::sync::atomic::AtomicBool) {
    play_wav_nonblocking(path);
    for _ in 0..40 {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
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

#[cfg(target_os = "macos")]
fn play_wav_blocking(path: &std::path::Path, stop: &std::sync::atomic::AtomicBool) {
    if let Ok(mut child) = std::process::Command::new("afplay")
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        loop {
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            match child.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(60)),
            }
        }
    }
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

#[cfg(target_os = "linux")]
fn play_wav_blocking(
    path: &std::path::Path,
    player: Option<&'static str>,
    stop: &std::sync::atomic::AtomicBool,
) {
    let Some(bin) = player else {
        std::thread::sleep(std::time::Duration::from_millis(250));
        return;
    };
    let mut cmd = std::process::Command::new(bin);
    if bin == "aplay" {
        cmd.arg("-q");
    }
    if let Ok(mut child) = cmd
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        loop {
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            match child.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(60)),
            }
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn play_wav_nonblocking(_path: &std::path::Path) {}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn play_wav_blocking(_path: &std::path::Path, _stop: &std::sync::atomic::AtomicBool) {
    std::thread::sleep(std::time::Duration::from_millis(250));
}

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

    #[test]
    fn procedural_music_synthesizer_emits_valid_looping_wavs() {
        for track in ["sanctuary", "action", "synthwave", "chiptune", "ambient"] {
            let wav1 = synthesize_music_loop_wav(track, 0.5);
            let wav2 = synthesize_music_loop_wav(track, 0.5);
            assert_eq!(wav1, wav2, "music '{}' must be deterministic", track);
            assert_eq!(&wav1[0..4], b"RIFF");
            assert_eq!(&wav1[8..12], b"WAVE");
            assert!(wav1.len() > 100_000, "music '{}' should be ~4s loop", track);
            let mut peak = 0i32;
            for chunk in wav1[44..].chunks_exact(2) {
                let s = i16::from_le_bytes([chunk[0], chunk[1]]) as i32;
                peak = peak.max(s.abs());
            }
            assert!(peak > 2000, "music '{}' peak {} too quiet", track, peak);
        }
    }
}
