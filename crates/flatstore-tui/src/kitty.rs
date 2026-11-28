use std::collections::{HashMap, VecDeque};
use std::io::{self, Write};
use std::path::PathBuf;

use base64::Engine;
use ratatui::layout::Rect;

const CHUNK_SIZE: usize = 4096;
const MAX_CACHED_IMAGES: usize = 256;

/// Target screen box for rendering an icon in `IconGrid`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconPlacement {
    pub path: Option<PathBuf>,
    pub area: Rect,
}

/// Detects whether the current process is running inside Kitty from environment variables.
pub fn detect_kitty() -> bool {
    let kitty_window_id = std::env::var("KITTY_WINDOW_ID").ok();
    let term = std::env::var("TERM").ok();
    let term_program = std::env::var("TERM_PROGRAM").ok();
    detect_kitty_from_env(
        kitty_window_id.as_deref(),
        term.as_deref(),
        term_program.as_deref(),
    )
}

/// Pure helper checking Kitty environment variables.
pub fn detect_kitty_from_env(
    kitty_window_id: Option<&str>,
    term: Option<&str>,
    term_program: Option<&str>,
) -> bool {
    if kitty_window_id.is_some_and(|v| !v.is_empty()) {
        return true;
    }
    if term.is_some_and(|v| v == "xterm-kitty" || v.starts_with("xterm-kitty-")) {
        return true;
    }
    term_program.is_some_and(|v| v.eq_ignore_ascii_case("kitty"))
}

/// Encodes raw PNG bytes into chunked Kitty `a=t,f=100` transmit APC sequences.
pub fn encode_transmit_png(id: u32, png_bytes: &[u8]) -> Vec<u8> {
    let b64 = base64::engine::general_purpose::STANDARD.encode(png_bytes);
    let chunks: Vec<&[u8]> = b64.as_bytes().chunks(CHUNK_SIZE).collect();
    let mut out = Vec::with_capacity(b64.len() + chunks.len() * 32);

    if chunks.is_empty() {
        let _ = write!(out, "\x1b_Ga=t,f=100,t=d,i={id},q=2;\x1b\\");
        return out;
    }

    let last = chunks.len() - 1;
    for (idx, chunk) in chunks.iter().enumerate() {
        if idx == 0 {
            if last == 0 {
                let _ = write!(out, "\x1b_Ga=t,f=100,t=d,i={id},q=2;");
            } else {
                let _ = write!(out, "\x1b_Ga=t,f=100,t=d,i={id},q=2,m=1;");
            }
        } else if idx < last {
            out.extend_from_slice(b"\x1b_Gm=1;");
        } else {
            out.extend_from_slice(b"\x1b_Gm=0;");
        }
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\x1b\\");
    }
    out
}

/// Encodes cursor positioning (0-based `x`/`y` converted to 1-based ANSI) and Kitty `a=p`.
pub fn encode_place_image(id: u32, x: u16, y: u16, cols: u16, rows: u16) -> Vec<u8> {
    let row = y.saturating_add(1);
    let col = x.saturating_add(1);
    format!("\x1b[{row};{col}H\x1b_Ga=p,i={id},p=1,c={cols},r={rows},C=1,q=2\x1b\\").into_bytes()
}

/// Clears all visible Kitty placements while keeping transmitted image data in terminal RAM.
pub fn encode_clear_placements() -> &'static [u8] {
    b"\x1b_Ga=d,d=a,q=2\x1b\\"
}

/// Deletes all visible Kitty placements and frees all transmitted image data from Kitty RAM.
pub fn encode_delete_all() -> &'static [u8] {
    b"\x1b_Ga=d,d=A,q=2\x1b\\"
}

fn encode_delete_id(id: u32) -> Vec<u8> {
    format!("\x1b_Ga=d,d=i,i={id},q=2\x1b\\").into_bytes()
}

/// Manages Kitty PNG image transmission, LRU eviction, and screen placement updates.
pub struct KittyRenderer {
    supported: bool,
    next_id: u32,
    cache: HashMap<PathBuf, u32>,
    order: VecDeque<PathBuf>,
    has_placements: bool,
}

impl KittyRenderer {
    pub fn new(supported: bool) -> Self {
        Self {
            supported,
            next_id: 1,
            cache: HashMap::new(),
            order: VecDeque::new(),
            has_placements: false,
        }
    }

    pub fn sync<W: Write>(
        &mut self,
        writer: &mut W,
        should_render_icons: bool,
        placements: &[IconPlacement],
    ) -> io::Result<()> {
        if !self.supported {
            return Ok(());
        }

        if self.has_placements {
            writer.write_all(encode_clear_placements())?;
            self.has_placements = false;
        }

        if !should_render_icons {
            writer.flush()?;
            return Ok(());
        }

        for placement in placements {
            if placement.area.width == 0 || placement.area.height == 0 {
                continue;
            }
            let Some(path) = placement.path.as_ref() else {
                continue;
            };
            let Some(id) = self.ensure_transmitted(writer, path)? else {
                continue;
            };
            writer.write_all(&encode_place_image(
                id,
                placement.area.x,
                placement.area.y,
                placement.area.width,
                placement.area.height,
            ))?;
            self.has_placements = true;
        }

        writer.flush()
    }

    fn ensure_transmitted<W: Write>(
        &mut self,
        writer: &mut W,
        path: &PathBuf,
    ) -> io::Result<Option<u32>> {
        if let Some(&id) = self.cache.get(path) {
            return Ok(Some(id));
        }
        let Ok(bytes) = std::fs::read(path) else {
            return Ok(None);
        };
        if bytes.is_empty() {
            return Ok(None);
        }

        if self.cache.len() >= MAX_CACHED_IMAGES {
            if let Some(evicted) = self.order.pop_front() {
                if let Some(old_id) = self.cache.remove(&evicted) {
                    writer.write_all(&encode_delete_id(old_id))?;
                }
            }
        }

        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        writer.write_all(&encode_transmit_png(id, &bytes))?;
        self.cache.insert(path.clone(), id);
        self.order.push_back(path.clone());
        Ok(Some(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;

    #[test]
    fn detects_kitty_from_env_vars_only() {
        assert!(detect_kitty_from_env(Some("1"), Some("xterm-256color"), None));
        assert!(detect_kitty_from_env(None, Some("xterm-kitty"), None));
        assert!(detect_kitty_from_env(None, Some("xterm-kitty-direct"), None));
        assert!(detect_kitty_from_env(
            None,
            Some("xterm-256color"),
            Some("kitty")
        ));
        assert!(!detect_kitty_from_env(
            Some(""),
            Some("xterm-256color"),
            Some("Alacritty")
        ));
        assert!(!detect_kitty_from_env(None, Some("wezterm"), None));
    }

    #[test]
    fn encodes_chunked_png_transmit_and_placement_sequences() {
        let large_png = vec![0x89u8; 5000];
        let transmitted = String::from_utf8(encode_transmit_png(42, &large_png)).unwrap();
        assert!(transmitted.starts_with("\x1b_Ga=t,f=100,t=d,i=42,q=2,m=1;"));
        assert!(transmitted.contains("\x1b\\\x1b_Gm=0;"));
        assert!(transmitted.ends_with("\x1b\\"));

        let placed = String::from_utf8(encode_place_image(42, 4, 2, 10, 3)).unwrap();
        assert_eq!(placed, "\x1b[3;5H\x1b_Ga=p,i=42,p=1,c=10,r=3,C=1,q=2\x1b\\");
        assert_eq!(
            String::from_utf8(encode_clear_placements().to_vec()).unwrap(),
            "\x1b_Ga=d,d=a,q=2\x1b\\"
        );
        assert_eq!(
            String::from_utf8(encode_delete_all().to_vec()).unwrap(),
            "\x1b_Ga=d,d=A,q=2\x1b\\"
        );
    }

    #[test]
    fn kitty_renderer_caches_transmitted_pngs_and_clears_when_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let icon = tmp.path().join("app.png");
        std::fs::write(&icon, b"\x89PNG\r\n\x1a\nfake").unwrap();

        let mut renderer = KittyRenderer::new(true);
        let placements = vec![IconPlacement {
            path: Some(icon.clone()),
            area: Rect::new(2, 4, 8, 3),
        }];

        let mut out1 = Vec::new();
        renderer.sync(&mut out1, true, &placements).unwrap();
        let s1 = String::from_utf8(out1).unwrap();
        assert!(s1.contains("a=t,f=100"));
        assert!(s1.contains("a=p,i=1"));

        // Second sync with same icon must reuse cached id (no second a=t transmit)
        let mut out2 = Vec::new();
        renderer.sync(&mut out2, true, &placements).unwrap();
        let s2 = String::from_utf8(out2).unwrap();
        assert!(s2.contains("a=d,d=a,q=2"));
        assert!(!s2.contains("a=t,f=100"));
        assert!(s2.contains("a=p,i=1"));

        // Leaving IconGrid clears placements and stops emitting new ones
        let mut out3 = Vec::new();
        renderer.sync(&mut out3, false, &[]).unwrap();
        let s3 = String::from_utf8(out3).unwrap();
        assert_eq!(s3, "\x1b_Ga=d,d=a,q=2\x1b\\");
    }
}
