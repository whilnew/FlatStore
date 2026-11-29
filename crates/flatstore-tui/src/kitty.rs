use std::collections::{HashMap, VecDeque};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::Command;

use base64::Engine;
use ratatui::layout::Rect;

const CHUNK_SIZE: usize = 4096;
const MAX_CACHED_IMAGES: usize = 250;
const DIACRITICS: [char; 6] = [
    '\u{0305}', '\u{030D}', '\u{030E}', '\u{0310}', '\u{0312}', '\u{033D}',
];

/// Rendering transport mode for Kitty PNG icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KittyMode {
    Disabled,
    Direct,
    TmuxPassthrough,
}

/// Target screen box for rendering an icon in `IconGrid`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconPlacement {
    pub path: Option<PathBuf>,
    pub area: Rect,
}

/// Detects whether the current process is running inside Kitty via `KITTY_WINDOW_ID`.
pub fn detect_kitty() -> bool {
    let kitty_window_id = std::env::var("KITTY_WINDOW_ID").ok();
    detect_kitty_window_id(kitty_window_id.as_deref())
}

/// Pure helper checking non-empty `KITTY_WINDOW_ID`.
pub fn detect_kitty_window_id(kitty_window_id: Option<&str>) -> bool {
    kitty_window_id.is_some_and(|v| !v.is_empty())
}

/// Returns `true` when running inside a `tmux` session.
pub fn in_tmux() -> bool {
    std::env::var_os("TMUX").is_some_and(|v| !v.is_empty())
}

pub fn tmux_pane_target_args(tmux_pane: Option<&str>) -> Vec<&str> {
    match tmux_pane.filter(|p| !p.is_empty()) {
        Some(pane) => vec!["-t", pane],
        None => Vec::new(),
    }
}

pub fn is_passthrough_enabled(output: &str) -> bool {
    matches!(output.trim(), "on" | "all")
}

/// Checks whether `tmux` has `allow-passthrough` set to `on` or `all` for the current pane.
pub fn check_tmux_passthrough() -> bool {
    let pane = std::env::var("TMUX_PANE").ok();
    let mut cmd = Command::new("tmux");
    cmd.args(["show", "-Apv"]);
    cmd.args(tmux_pane_target_args(pane.as_deref()));
    cmd.arg("allow-passthrough");
    let Ok(out) = cmd.output() else {
        return false;
    };
    out.status.success() && is_passthrough_enabled(&String::from_utf8_lossy(&out.stdout))
}

fn enable_tmux_pane_passthrough() -> bool {
    let pane = std::env::var("TMUX_PANE").ok();
    let mut cmd = Command::new("tmux");
    cmd.args(["set", "-p"]);
    cmd.args(tmux_pane_target_args(pane.as_deref()));
    cmd.args(["allow-passthrough", "on"]);
    cmd.output().is_ok_and(|o| o.status.success())
}

/// Determines the active [`KittyMode`] and an optional environment guidance warning.
pub fn detect_kitty_mode() -> (KittyMode, Option<String>) {
    if !detect_kitty() {
        return (KittyMode::Disabled, None);
    }
    if in_tmux() {
        if check_tmux_passthrough() || enable_tmux_pane_passthrough() {
            (KittyMode::TmuxPassthrough, None)
        } else {
            (
                KittyMode::Disabled,
                Some(
                    "Inside tmux and failed to enable pane allow-passthrough — run: tmux set -g allow-passthrough on"
                        .to_string(),
                ),
            )
        }
    } else {
        (KittyMode::Direct, None)
    }
}

/// Detects terminal image support in priority order: Kitty -> Foot (Sixel) -> None.
pub fn detect_terminal_graphics() -> (crate::sixel::TerminalGraphics, KittyMode, Option<String>) {
    if detect_kitty() {
        let (mode, warn) = detect_kitty_mode();
        let gfx = if mode == KittyMode::Disabled {
            crate::sixel::TerminalGraphics::None
        } else {
            crate::sixel::TerminalGraphics::Kitty
        };
        return (gfx, mode, warn);
    }
    if crate::sixel::detect_foot() {
        if in_tmux() && !(check_tmux_passthrough() || enable_tmux_pane_passthrough()) {
            return (
                crate::sixel::TerminalGraphics::None,
                KittyMode::Disabled,
                Some(
                    "Inside tmux on foot and failed to enable pane allow-passthrough — run: tmux set -g allow-passthrough on"
                        .to_string(),
                ),
            );
        }
        return (
            crate::sixel::TerminalGraphics::Foot,
            KittyMode::Disabled,
            None,
        );
    }
    (
        crate::sixel::TerminalGraphics::None,
        KittyMode::Disabled,
        None,
    )
}

/// Wraps an escape sequence inside `tmux` DCS passthrough (`\x1bPtmux;...\x1b\\`).
pub fn wrap_tmux_passthrough(seq: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(seq.len() + 16);
    out.extend_from_slice(b"\x1bPtmux;");
    for &b in seq {
        if b == 0x1b {
            out.push(0x1b);
        }
        out.push(b);
    }
    out.extend_from_slice(b"\x1b\\");
    out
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

/// Encodes a virtual placement (`U=1`) used with Kitty Unicode Placeholders.
pub fn encode_virtual_place(id: u32, cols: u16, rows: u16) -> Vec<u8> {
    format!("\x1b_Ga=p,i={id},p=1,U=1,c={cols},r={rows},q=2\x1b\\").into_bytes()
}

/// Builds a Kitty Unicode Placeholder symbol (`U+10EEEE` + row/col diacritics) for `(row, col)`.
pub fn placeholder_symbol(row: usize, col: usize) -> Option<String> {
    let r = *DIACRITICS.get(row)?;
    let c = *DIACRITICS.get(col)?;
    let mut s = String::with_capacity(8);
    s.push('\u{10EEEE}');
    s.push(r);
    s.push(c);
    Some(s)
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
    mode: KittyMode,
    next_id: u8,
    cache: HashMap<PathBuf, u8>,
    order: VecDeque<PathBuf>,
    has_placements: bool,
}

impl KittyRenderer {
    #[cfg(test)]
    pub fn new(supported: bool) -> Self {
        Self::new_with_mode(if supported {
            KittyMode::Direct
        } else {
            KittyMode::Disabled
        })
    }

    pub fn new_with_mode(mode: KittyMode) -> Self {
        Self {
            mode,
            next_id: 1,
            cache: HashMap::new(),
            order: VecDeque::new(),
            has_placements: false,
        }
    }

    pub fn placeholder_ids(&self) -> &HashMap<PathBuf, u8> {
        &self.cache
    }

    /// Synchronizes Kitty graphics output for the frame.
    ///
    /// Returns `Ok(true)` in [`KittyMode::TmuxPassthrough`] if any new placeholder IDs were
    /// allocated and require an immediate UI redraw to populate their `U+10EEEE` cells.
    pub fn sync<W: Write>(
        &mut self,
        writer: &mut W,
        should_render_icons: bool,
        placements: &[IconPlacement],
    ) -> io::Result<bool> {
        match self.mode {
            KittyMode::Disabled => Ok(false),
            KittyMode::Direct => self.sync_direct(writer, should_render_icons, placements),
            KittyMode::TmuxPassthrough => {
                self.sync_tmux(writer, should_render_icons, placements)
            }
        }
    }

    fn sync_direct<W: Write>(
        &mut self,
        writer: &mut W,
        should_render_icons: bool,
        placements: &[IconPlacement],
    ) -> io::Result<bool> {
        if self.has_placements {
            writer.write_all(encode_clear_placements())?;
            self.has_placements = false;
        }

        if !should_render_icons {
            writer.flush()?;
            return Ok(false);
        }

        for placement in placements {
            if placement.area.width == 0 || placement.area.height == 0 {
                continue;
            }
            let Some(path) = placement.path.as_ref() else {
                continue;
            };
            let Some((id, _)) = self.ensure_transmitted(writer, path, false)? else {
                continue;
            };
            writer.write_all(&encode_place_image(
                u32::from(id),
                placement.area.x,
                placement.area.y,
                placement.area.width,
                placement.area.height,
            ))?;
            self.has_placements = true;
        }

        writer.flush()?;
        Ok(false)
    }

    fn sync_tmux<W: Write>(
        &mut self,
        writer: &mut W,
        should_render_icons: bool,
        placements: &[IconPlacement],
    ) -> io::Result<bool> {
        if !should_render_icons {
            return Ok(false);
        }

        let mut newly_allocated = false;
        for placement in placements {
            if placement.area.width == 0 || placement.area.height == 0 {
                continue;
            }
            let Some(path) = placement.path.as_ref() else {
                continue;
            };
            if let Some((id, is_new)) = self.ensure_transmitted(writer, path, true)? {
                if is_new {
                    let vp = encode_virtual_place(
                        u32::from(id),
                        placement.area.width,
                        placement.area.height,
                    );
                    writer.write_all(&wrap_tmux_passthrough(&vp))?;
                    newly_allocated = true;
                }
            }
        }

        if newly_allocated {
            writer.flush()?;
        }
        Ok(newly_allocated)
    }

    fn write_cmd<W: Write>(writer: &mut W, cmd: &[u8], wrap_tmux: bool) -> io::Result<()> {
        if wrap_tmux {
            writer.write_all(&wrap_tmux_passthrough(cmd))
        } else {
            writer.write_all(cmd)
        }
    }

    fn ensure_transmitted<W: Write>(
        &mut self,
        writer: &mut W,
        path: &PathBuf,
        wrap_tmux: bool,
    ) -> io::Result<Option<(u8, bool)>> {
        if let Some(&id) = self.cache.get(path) {
            return Ok(Some((id, false)));
        }
        let Ok(bytes) = std::fs::read(path) else {
            return Ok(None);
        };
        if bytes.is_empty() {
            return Ok(None);
        }

        let id = if self.cache.len() >= MAX_CACHED_IMAGES {
            if let Some(evicted) = self.order.pop_front() {
                if let Some(old_id) = self.cache.remove(&evicted) {
                    Self::write_cmd(writer, &encode_delete_id(u32::from(old_id)), wrap_tmux)?;
                    old_id
                } else {
                    self.alloc_next_id()
                }
            } else {
                self.alloc_next_id()
            }
        } else {
            self.alloc_next_id()
        };

        Self::write_cmd(writer, &encode_transmit_png(u32::from(id), &bytes), wrap_tmux)?;
        self.cache.insert(path.clone(), id);
        self.order.push_back(path.clone());
        Ok(Some((id, true)))
    }

    fn alloc_next_id(&mut self) -> u8 {
        let id = self.next_id;
        self.next_id = if self.next_id >= MAX_CACHED_IMAGES as u8 {
            1
        } else {
            self.next_id + 1
        };
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;

    #[test]
    fn detects_kitty_solely_from_kitty_window_id() {
        assert!(detect_kitty_window_id(Some("1")));
        assert!(detect_kitty_window_id(Some("42")));
        assert!(!detect_kitty_window_id(None));
        assert!(!detect_kitty_window_id(Some("")));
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

    #[test]
    fn wraps_apc_for_tmux_passthrough_and_builds_placeholder_symbols() {
        let wrapped = wrap_tmux_passthrough(b"\x1b_Ga=d,d=A,q=2\x1b\\");
        assert_eq!(
            wrapped,
            b"\x1bPtmux;\x1b\x1b_Ga=d,d=A,q=2\x1b\x1b\\\x1b\\"
        );

        let vplace = String::from_utf8(encode_virtual_place(7, 6, 3)).unwrap();
        assert_eq!(vplace, "\x1b_Ga=p,i=7,p=1,U=1,c=6,r=3,q=2\x1b\\");

        assert_eq!(
            placeholder_symbol(0, 0).as_deref(),
            Some("\u{10EEEE}\u{0305}\u{0305}")
        );
        assert_eq!(
            placeholder_symbol(2, 5).as_deref(),
            Some("\u{10EEEE}\u{030E}\u{033D}")
        );
        assert_eq!(placeholder_symbol(6, 0), None);
    }

    #[test]
    fn kitty_renderer_tmux_mode_transmits_wrapped_png_and_returns_u8_ids() {
        let tmp = tempfile::tempdir().unwrap();
        let icon = tmp.path().join("app.png");
        std::fs::write(&icon, b"\x89PNG\r\n\x1a\nfake").unwrap();

        let mut renderer = KittyRenderer::new_with_mode(KittyMode::TmuxPassthrough);
        let placements = vec![IconPlacement {
            path: Some(icon.clone()),
            area: Rect::new(2, 4, 6, 3),
        }];

        let mut out = Vec::new();
        let transmitted = renderer.sync(&mut out, true, &placements).unwrap();
        assert!(transmitted);
        let s = String::from_utf8(out).unwrap();
        assert!(s.contains("\x1bPtmux;\x1b\x1b_Ga=t,f=100"));
        assert!(s.contains("U=1,c=6,r=3"));
        assert_eq!(renderer.placeholder_ids().get(&icon), Some(&1u8));

        // Second sync does not re-transmit or report new IDs
        let mut out2 = Vec::new();
        let transmitted2 = renderer.sync(&mut out2, true, &placements).unwrap();
        assert!(!transmitted2);
        assert!(out2.is_empty());
    }

    #[test]
    fn builds_tmux_pane_args_and_parses_passthrough_values() {
        assert_eq!(tmux_pane_target_args(Some("%3")), vec!["-t", "%3"]);
        assert!(tmux_pane_target_args(None).is_empty());
        assert!(tmux_pane_target_args(Some("")).is_empty());

        assert!(is_passthrough_enabled("on\n"));
        assert!(is_passthrough_enabled("all\n"));
        assert!(!is_passthrough_enabled("off\n"));
        assert!(!is_passthrough_enabled(""));
    }
}
