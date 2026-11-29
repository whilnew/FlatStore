use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::path::PathBuf;

use flate2::read::ZlibDecoder;
use ratatui::layout::Rect;

use crate::kitty::{in_tmux, wrap_tmux_passthrough, IconPlacement};

const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Active terminal graphics backend for rendering PNG icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalGraphics {
    None,
    Kitty,
    Foot,
}

impl TerminalGraphics {
    pub fn is_supported(self) -> bool {
        self != Self::None
    }
}

/// Detects whether the current terminal is `foot`.
pub fn detect_foot() -> bool {
    let term = std::env::var("TERM").ok();
    let term_program = std::env::var("TERM_PROGRAM").ok();
    detect_foot_env(term.as_deref(), term_program.as_deref()) || has_foot_ancestor()
}

pub fn detect_foot_env(term: Option<&str>, term_program: Option<&str>) -> bool {
    if let Some(t) = term {
        if t == "foot" || t.starts_with("foot-") {
            return true;
        }
    }
    if let Some(tp) = term_program {
        if tp.eq_ignore_ascii_case("foot") {
            return true;
        }
    }
    false
}

fn parse_proc_stat_ppid(stat: &str) -> Option<u32> {
    let close_paren = stat.rfind(')')?;
    let rest = stat.get(close_paren + 1..)?.trim_start();
    let mut fields = rest.split_whitespace();
    let _state = fields.next()?;
    fields.next()?.parse::<u32>().ok()
}

fn has_foot_ancestor() -> bool {
    let mut pid = std::process::id();
    for _ in 0..16 {
        let comm_path = format!("/proc/{pid}/comm");
        if let Ok(comm) = std::fs::read_to_string(&comm_path) {
            let name = comm.trim();
            if name == "foot" || name == "footclient" {
                return true;
            }
        }
        let stat_path = format!("/proc/{pid}/stat");
        let Ok(stat) = std::fs::read_to_string(&stat_path) else {
            break;
        };
        let Some(ppid) = parse_proc_stat_ppid(&stat) else {
            break;
        };
        if ppid <= 1 || ppid == pid {
            break;
        }
        pid = ppid;
    }
    false
}

/// Queries terminal cell pixel dimensions (`(cell_w, cell_h)`), falling back to `(8, 16)`.
pub fn query_cell_pixel_size() -> (u16, u16) {
    if let Ok(ws) = crossterm::terminal::window_size() {
        if ws.columns > 0 && ws.rows > 0 && ws.width > 0 && ws.height > 0 {
            let cw = (ws.width / ws.columns).max(4);
            let ch = (ws.height / ws.rows).max(8);
            return (cw, ch);
        }
    }
    (8, 16)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>, // RGBA, 4 bytes per pixel
}

/// Decodes a non-interlaced PNG byte slice into an [`RgbaImage`].
pub fn decode_png_rgba(data: &[u8]) -> Option<RgbaImage> {
    if data.len() < 8 || &data[..8] != PNG_SIGNATURE {
        return None;
    }

    let mut pos = 8usize;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut bit_depth = 0u8;
    let mut color_type = 0u8;
    let mut ihdr_seen = false;
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    let mut idat = Vec::new();

    while pos + 12 <= data.len() {
        let len = u32::from_be_bytes(data[pos..pos + 4].try_into().ok()?) as usize;
        let chunk_type = &data[pos + 4..pos + 8];
        let payload_start = pos + 8;
        let payload_end = payload_start.checked_add(len)?;
        if payload_end + 4 > data.len() {
            return None;
        }
        let payload = &data[payload_start..payload_end];

        match chunk_type {
            b"IHDR" => {
                if payload.len() != 13 {
                    return None;
                }
                width = u32::from_be_bytes(payload[0..4].try_into().ok()?);
                height = u32::from_be_bytes(payload[4..8].try_into().ok()?);
                bit_depth = payload[8];
                color_type = payload[9];
                let compression = payload[10];
                let filter = payload[11];
                let interlace = payload[12];
                if width == 0
                    || height == 0
                    || width > 4096
                    || height > 4096
                    || compression != 0
                    || filter != 0
                    || interlace != 0
                {
                    return None;
                }
                ihdr_seen = true;
            }
            b"PLTE" => {
                if !payload.len().is_multiple_of(3) {
                    return None;
                }
                palette = payload.as_chunks::<3>().0.to_vec();
            }
            b"tRNS" => {
                trns = payload.to_vec();
            }
            b"IDAT" => {
                idat.extend_from_slice(payload);
            }
            b"IEND" => break,
            _ => {}
        }

        pos = payload_end + 4;
    }

    if !ihdr_seen || idat.is_empty() || bit_depth != 8 {
        return None;
    }

    let bpp = match color_type {
        0 => 1usize, // Grayscale
        2 => 3usize, // RGB
        3 => 1usize, // Indexed
        4 => 2usize, // Grayscale + Alpha
        6 => 4usize, // RGBA
        _ => return None,
    };

    let row_bytes = (width as usize).checked_mul(bpp)?;
    let expected_raw = (row_bytes + 1).checked_mul(height as usize)?;
    let mut decoder = ZlibDecoder::new(&idat[..]);
    let mut raw = Vec::with_capacity(expected_raw);
    decoder
        .by_ref()
        .take((expected_raw + 1) as u64)
        .read_to_end(&mut raw)
        .ok()?;
    if raw.len() < expected_raw {
        return None;
    }

    let mut prev_row = vec![0u8; row_bytes];
    let mut cur_row = vec![0u8; row_bytes];
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);

    for y in 0..height as usize {
        let src_start = y * (row_bytes + 1);
        let filter_type = raw[src_start];
        let src = &raw[src_start + 1..src_start + 1 + row_bytes];

        for i in 0..row_bytes {
            let a = if i >= bpp { cur_row[i - bpp] } else { 0 };
            let b = prev_row[i];
            let c = if i >= bpp { prev_row[i - bpp] } else { 0 };
            cur_row[i] = match filter_type {
                0 => src[i],
                1 => src[i].wrapping_add(a),
                2 => src[i].wrapping_add(b),
                3 => {
                    let avg = ((u16::from(a) + u16::from(b)) / 2) as u8;
                    src[i].wrapping_add(avg)
                }
                4 => src[i].wrapping_add(paeth_predictor(a, b, c)),
                _ => return None,
            };
        }

        match color_type {
            0 => {
                for &g in &cur_row {
                    rgba.extend_from_slice(&[g, g, g, 255]);
                }
            }
            2 => {
                for px in cur_row.as_chunks::<3>().0 {
                    rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
            3 => {
                for &idx in &cur_row {
                    let rgb = palette.get(idx as usize).copied().unwrap_or([0, 0, 0]);
                    let alpha = trns.get(idx as usize).copied().unwrap_or(255);
                    rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], alpha]);
                }
            }
            4 => {
                for px in cur_row.as_chunks::<2>().0 {
                    rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
                }
            }
            6 => {
                rgba.extend_from_slice(&cur_row);
            }
            _ => return None,
        }

        prev_row.copy_from_slice(&cur_row);
    }

    Some(RgbaImage {
        width,
        height,
        pixels: rgba,
    })
}

fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let a = i32::from(a);
    let b = i32::from(b);
    let c = i32::from(c);
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
    }
}

/// Scales an [`RgbaImage`] proportionally to fit within `(max_w, max_h)` pixels.
pub fn resize_rgba_fit(img: &RgbaImage, max_w: u32, max_h: u32) -> RgbaImage {
    if max_w == 0 || max_h == 0 || img.width == 0 || img.height == 0 {
        return RgbaImage {
            width: 1,
            height: 1,
            pixels: vec![0, 0, 0, 0],
        };
    }

    let scale_w = f64::from(max_w) / f64::from(img.width);
    let scale_h = f64::from(max_h) / f64::from(img.height);
    let scale = scale_w.min(scale_h);
    let dst_w = ((f64::from(img.width) * scale).round() as u32).clamp(1, max_w);
    let dst_h = ((f64::from(img.height) * scale).round() as u32).clamp(1, max_h);

    let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    for dy in 0..dst_h {
        let sy = ((u64::from(dy) * u64::from(img.height)) / u64::from(dst_h)) as usize;
        for dx in 0..dst_w {
            let sx = ((u64::from(dx) * u64::from(img.width)) / u64::from(dst_w)) as usize;
            let s_idx = (sy * (img.width as usize) + sx) * 4;
            let d_idx = ((dy as usize) * (dst_w as usize) + (dx as usize)) * 4;
            out[d_idx..d_idx + 4].copy_from_slice(&img.pixels[s_idx..s_idx + 4]);
        }
    }

    RgbaImage {
        width: dst_w,
        height: dst_h,
        pixels: out,
    }
}

/// Encodes an [`RgbaImage`] as a Sixel DCS sequence with transparent background (`P2=1`).
pub fn encode_sixel(img: &RgbaImage) -> String {
    let w = img.width as usize;
    let h = img.height as usize;

    // Quantize to 6x6x6 RGB cube (216 colors max, 0..215) so every icon stays <= 216 palette entries.
    let mut palette_map: HashMap<[u8; 3], usize> = HashMap::new();
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut indexed: Vec<Option<usize>> = Vec::with_capacity(w * h);

    for px in img.pixels.as_chunks::<4>().0 {
        if px[3] < 128 {
            indexed.push(None);
            continue;
        }
        let q = [
            ((u16::from(px[0]) * 5 + 127) / 255) as u8 * 51,
            ((u16::from(px[1]) * 5 + 127) / 255) as u8 * 51,
            ((u16::from(px[2]) * 5 + 127) / 255) as u8 * 51,
        ];
        let color_idx = if let Some(&id) = palette_map.get(&q) {
            id
        } else {
            let id = palette.len() + 1; // 1-based palette index
            palette.push(q);
            palette_map.insert(q, id);
            id
        };
        indexed.push(Some(color_idx));
    }

    let mut out = String::with_capacity(w * h);
    let _ = write!(out, "\x1bP0;1;0q\"1;1;{w};{h}");

    for (i, rgb) in palette.iter().enumerate() {
        let r = (u16::from(rgb[0]) * 100) / 255;
        let g = (u16::from(rgb[1]) * 100) / 255;
        let b = (u16::from(rgb[2]) * 100) / 255;
        let _ = write!(out, "#{};2;{r};{g};{b}", i + 1);
    }

    let mut band_colors: Vec<usize> = Vec::new();
    let mut row_bits: Vec<u8> = vec![0; w];

    for band_y in (0..h).step_by(6) {
        band_colors.clear();
        for dy in 0..6 {
            let y = band_y + dy;
            if y >= h {
                break;
            }
            for x in 0..w {
                if let Some(c) = indexed[y * w + x] {
                    if !band_colors.contains(&c) {
                        band_colors.push(c);
                    }
                }
            }
        }

        for (ci, &color_id) in band_colors.iter().enumerate() {
            if ci > 0 {
                out.push('$');
            }
            let _ = write!(out, "#{color_id}");

            row_bits.fill(0);
            for dy in 0..6 {
                let y = band_y + dy;
                if y >= h {
                    break;
                }
                let bit = 1u8 << dy;
                for x in 0..w {
                    if indexed[y * w + x] == Some(color_id) {
                        row_bits[x] |= bit;
                    }
                }
            }

            let mut x = 0usize;
            while x < w {
                let ch = (row_bits[x] + 63) as char;
                let mut run = 1usize;
                while x + run < w && row_bits[x + run] == row_bits[x] {
                    run += 1;
                }
                if run >= 4 {
                    let _ = write!(out, "!{run}{ch}");
                } else {
                    for _ in 0..run {
                        out.push(ch);
                    }
                }
                x += run;
            }
        }

        if band_y + 6 < h {
            out.push('-');
        }
    }

    out.push_str("\x1b\\");
    out
}

/// Manages Sixel image decoding, resizing, caching, and clearing on `foot`.
pub struct SixelRenderer {
    enabled: bool,
    passthrough: bool,
    cache: HashMap<(PathBuf, u32, u32), String>,
    prev_placements: Vec<IconPlacement>,
}

impl SixelRenderer {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            passthrough: in_tmux(),
            cache: HashMap::new(),
            prev_placements: Vec::new(),
        }
    }

    /// Erases any previously rendered Sixel rects on the terminal before `ratatui` redraws.
    pub fn clear_previous<W: Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        if !self.enabled || self.prev_placements.is_empty() {
            return Ok(());
        }
        for placement in self.prev_placements.drain(..) {
            clear_rect_spaces(writer, placement.area)?;
        }
        writer.flush()
    }

    /// Renders all Sixel icons for the current frame into their target terminal cell rects.
    pub fn draw<W: Write>(
        &mut self,
        writer: &mut W,
        should_render_icons: bool,
        placements: &[IconPlacement],
        cell_px: (u16, u16),
    ) -> std::io::Result<()> {
        if !self.enabled || !should_render_icons {
            return Ok(());
        }

        let (cell_w, cell_h) = cell_px;
        for placement in placements {
            let Some(path) = placement.path.as_ref() else {
                continue;
            };
            if placement.area.width == 0 || placement.area.height == 0 {
                continue;
            }

            let box_w = u32::from(placement.area.width) * u32::from(cell_w);
            let box_h = u32::from(placement.area.height) * u32::from(cell_h);
            let key = (path.clone(), box_w, box_h);

            if !self.cache.contains_key(&key) {
                let Ok(bytes) = std::fs::read(path) else {
                    continue;
                };
                let Some(decoded) = decode_png_rgba(&bytes) else {
                    continue;
                };
                let fitted = resize_rgba_fit(&decoded, box_w, box_h);
                let mut sixel = encode_sixel(&fitted);
                if self.passthrough {
                    sixel = String::from_utf8(wrap_tmux_passthrough(sixel.as_bytes()))
                        .unwrap_or(sixel);
                }
                self.cache.insert(key.clone(), sixel);
            }

            if let Some(sixel_seq) = self.cache.get(&key) {
                let row = placement.area.y + 1;
                let col = placement.area.x + 1;
                write!(writer, "\x1b[{row};{col}H{sixel_seq}")?;
                self.prev_placements.push(placement.clone());
            }
        }

        writer.flush()
    }
}

fn clear_rect_spaces<W: Write>(writer: &mut W, area: Rect) -> std::io::Result<()> {
    if area.width == 0 || area.height == 0 {
        return Ok(());
    }
    let spaces = " ".repeat(usize::from(area.width));
    for dy in 0..area.height {
        let row = area.y + dy + 1;
        let col = area.x + 1;
        write!(writer, "\x1b[{row};{col}H{spaces}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;

    fn make_test_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            out.extend_from_slice(tag);
            out.extend_from_slice(payload);
            out.extend_from_slice(&[0, 0, 0, 0]); // CRC ignored by decoder
            out
        }

        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA

        let mut raw = Vec::new();
        for y in 0..height as usize {
            raw.push(0); // filter 0
            let row_start = y * (width as usize) * 4;
            raw.extend_from_slice(&rgba[row_start..row_start + (width as usize) * 4]);
        }
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&raw).unwrap();
        let idat_payload = encoder.finish().unwrap();

        let mut png = Vec::from(*PNG_SIGNATURE);
        png.extend_from_slice(&chunk(b"IHDR", &ihdr));
        png.extend_from_slice(&chunk(b"IDAT", &idat_payload));
        png.extend_from_slice(&chunk(b"IEND", &[]));
        png
    }

    #[test]
    fn detects_foot_from_term_or_term_program() {
        assert!(detect_foot_env(Some("foot"), None));
        assert!(detect_foot_env(Some("foot-extra"), None));
        assert!(detect_foot_env(Some("xterm-256color"), Some("foot")));
        assert!(!detect_foot_env(Some("xterm-256color"), Some("Alacritty")));
        assert!(!detect_foot_env(None, None));
        assert_eq!(
            parse_proc_stat_ppid("1234 (cargo run) S 1000 1234 1000 0 -1"),
            Some(1000)
        );
    }

    #[test]
    fn decodes_png_and_encodes_sixel_with_transparent_background() {
        let pixels = [
            255, 0, 0, 255, // opaque red
            0, 0, 0, 0, // transparent
            0, 255, 0, 255, // opaque green
            0, 0, 255, 255, // opaque blue
        ];
        let png = make_test_png(2, 2, &pixels);
        let decoded = decode_png_rgba(&png).expect("decode test PNG");
        assert_eq!(decoded.width, 2);
        assert_eq!(decoded.height, 2);
        assert_eq!(decoded.pixels, pixels);

        let sixel = encode_sixel(&decoded);
        assert!(sixel.starts_with("\x1bP0;1;0q\"1;1;2;2"));
        assert!(sixel.ends_with("\x1b\\"));
    }
}
