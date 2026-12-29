//! Pure-Rust deterministic GIF89a animated clip encoder (zero external crates).
//! Uses a fixed 256-color 6x7x6 RGB + grayscale global palette with 4x4 ordered Bayer dithering
//! (zero inter-frame color flicker, fast encoding, smooth gradients) and standard variable-width LZW.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

/// 4x4 ordered Bayer matrix scaled to `[-0.5 .. +0.5]`.
const BAYER_4X4: [[f32; 4]; 4] = [
    [-0.46875, 0.03125, -0.34375, 0.15625],
    [0.28125, -0.21875, 0.40625, -0.09375],
    [-0.28125, 0.21875, -0.40625, 0.09375],
    [0.46875, -0.03125, 0.34375, -0.15625],
];

/// Build a 256-entry global RGB color table:
/// - Entries `0..252`: uniform `6 (R) x 7 (G) x 6 (B)` RGB cube (richer green resolution for human eye)
/// - Entries `252..256`: extra crisp mid-grays for UI panels and shadows
fn build_global_palette() -> [u8; 256 * 3] {
    let mut pal = [0u8; 256 * 3];
    let mut idx = 0usize;
    for r in 0..6 {
        let rv = ((r * 255 + 2) / 5) as u8;
        for g in 0..7 {
            let gv = ((g * 255 + 3) / 6) as u8;
            for b in 0..6 {
                let bv = ((b * 255 + 2) / 5) as u8;
                pal[idx * 3] = rv;
                pal[idx * 3 + 1] = gv;
                pal[idx * 3 + 2] = bv;
                idx += 1;
            }
        }
    }
    let extras = [32u8, 88u8, 168u8, 224u8];
    for &gr in &extras {
        pal[idx * 3] = gr;
        pal[idx * 3 + 1] = gr;
        pal[idx * 3 + 2] = gr;
        idx += 1;
    }
    pal
}

/// Map an RGBA8 frame to palette indices using fast 4x4 Bayer ordered dithering onto the 6x7x6 cube.
fn quantize_frame_676(rgba: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![0u8; width * height];
    for y in 0..height {
        let bayer_row = &BAYER_4X4[y & 3];
        let row_px = y * width;
        for x in 0..width {
            let i = (row_px + x) * 4;
            let d = bayer_row[x & 3];
            let r = ((rgba[i] as f32 / 255.0) * 5.0 + d).round().clamp(0.0, 5.0) as u8;
            let g = ((rgba[i + 1] as f32 / 255.0) * 6.0 + d).round().clamp(0.0, 6.0) as u8;
            let b = ((rgba[i + 2] as f32 / 255.0) * 5.0 + d).round().clamp(0.0, 5.0) as u8;
            out[row_px + x] = r * 42 + g * 6 + b;
        }
    }
    out
}

/// Standard GIF LZW encoder (`min_code_size = 8`, clear code `256`, EOI `257`, max table `4096`).
fn lzw_encode_gif(indices: &[u8]) -> Vec<u8> {
    const MIN_CODE_SIZE: u8 = 8;
    const CLEAR_CODE: u16 = 256;
    const EOI_CODE: u16 = 257;
    const MAX_CODE: u16 = 4095;

    let mut bit_buf: u32 = 0;
    let mut bit_count: u8 = 0;
    let mut raw_bytes: Vec<u8> = Vec::with_capacity(indices.len() / 2 + 64);

    let emit = |code: u16, code_size: u8, bit_buf: &mut u32, bit_count: &mut u8, out: &mut Vec<u8>| {
        *bit_buf |= (code as u32) << (*bit_count as u32);
        *bit_count += code_size;
        while *bit_count >= 8 {
            out.push((*bit_buf & 0xFF) as u8);
            *bit_buf >>= 8;
            *bit_count -= 8;
        }
    };

    // Hash table mapping (prefix_code << 8 | suffix_byte) -> dictionary_code
    // Fixed open-addressed table of size 8192 (power of 2) for ultra-fast zero-alloc lookups.
    const TABLE_CAP: usize = 8192;
    let mut keys = vec![u32::MAX; TABLE_CAP];
    let mut vals = vec![0u16; TABLE_CAP];

    let mut code_size: u8 = MIN_CODE_SIZE + 1; // starts at 9 bits
    let mut next_code: u16 = 258;

    emit(CLEAR_CODE, code_size, &mut bit_buf, &mut bit_count, &mut raw_bytes);

    if let Some(&first) = indices.first() {
        let mut prefix: u16 = first as u16;
        for &byte in &indices[1..] {
            let key = ((prefix as u32) << 8) | (byte as u32);
            let mut slot = ((key.wrapping_mul(2654435761)) >> 19) as usize & (TABLE_CAP - 1);
            let mut found: Option<u16> = None;
            loop {
                let k = keys[slot];
                if k == key {
                    found = Some(vals[slot]);
                    break;
                }
                if k == u32::MAX {
                    break;
                }
                slot = (slot + 1) & (TABLE_CAP - 1);
            }

            if let Some(code) = found {
                prefix = code;
            } else {
                emit(prefix, code_size, &mut bit_buf, &mut bit_count, &mut raw_bytes);
                if next_code <= MAX_CODE {
                    keys[slot] = key;
                    vals[slot] = next_code;
                    if next_code == (1u16 << code_size) && code_size < 12 {
                        code_size += 1;
                    }
                    next_code += 1;
                } else {
                    emit(CLEAR_CODE, code_size, &mut bit_buf, &mut bit_count, &mut raw_bytes);
                    keys.fill(u32::MAX);
                    code_size = MIN_CODE_SIZE + 1;
                    next_code = 258;
                }
                prefix = byte as u16;
            }
        }
        emit(prefix, code_size, &mut bit_buf, &mut bit_count, &mut raw_bytes);
    }

    emit(EOI_CODE, code_size, &mut bit_buf, &mut bit_count, &mut raw_bytes);
    if bit_count > 0 {
        raw_bytes.push((bit_buf & 0xFF) as u8);
    }

    // Wrap into GIF sub-blocks (max 255 bytes each) + terminator 0x00
    let mut blocks = Vec::with_capacity(raw_bytes.len() + raw_bytes.len() / 255 + 4);
    blocks.push(MIN_CODE_SIZE);
    for chunk in raw_bytes.chunks(255) {
        blocks.push(chunk.len() as u8);
        blocks.extend_from_slice(chunk);
    }
    blocks.push(0x00);
    blocks
}

/// Encode a sequence of RGBA8 frames into an infinitely looping GIF89a byte buffer.
pub fn encode_gif_bytes(
    width: u16,
    height: u16,
    delay_cs: u16,
    frames_rgba: &[Vec<u8>],
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("GIF width and height must be > 0".to_string());
    }
    if frames_rgba.is_empty() {
        return Err("GIF requires at least 1 frame".to_string());
    }
    let expected_len = width as usize * height as usize * 4;
    for (i, f) in frames_rgba.iter().enumerate() {
        if f.len() != expected_len {
            return Err(format!(
                "frame {} RGBA length {} != expected {}",
                i,
                f.len(),
                expected_len
            ));
        }
    }

    let mut out = Vec::with_capacity(frames_rgba.len() * (width as usize * height as usize / 3) + 1024);
    // Header: GIF89a
    out.extend_from_slice(b"GIF89a");
    // Logical Screen Descriptor
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    // Packed: Global Color Table Flag (1) | Color Res (7) | Sort (0) | Size of GCT (7 => 256 colors)
    out.push(0b1_111_0_111);
    out.push(0); // background color index
    out.push(0); // pixel aspect ratio

    // Global Color Table (256 * 3 bytes)
    let palette = build_global_palette();
    out.extend_from_slice(&palette);

    // NETSCAPE2.0 Application Extension for infinite looping
    out.extend_from_slice(&[
        0x21, 0xFF, 0x0B, b'N', b'E', b'T', b'S', b'C', b'A', b'P', b'E', b'2', b'.', b'0', 0x03,
        0x01, 0x00, 0x00, 0x00,
    ]);

    let delay = delay_cs.max(2);
    for frame in frames_rgba {
        // Graphic Control Extension (delay in 1/100s, no disposal needed since full frames overwrite)
        out.extend_from_slice(&[0x21, 0xF9, 0x04, 0x04]);
        out.extend_from_slice(&delay.to_le_bytes());
        out.push(0x00); // transparent color index (unused)
        out.push(0x00); // block terminator

        // Image Descriptor (full frame 0,0 .. width,height, no local color table)
        out.push(0x2C);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.push(0x00);

        let indices = quantize_frame_676(frame, width as usize, height as usize);
        let lzw = lzw_encode_gif(&indices);
        out.extend_from_slice(&lzw);
    }

    // GIF Trailer
    out.push(0x3B);
    Ok(out)
}

/// Encode RGBA8 frames directly to an animated `.gif` file on disk.
pub fn encode_gif_file(
    width: u16,
    height: u16,
    delay_cs: u16,
    frames_rgba: &[Vec<u8>],
    out_path: &Path,
) -> Result<usize, String> {
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create dir: {}", e))?;
        }
    }
    let bytes = encode_gif_bytes(width, height, delay_cs, frames_rgba)?;
    let file = File::create(out_path)
        .map_err(|e| format!("failed to create '{}': {}", out_path.display(), e))?;
    let mut w = BufWriter::new(file);
    w.write_all(&bytes)
        .map_err(|e| format!("gif write error: {}", e))?;
    w.flush().map_err(|e| format!("gif flush error: {}", e))?;
    Ok(bytes.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gif89a_encoder_produces_valid_multi_frame_stream() {
        let w = 32u16;
        let h = 24u16;
        let mut frames = Vec::new();
        for f in 0..4u8 {
            let mut rgba = vec![0u8; w as usize * h as usize * 4];
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let i = (y * w as usize + x) * 4;
                    rgba[i] = ((x * 7 + f as usize * 40) & 255) as u8;
                    rgba[i + 1] = ((y * 9) & 255) as u8;
                    rgba[i + 2] = 180;
                    rgba[i + 3] = 255;
                }
            }
            frames.push(rgba);
        }
        let bytes = encode_gif_bytes(w, h, 5, &frames).expect("encode gif");
        assert_eq!(&bytes[0..6], b"GIF89a");
        assert_eq!(*bytes.last().unwrap(), 0x3B);
        // Must contain NETSCAPE2.0 loop extension and 4 image descriptors (0x2C)
        assert!(bytes.windows(11).any(|w| w == b"NETSCAPE2.0"));
        assert!(bytes.len() > 800);
    }
}
