use vsdbox_abi::TelemetryValue;
use vsdbox_dsl::ir::{CompiledGame, HudWidgetConfig, HudWidgetKind};
use vsdbox_sim::SceneSnapshot;

/// Resolve the effective list of HUD widgets for a game snapshot:
/// uses the explicit `hud { ... }` block if declared, otherwise derives
/// default `Text` / `Table` widgets from `@hud` state fields.
pub fn resolve_hud_widgets(game: &CompiledGame, snapshot: &SceneSnapshot) -> Vec<HudWidgetConfig> {
    if !game.hud_widgets.is_empty() {
        return game.hud_widgets.clone();
    }
    let mut out = Vec::new();
    for (name, val) in &snapshot.hud {
        let kind = match val {
            TelemetryValue::List(_) => HudWidgetKind::Table,
            _ => HudWidgetKind::Text,
        };
        out.push(HudWidgetConfig {
            kind,
            label: name.clone(),
            field: name.clone(),
            color: [0.58, 0.64, 0.72],
        });
    }
    out
}

/// Evaluate whether a `Banner` widget should be visible and return the text to display.
pub fn eval_banner_text(w: &HudWidgetConfig, val: Option<&TelemetryValue>) -> Option<String> {
    let HudWidgetKind::Banner { when_eq, unless_eq } = &w.kind else {
        return None;
    };
    let cur = val.map(format_telemetry_scalar).unwrap_or_default();
    let active = if let Some(expected) = when_eq {
        cur == *expected
    } else if let Some(excluded) = unless_eq {
        !cur.is_empty() && cur != *excluded
    } else {
        !cur.is_empty() && cur != "false" && cur != "0"
    };
    if !active {
        return None;
    }
    if !w.label.is_empty() && (when_eq.is_some() || cur == "true") {
        Some(w.label.clone())
    } else if !w.label.is_empty() && !cur.is_empty() {
        Some(format!("{}: {}", w.label, cur))
    } else if !cur.is_empty() {
        Some(cur)
    } else {
        Some(w.label.clone())
    }
}

/// Format a non-list telemetry value compactly for both CPU and Bevy HUDs.
pub fn format_telemetry_scalar(v: &TelemetryValue) -> String {
    match v {
        TelemetryValue::I32(n) => n.to_string(),
        TelemetryValue::F32(f) => {
            if (f - f.round()).abs() < 1e-3 {
                format!("{}", f.round() as i64)
            } else {
                format!("{:.2}", f)
            }
        }
        TelemetryValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        TelemetryValue::Str(s) => s.clone(),
        TelemetryValue::Vec3(a) => format!("({:.1}, {:.1}, {:.1})", a[0], a[1], a[2]),
        TelemetryValue::List(items) => {
            if items.is_empty() {
                "-".to_string()
            } else {
                items
                    .iter()
                    .enumerate()
                    .map(|(i, it)| format!("#{}:{}", i + 1, format_telemetry_scalar(it)))
                    .collect::<Vec<_>>()
                    .join("  ")
            }
        }
    }
}

/// Extract numeric value from a `TelemetryValue` for `Bar` progress widgets.
pub fn telemetry_as_f32(v: &TelemetryValue) -> f32 {
    match v {
        TelemetryValue::I32(n) => *n as f32,
        TelemetryValue::F32(f) => *f,
        TelemetryValue::Bool(b) => if *b { 1.0 } else { 0.0 },
        TelemetryValue::List(items) => items.len() as f32,
        _ => 0.0,
    }
}

/// Draw the unified HUD overlay onto an RGBA8 framebuffer in-place.
pub fn draw_hud_overlay(
    rgba: &mut [u8],
    w: usize,
    h: usize,
    game: &CompiledGame,
    snapshot: &SceneSnapshot,
) {
    if w < 120 || h < 80 {
        return;
    }
    let widgets = resolve_hud_widgets(game, snapshot);
    if widgets.is_empty() {
        return;
    }

    let mut panel_widgets = Vec::new();
    let mut banners = Vec::new();
    for widget in &widgets {
        if matches!(widget.kind, HudWidgetKind::Banner { .. }) {
            if let Some(text) = eval_banner_text(widget, snapshot.hud.get(&widget.field)) {
                banners.push((text, widget.color));
            }
        } else {
            panel_widgets.push(widget);
        }
    }

    let scale = if w >= 640 { 2usize } else { 1usize };
    let small_scale = if w >= 1100 { 2usize } else { 1usize };
    let pad = if scale == 2 { 12usize } else { 8usize };
    let line_h = 7 * scale + 6;
    let small_line_h = 7 * small_scale + 5;

    // 1. Top-left HUD panel
    if !panel_widgets.is_empty() {
        let title = if game.world.title.is_empty() {
            "VSD"
        } else {
            game.world.title.as_str()
        };

        let mut content_w = text_width(title, scale).max(150);
        let mut content_h = line_h + 6; // title + divider spacing

        for widget in &panel_widgets {
            let val = snapshot.hud.get(&widget.field);
            match &widget.kind {
                HudWidgetKind::Text => {
                    let vstr = val.map(format_telemetry_scalar).unwrap_or_else(|| "-".into());
                    let row_w = text_width(&widget.label, small_scale)
                        + 18
                        + text_width(&vstr, small_scale);
                    content_w = content_w.max(row_w);
                    content_h += small_line_h + 2;
                }
                HudWidgetKind::Bar { max } => {
                    let cur = val.map(telemetry_as_f32).unwrap_or(0.0);
                    let readout = format_bar_readout(cur, *max);
                    let row_w = text_width(&widget.label, small_scale)
                        + 16
                        + text_width(&readout, small_scale);
                    content_w = content_w.max(row_w).max(170);
                    content_h += small_line_h + (if scale == 2 { 14 } else { 10 });
                }
                HudWidgetKind::Table => {
                    let items = match val {
                        Some(TelemetryValue::List(v)) => v.as_slice(),
                        _ => &[],
                    };
                    let cols = items.len().clamp(1, 9);
                    let cell_w = if small_scale == 2 { 44 } else { 26 };
                    let table_w = (cols * cell_w).max(text_width(&widget.label, small_scale));
                    content_w = content_w.max(table_w);
                    let rows = if items.is_empty() {
                        1
                    } else {
                        items.len().div_ceil(9)
                    };
                    let row_block_h = if items.is_empty() {
                        small_line_h + 4
                    } else {
                        rows * (small_line_h * 2 + 6)
                    };
                    content_h += small_line_h + row_block_h + 4;
                }
                HudWidgetKind::Banner { .. } => {}
            }
        }

        let panel_w = (content_w + pad * 2).min(w.saturating_sub(24));
        let panel_h = (content_h + pad * 2).min(h.saturating_sub(24));
        let px = 12usize;
        let py = 12usize;

        // Translucent dark card + border + cyan top accent bar
        fill_rect_blend(rgba, w, h, px, py, panel_w, panel_h, [11, 16, 28, 206]);
        stroke_rect_blend(rgba, w, h, px, py, panel_w, panel_h, [100, 132, 188, 120]);
        fill_rect_blend(rgba, w, h, px, py, panel_w, 2, [56, 189, 248, 235]);

        let mut cy = py + pad;
        let inner_x = px + pad;
        let inner_w = panel_w.saturating_sub(pad * 2);

        draw_text(rgba, w, h, inner_x, cy, title, scale, [248, 250, 252, 255]);
        cy += line_h;
        fill_rect_blend(rgba, w, h, inner_x, cy, inner_w, 1, [71, 85, 105, 160]);
        cy += 6;

        for widget in &panel_widgets {
            if cy + small_line_h >= py + panel_h {
                break;
            }
            let val = snapshot.hud.get(&widget.field);
            match &widget.kind {
                HudWidgetKind::Text => {
                    let vstr = val.map(format_telemetry_scalar).unwrap_or_else(|| "-".into());
                    let label_col = color_rgba(widget.color, 255);
                    draw_text(rgba, w, h, inner_x, cy, &widget.label, small_scale, label_col);
                    let vw = text_width(&vstr, small_scale);
                    let vx = inner_x + inner_w.saturating_sub(vw);
                    draw_text(rgba, w, h, vx, cy, &vstr, small_scale, [241, 245, 249, 255]);
                    cy += small_line_h + 2;
                }
                HudWidgetKind::Bar { max } => {
                    let cur = val.map(telemetry_as_f32).unwrap_or(0.0);
                    let ratio = if *max > 0.0 {
                        (cur / *max).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let readout = format_bar_readout(cur, *max);
                    draw_text(
                        rgba,
                        w,
                        h,
                        inner_x,
                        cy,
                        &widget.label,
                        small_scale,
                        [148, 163, 184, 255],
                    );
                    let rw = text_width(&readout, small_scale);
                    let rx = inner_x + inner_w.saturating_sub(rw);
                    draw_text(rgba, w, h, rx, cy, &readout, small_scale, [241, 245, 249, 255]);
                    cy += small_line_h;

                    let bar_h = if scale == 2 { 8 } else { 6 };
                    fill_rect_blend(rgba, w, h, inner_x, cy, inner_w, bar_h, [30, 41, 59, 235]);
                    let fill_w = ((inner_w as f32) * ratio).round() as usize;
                    let fill_col = color_rgba(widget.color, 255);
                    if fill_w > 0 {
                        fill_rect_blend(rgba, w, h, inner_x, cy, fill_w.min(inner_w), bar_h, fill_col);
                    }
                    stroke_rect_blend(rgba, w, h, inner_x, cy, inner_w, bar_h, [71, 85, 105, 160]);
                    cy += bar_h + 6;
                }
                HudWidgetKind::Table => {
                    let header_col = color_rgba(widget.color, 255);
                    draw_text(rgba, w, h, inner_x, cy, &widget.label, small_scale, header_col);
                    cy += small_line_h;

                    let items = match val {
                        Some(TelemetryValue::List(v)) => v.as_slice(),
                        _ => &[],
                    };
                    if items.is_empty() {
                        draw_text(rgba, w, h, inner_x, cy, "-", small_scale, [148, 163, 184, 255]);
                        cy += small_line_h + 4;
                    } else {
                        let cell_w = if small_scale == 2 { 44 } else { 26 };
                        for (row_idx, chunk) in items.chunks(9).enumerate() {
                            let row_y = cy;
                            let cell_h = small_line_h * 2 + 2;
                            if row_y + cell_h >= py + panel_h {
                                break;
                            }
                            for (ci, item) in chunk.iter().enumerate() {
                                let cx = inner_x + ci * cell_w;
                                if cx + cell_w > px + panel_w - 4 {
                                    break;
                                }
                                fill_rect_blend(
                                    rgba,
                                    w,
                                    h,
                                    cx,
                                    row_y,
                                    cell_w.saturating_sub(2),
                                    cell_h,
                                    [24, 34, 54, 220],
                                );
                                stroke_rect_blend(
                                    rgba,
                                    w,
                                    h,
                                    cx,
                                    row_y,
                                    cell_w.saturating_sub(2),
                                    cell_h,
                                    [71, 85, 105, 140],
                                );
                                let idx_str = format!("{}", row_idx * 9 + ci + 1);
                                let val_str = format_telemetry_scalar(item);
                                let iw = text_width(&idx_str, small_scale);
                                let vw = text_width(&val_str, small_scale);
                                let ix = cx + cell_w.saturating_sub(2 + iw) / 2;
                                let vx = cx + cell_w.saturating_sub(2 + vw) / 2;
                                draw_text(
                                    rgba,
                                    w,
                                    h,
                                    ix,
                                    row_y + 2,
                                    &idx_str,
                                    small_scale,
                                    [148, 163, 184, 255],
                                );
                                draw_text(
                                    rgba,
                                    w,
                                    h,
                                    vx,
                                    row_y + small_line_h + 1,
                                    &val_str,
                                    small_scale,
                                    [248, 250, 252, 255],
                                );
                            }
                            cy += cell_h + 4;
                        }
                    }
                }
                HudWidgetKind::Banner { .. } => {}
            }
        }
    }

    // 2. Top-center Banner pills
    let mut by = 14usize;
    for (text, color) in banners {
        let tw = text_width(&text, scale);
        let bh = 7 * scale + 16;
        let bw = (tw + 28).min(w.saturating_sub(24));
        let bx = (w.saturating_sub(bw)) / 2;
        let accent = color_rgba(color, 255);
        fill_rect_blend(rgba, w, h, bx, by, bw, bh, [15, 23, 42, 232]);
        stroke_rect_blend(rgba, w, h, bx, by, bw, bh, [accent[0], accent[1], accent[2], 220]);
        fill_rect_blend(rgba, w, h, bx, by, 4, bh, accent);
        let tx = bx + (bw.saturating_sub(tw)) / 2;
        let ty = by + (bh.saturating_sub(7 * scale)) / 2;
        draw_text(rgba, w, h, tx, ty, &text, scale, [248, 250, 252, 255]);
        by += bh + 8;
    }
}

fn format_bar_readout(cur: f32, max: f32) -> String {
    let c = if (cur - cur.round()).abs() < 1e-2 {
        format!("{}", cur.round() as i64)
    } else {
        format!("{:.1}", cur)
    };
    let m = if (max - max.round()).abs() < 1e-2 {
        format!("{}", max.round() as i64)
    } else {
        format!("{:.1}", max)
    };
    format!("{}/{}", c, m)
}

#[inline]
fn color_rgba(rgb: [f32; 3], a: u8) -> [u8; 4] {
    [
        (rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        a,
    ]
}

#[inline]
fn blend_px(rgba: &mut [u8], idx: usize, col: [u8; 4]) {
    let a = col[3] as u32;
    if a == 0 {
        return;
    }
    if a == 255 {
        rgba[idx] = col[0];
        rgba[idx + 1] = col[1];
        rgba[idx + 2] = col[2];
        rgba[idx + 3] = 255;
        return;
    }
    let inv = 255 - a;
    rgba[idx] = ((col[0] as u32 * a + rgba[idx] as u32 * inv) / 255) as u8;
    rgba[idx + 1] = ((col[1] as u32 * a + rgba[idx + 1] as u32 * inv) / 255) as u8;
    rgba[idx + 2] = ((col[2] as u32 * a + rgba[idx + 2] as u32 * inv) / 255) as u8;
    rgba[idx + 3] = 255;
}

fn fill_rect_blend(
    rgba: &mut [u8],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    rw: usize,
    rh: usize,
    col: [u8; 4],
) {
    let x1 = (x + rw).min(w);
    let y1 = (y + rh).min(h);
    for py in y..y1 {
        let row = py * w;
        for px in x..x1 {
            blend_px(rgba, (row + px) * 4, col);
        }
    }
}

fn stroke_rect_blend(
    rgba: &mut [u8],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    rw: usize,
    rh: usize,
    col: [u8; 4],
) {
    if rw == 0 || rh == 0 {
        return;
    }
    fill_rect_blend(rgba, w, h, x, y, rw, 1, col);
    if rh > 1 {
        fill_rect_blend(rgba, w, h, x, y + rh - 1, rw, 1, col);
    }
    if rh > 2 {
        fill_rect_blend(rgba, w, h, x, y + 1, 1, rh - 2, col);
        if rw > 1 {
            fill_rect_blend(rgba, w, h, x + rw - 1, y + 1, 1, rh - 2, col);
        }
    }
}

fn text_width(s: &str, scale: usize) -> usize {
    let count = s.chars().count();
    if count == 0 {
        0
    } else {
        count * (6 * scale) - scale
    }
}

pub(crate) fn draw_centered_floating_label(
    rgba: &mut [u8],
    w: usize,
    h: usize,
    cx: i32,
    cy: i32,
    text: &str,
    scale: usize,
    color_rgb: [f32; 3],
    alpha: f32,
) {
    let tw = text_width(text, scale) as i32;
    let th = (7 * scale) as i32;
    let x = cx - tw / 2;
    let y = cy - th / 2;
    if x < 0 || y < 0 || (x + tw) as usize >= w || (y + th) as usize >= h {
        return;
    }
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    if a < 10 {
        return;
    }
    let shadow_a = ((a as u32 * 210) / 255) as u8;
    let pad = 4usize;
    let bx = (x as usize).saturating_sub(pad);
    let by = (y as usize).saturating_sub(2);
    fill_rect_blend(
        rgba,
        w,
        h,
        bx,
        by,
        tw as usize + pad * 2,
        th as usize + 4,
        [10, 14, 24, ((a as u32 * 145) / 255) as u8],
    );
    draw_text(
        rgba,
        w,
        h,
        x as usize + 1,
        y as usize + 1,
        text,
        scale,
        [0, 0, 0, shadow_a],
    );
    draw_text(
        rgba,
        w,
        h,
        x as usize,
        y as usize,
        text,
        scale,
        [
            (color_rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (color_rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (color_rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8,
            a,
        ],
    );
}

/// Draw a crisp world-projected 3D floating healthbar centered at `(cx, cy)`.
#[allow(clippy::too_many_arguments)]
pub fn draw_world_healthbar(
    rgba: &mut [u8],
    w: usize,
    h: usize,
    cx: i32,
    cy: i32,
    ratio: f32,
    color_rgb: [f32; 3],
    bar_w: usize,
    bar_h: usize,
) {
    let x0 = cx - (bar_w as i32) / 2;
    let y0 = cy - (bar_h as i32) / 2;
    if x0 < 0 || y0 < 0 || (x0 as usize) + bar_w >= w || (y0 as usize) + bar_h >= h {
        return;
    }
    let ux = x0 as usize;
    let uy = y0 as usize;
    // Outer shadow / dark backdrop
    fill_rect_blend(rgba, w, h, ux.saturating_sub(1), uy.saturating_sub(1), bar_w + 2, bar_h + 2, [8, 12, 20, 215]);
    fill_rect_blend(rgba, w, h, ux, uy, bar_w, bar_h, [22, 30, 46, 230]);
    let fill_w = ((bar_w as f32) * ratio.clamp(0.0, 1.0)).round() as usize;
    if fill_w > 0 {
        let r = (color_rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8;
        let g = (color_rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8;
        let b = (color_rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8;
        fill_rect_blend(rgba, w, h, ux, uy, fill_w.min(bar_w), bar_h, [r, g, b, 245]);
        // Subtle top gloss highlight
        if bar_h >= 4 {
            fill_rect_blend(
                rgba,
                w,
                h,
                ux,
                uy,
                fill_w.min(bar_w),
                (bar_h / 3).max(1),
                [255, 255, 255, 65],
            );
        }
    }
    stroke_rect_blend(rgba, w, h, ux, uy, bar_w, bar_h, [203, 213, 225, 165]);
}

/// Draw a cinematic bottom-center NPC/mission dialogue box onto the RGBA framebuffer.
pub fn draw_dialogue_box(rgba: &mut [u8], w: usize, h: usize, speaker: &str, text: &str) {
    let scale = if w >= 960 { 2 } else { 1 };
    let pad = if scale == 2 { 14 } else { 10 };
    let box_w = ((w as f32 * 0.74) as usize).clamp(240.min(w), w.saturating_sub(24));
    let line_h = 8 * scale + 4;
    let has_speaker = !speaker.is_empty();
    let max_chars = (box_w.saturating_sub(pad * 2 + 10)) / (6 * scale).max(1);

    // Word-wrap body text into up to 2 clean lines
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let sep = if cur.is_empty() { 0 } else { 1 };
        if cur.chars().count() + sep + word.chars().count() <= max_chars {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
        } else {
            if !cur.is_empty() {
                lines.push(cur);
            }
            cur = word.chars().take(max_chars).collect();
            if lines.len() >= 1 {
                // Keep accumulating on line 2 until max_chars
                if lines.len() >= 2 {
                    break;
                }
            }
        }
    }
    if !cur.is_empty() && lines.len() < 2 {
        lines.push(cur);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }

    let total_lines = lines.len() + if has_speaker { 1 } else { 0 };
    let box_h = pad * 2 + line_h * total_lines + 4;
    if box_h + 16 >= h || box_w < 60 {
        return;
    }
    let bx = (w - box_w) / 2;
    let by = h - box_h - 14;

    fill_rect_blend(rgba, w, h, bx, by, box_w, box_h, [10, 16, 28, 228]);
    fill_rect_blend(rgba, w, h, bx, by, 4, box_h, [56, 232, 255, 255]);
    stroke_rect_blend(rgba, w, h, bx, by, box_w, box_h, [71, 85, 105, 190]);

    let mut cy = by + pad;
    let tx = bx + pad + 4;
    if has_speaker {
        let sp: String = speaker.chars().take(max_chars).collect();
        draw_text(rgba, w, h, tx, cy, &sp.to_uppercase(), scale, [56, 232, 255, 255]);
        cy += line_h + 2;
    }
    for line in &lines {
        draw_text(rgba, w, h, tx, cy, line, scale, [241, 245, 249, 255]);
        cy += line_h;
    }
}

/// Draw a crisp top-right mission/event toast banner onto the RGBA framebuffer
/// (top-right avoids any collision with the top-left HUD card).
pub fn draw_toast_banner(rgba: &mut [u8], w: usize, h: usize, text: &str) {
    let scale = if w >= 1000 { 2 } else { 1 };
    let pad_x = if scale == 2 { 16 } else { 10 };
    let pad_y = if scale == 2 { 8 } else { 6 };
    let max_bw = ((w as f32 * 0.44) as usize).max(160).min(w.saturating_sub(24));
    let max_chars = (max_bw.saturating_sub(pad_x * 2)) / (6 * scale).max(1);
    let clipped: String = text.chars().take(max_chars).collect();
    let tw = text_width(&clipped, scale);
    let bw = (tw + pad_x * 2).min(max_bw);
    let bh = 7 * scale + pad_y * 2;
    if bh + 18 >= h || bw < 40 {
        return;
    }
    let bx = w.saturating_sub(bw + 14);
    let by = 14;

    fill_rect_blend(rgba, w, h, bx, by, bw, bh, [15, 23, 42, 230]);
    fill_rect_blend(rgba, w, h, bx, by + bh.saturating_sub(2), bw, 2, [251, 191, 36, 245]);
    stroke_rect_blend(rgba, w, h, bx, by, bw, bh, [251, 191, 36, 170]);

    let tx = bx + (bw.saturating_sub(tw)) / 2;
    let ty = by + pad_y;
    draw_text(rgba, w, h, tx, ty, &clipped, scale, [254, 243, 199, 255]);
}

/// Draw a crisp center-screen crosshair reticle for FPS / tactical modes.
pub fn draw_crosshair(rgba: &mut [u8], w: usize, h: usize) {
    let cx = w / 2;
    let cy = h / 2;
    if cx < 14 || cy < 14 {
        return;
    }
    let gap = 4usize;
    let arm = 7usize;
    let col = [226, 255, 245, 220];
    let shadow = [10, 15, 24, 180];
    // Horizontal arms
    fill_rect_blend(rgba, w, h, cx - gap - arm, cy, arm, 2, shadow);
    fill_rect_blend(rgba, w, h, cx + gap, cy, arm, 2, shadow);
    fill_rect_blend(rgba, w, h, cx - gap - arm, cy - 1, arm, 2, col);
    fill_rect_blend(rgba, w, h, cx + gap, cy - 1, arm, 2, col);
    // Vertical arms
    fill_rect_blend(rgba, w, h, cx, cy - gap - arm, 2, arm, shadow);
    fill_rect_blend(rgba, w, h, cx, cy + gap, 2, arm, shadow);
    fill_rect_blend(rgba, w, h, cx - 1, cy - gap - arm, 2, arm, col);
    fill_rect_blend(rgba, w, h, cx - 1, cy + gap, 2, arm, col);
    // Center dot
    fill_rect_blend(rgba, w, h, cx - 1, cy - 1, 2, 2, [56, 232, 255, 240]);
}

fn draw_text(
    rgba: &mut [u8],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    s: &str,
    scale: usize,
    col: [u8; 4],
) {
    let mut cx = x;
    for ch in s.chars() {
        let glyph = glyph_5x7(normalize_char(ch));
        for (row, &bits) in glyph.iter().enumerate() {
            for col_i in 0..5 {
                if (bits >> (4 - col_i)) & 1 != 0 {
                    fill_rect_blend(
                        rgba,
                        w,
                        h,
                        cx + col_i * scale,
                        y + row * scale,
                        scale,
                        scale,
                        col,
                    );
                }
            }
        }
        cx += 6 * scale;
        if cx >= w {
            break;
        }
    }
}

fn normalize_char(ch: char) -> char {
    match ch {
        'á' | 'à' | 'ä' | 'â' => 'a',
        'Á' | 'À' | 'Ä' | 'Â' => 'A',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'É' | 'È' | 'Ë' | 'Ê' => 'E',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'Í' | 'Ì' | 'Ï' | 'Î' => 'I',
        'ó' | 'ò' | 'ö' | 'ô' => 'o',
        'Ó' | 'Ò' | 'Ö' | 'Ô' => 'O',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'Ú' | 'Ù' | 'Ü' | 'Û' => 'U',
        'ñ' => 'n',
        'Ñ' => 'N',
        '¡' => '!',
        '¿' => '?',
        '—' | '–' => '-',
        _ => ch,
    }
}

/// Crisp 5x7 monochrome bitmap glyphs (5 bits wide, MSB on left, 7 rows).
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '"' => [0x0A, 0x0A, 0x00, 0x00, 0x00, 0x00, 0x00],
        '#' => [0x0A, 0x1F, 0x0A, 0x0A, 0x1F, 0x0A, 0x00],
        '$' => [0x04, 0x0F, 0x14, 0x0E, 0x05, 0x1E, 0x04],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '&' => [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D],
        '\'' => [0x04, 0x04, 0x08, 0x00, 0x00, 0x00, 0x00],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '*' => [0x00, 0x04, 0x15, 0x0E, 0x15, 0x04, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        ';' => [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x08],
        '<' => [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
        '=' => [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00],
        '>' => [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08],
        '?' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
        '@' => [0x0E, 0x11, 0x17, 0x15, 0x17, 0x10, 0x0E],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '[' => [0x0E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0E],
        '\\' => [0x10, 0x08, 0x08, 0x04, 0x02, 0x02, 0x01],
        ']' => [0x0E, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0E],
        '^' => [0x04, 0x0A, 0x11, 0x00, 0x00, 0x00, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        'a' => [0x00, 0x00, 0x0E, 0x01, 0x0F, 0x11, 0x0F],
        'b' => [0x10, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x1E],
        'c' => [0x00, 0x00, 0x0E, 0x10, 0x10, 0x11, 0x0E],
        'd' => [0x01, 0x01, 0x0F, 0x11, 0x11, 0x11, 0x0F],
        'e' => [0x00, 0x00, 0x0E, 0x11, 0x1F, 0x10, 0x0E],
        'f' => [0x06, 0x08, 0x1C, 0x08, 0x08, 0x08, 0x08],
        'g' => [0x00, 0x00, 0x0F, 0x11, 0x0F, 0x01, 0x0E],
        'h' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x11],
        'i' => [0x04, 0x00, 0x0C, 0x04, 0x04, 0x04, 0x0E],
        'j' => [0x02, 0x00, 0x06, 0x02, 0x02, 0x12, 0x0C],
        'k' => [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12],
        'l' => [0x0C, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'm' => [0x00, 0x00, 0x1A, 0x15, 0x15, 0x15, 0x11],
        'n' => [0x00, 0x00, 0x16, 0x19, 0x11, 0x11, 0x11],
        'o' => [0x00, 0x00, 0x0E, 0x11, 0x11, 0x11, 0x0E],
        'p' => [0x00, 0x00, 0x1E, 0x11, 0x1E, 0x10, 0x10],
        'q' => [0x00, 0x00, 0x0F, 0x11, 0x0F, 0x01, 0x01],
        'r' => [0x00, 0x00, 0x16, 0x19, 0x10, 0x10, 0x10],
        's' => [0x00, 0x00, 0x0F, 0x10, 0x0E, 0x01, 0x1E],
        't' => [0x08, 0x08, 0x1C, 0x08, 0x08, 0x09, 0x06],
        'u' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x13, 0x0D],
        'v' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'w' => [0x00, 0x00, 0x11, 0x11, 0x15, 0x15, 0x0A],
        'x' => [0x00, 0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11],
        'y' => [0x00, 0x00, 0x11, 0x11, 0x0F, 0x01, 0x0E],
        'z' => [0x00, 0x00, 0x1F, 0x02, 0x04, 0x08, 0x1F],
        '{' => [0x02, 0x04, 0x04, 0x08, 0x04, 0x04, 0x02],
        '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        '}' => [0x08, 0x04, 0x04, 0x02, 0x04, 0x04, 0x08],
        '~' => [0x00, 0x08, 0x15, 0x02, 0x00, 0x00, 0x00],
        _ => [0x0E, 0x11, 0x02, 0x04, 0x04, 0x00, 0x04],
    }
}

#[cfg(test)]
mod tests {
    use crate::{render_snapshot_rgba, resolve_camera, RenderOptions};

    #[test]
    fn unified_hud_block_draws_panel_and_banner() {
        let src = r##"
world {
    title: "HUD Test Arena"
    gravity: (0, -9.81, 0)
    tick_hz: 60
    bounds: [-20..20, -5..20, -20..20]
    sky: "day"
    seed: 42
    fuel_per_tick: 50000
}

part ground_m = box(10, 1, 10) | mat("#2e4053")
prefab ground { mesh: ground_m, body: static, collider: box }
entity g: ground at (0, -0.5, 0)

camera main { at: (8, 6, 8), look: (0, 0, 0), fov: 55 }

state {
    hp: i32 = 75
    score: i32 = 120
    scores: list<i32, 6> = []
    status: str = "VICTORIA"
}

hud {
    bar hp label="Vida" max=100 color="#22c55e"
    text score label="Puntos" color="#38bdf8"
    table scores label="Rondas"
    banner status label="GANASTE!" when="VICTORIA" color="#f59e0b"
}

on_init {
    state.scores.push(3)
    state.scores.push(2)
    state.scores.push(4)
}
"##;

        let game = vsdbox_dsl::compile_source(src, Some("hud_test.vsd")).expect("compile");
        assert_eq!(game.hud_widgets.len(), 4);
        // Referenced state fields must automatically be marked hud=true
        assert!(game.state_slots.iter().all(|s| s.hud));

        let snap = vsdbox_sim::simulate_to_tick(&game, 0, None).expect("sim");
        let cam = resolve_camera(&game, Some("main"));

        let with_hud = render_snapshot_rgba(
            &game,
            &snap,
            &cam,
            RenderOptions {
                width: 640,
                height: 360,
                show_hud: true,
            },
        );
        let without_hud = render_snapshot_rgba(
            &game,
            &snap,
            &cam,
            RenderOptions {
                width: 640,
                height: 360,
                show_hud: false,
            },
        );

        // Top-left panel region (x=20..180, y=20..100) must differ
        let mut panel_diffs = 0usize;
        for y in 20..100 {
            for x in 20..180 {
                let i = (y * 640 + x) * 4;
                if with_hud[i..i + 3] != without_hud[i..i + 3] {
                    panel_diffs += 1;
                }
            }
        }
        assert!(panel_diffs > 2000, "expected HUD panel pixels to be drawn, got {}", panel_diffs);

        // Top-center banner region (x=260..380, y=16..44) must differ because status == "VICTORIA"
        let mut banner_diffs = 0usize;
        for y in 16..44 {
            for x in 260..380 {
                let i = (y * 640 + x) * 4;
                if with_hud[i..i + 3] != without_hud[i..i + 3] {
                    banner_diffs += 1;
                }
            }
        }
        assert!(banner_diffs > 500, "expected HUD banner pixels to be drawn, got {}", banner_diffs);
    }
}

