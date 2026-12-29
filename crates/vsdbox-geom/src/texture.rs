//! Pure-Rust PNG texture & 2D sprite asset loader/sampler.
//! Decodes RGB, RGBA, Grayscale, Grayscale+Alpha, and Indexed PNGs into compact RGBA8
//! buffers embedded directly in `CompiledGame` / `.vsdpkg` for both CPU rendering and Bevy GPU textures.

use serde::{Deserialize, Serialize};
use std::io::Cursor;
use std::path::Path;

/// Embedded RGBA8 image asset used by `mat(..., texture="...")` and `sprite("...", w, h)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureAsset {
    pub width: u32,
    pub height: u32,
    /// Row-major RGBA8 pixels (`width * height * 4` bytes, top-to-bottom).
    pub rgba: Vec<u8>,
}

impl TextureAsset {
    /// Decode a PNG image from raw bytes into an RGBA8 `TextureAsset`.
    pub fn from_png_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder
            .read_info()
            .map_err(|e| format!("failed to parse PNG header: {}", e))?;

        let buf_len = reader
            .output_buffer_size()
            .ok_or_else(|| "PNG image dimensions overflow buffer size".to_string())?;
        if buf_len > 64 * 1024 * 1024 {
            return Err("PNG image exceeds 64 MB decoded size limit".to_string());
        }
        let mut buf = vec![0u8; buf_len];
        let info = reader
            .next_frame(&mut buf)
            .map_err(|e| format!("failed to decode PNG frame: {}", e))?;
        let raw = &buf[..info.buffer_size()];

        let w = info.width;
        let h = info.height;
        if w == 0 || h == 0 {
            return Err("PNG image has zero width or height".to_string());
        }
        let px_count = (w as usize) * (h as usize);
        let mut rgba = Vec::with_capacity(px_count * 4);

        match info.color_type {
            png::ColorType::Rgba => {
                rgba.extend_from_slice(raw);
            }
            png::ColorType::Rgb => {
                for chunk in raw.chunks_exact(3) {
                    rgba.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
                }
            }
            png::ColorType::GrayscaleAlpha => {
                for chunk in raw.chunks_exact(2) {
                    rgba.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
                }
            }
            png::ColorType::Grayscale => {
                for &g in raw {
                    rgba.extend_from_slice(&[g, g, g, 255]);
                }
            }
            other => {
                return Err(format!("unsupported PNG color type {:?}", other));
            }
        }

        if rgba.len() != px_count * 4 {
            return Err(format!(
                "decoded PNG buffer size mismatch: got {}, expected {}",
                rgba.len(),
                px_count * 4
            ));
        }

        Ok(Self {
            width: w,
            height: h,
            rgba,
        })
    }

    /// Load and decode a PNG file from disk.
    pub fn from_png_file(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path)
            .map_err(|e| format!("cannot read texture '{}': {}", path.display(), e))?;
        Self::from_png_bytes(&bytes)
    }

    /// Bilinear sample at wrapped UV coordinates `u, v in [0, 1]`, returning `[r, g, b, a]` in `0..=1`.
    #[inline]
    pub fn sample_uv(&self, u: f32, v: f32) -> [f32; 4] {
        let w = self.width as usize;
        let h = self.height as usize;
        if w == 0 || h == 0 || self.rgba.len() < w * h * 4 {
            return [1.0, 1.0, 1.0, 1.0];
        }
        let uf = u.rem_euclid(1.0) * (w as f32 - 1.0).max(0.0);
        let vf = v.rem_euclid(1.0) * (h as f32 - 1.0).max(0.0);
        let x0 = (uf.floor() as usize).min(w - 1);
        let y0 = (vf.floor() as usize).min(h - 1);
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let fx = uf - uf.floor();
        let fy = vf - vf.floor();

        let px = |x: usize, y: usize| -> [f32; 4] {
            let idx = (y * w + x) * 4;
            [
                self.rgba[idx] as f32 / 255.0,
                self.rgba[idx + 1] as f32 / 255.0,
                self.rgba[idx + 2] as f32 / 255.0,
                self.rgba[idx + 3] as f32 / 255.0,
            ]
        };

        let c00 = px(x0, y0);
        let c10 = px(x1, y0);
        let c01 = px(x0, y1);
        let c11 = px(x1, y1);
        let mut out = [0.0f32; 4];
        for i in 0..4 {
            let top = c00[i] + (c10[i] - c00[i]) * fx;
            let bot = c01[i] + (c11[i] - c01[i]) * fx;
            out[i] = top + (bot - top) * fy;
        }
        out
    }

    /// Encode this RGBA8 texture back to PNG bytes (useful for tests and export).
    pub fn to_png_bytes(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, self.width, self.height);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc
                .write_header()
                .map_err(|e| format!("failed to write PNG header: {}", e))?;
            writer
                .write_image_data(&self.rgba)
                .map_err(|e| format!("failed to write PNG pixels: {}", e))?;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_texture_roundtrip_and_sampling() {
        let tex = TextureAsset {
            width: 2,
            height: 2,
            rgba: vec![
                255, 0, 0, 255, 0, 255, 0, 255, // top row: red, green
                0, 0, 255, 128, 255, 255, 255, 0, // bottom row: semi-blue, transparent
            ],
        };
        let bytes = tex.to_png_bytes().expect("encode png");
        let decoded = TextureAsset::from_png_bytes(&bytes).expect("decode png");
        assert_eq!(decoded, tex);

        let tl = decoded.sample_uv(0.0, 0.0);
        assert!((tl[0] - 1.0).abs() < 0.01 && (tl[3] - 1.0).abs() < 0.01);
        let br = decoded.sample_uv(0.999, 0.999);
        assert!(br[3] < 0.05);
    }
}
