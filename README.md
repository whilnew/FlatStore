<p align="center">
  <img src="media/icon.png" width="128" alt="FlatStore Icon" />
</p>

<h1 align="center">FlatStore (<code>flatstore</code>)</h1>

<p align="center">
  A lightweight, fast Flatpak application store &amp; permission manager written in Rust.
</p>

<p align="center">
  <strong>Version:</strong> <code>v0.0.1a</code> · <strong>Status:</strong> Still in development · <strong>License:</strong> GNU GPL v2 (or later) · <strong>Author:</strong> Whilnew
</p>

---

## Overview

**FlatStore** (`flatstore`) combines local AppStream discovery, Flathub popularity ranking, non-blocking Flatpak lifecycle management, and Flatseal-compatible 3-state permission overrides into a snappy Terminal UI (with native Kitty PNG icon rendering, including inside `tmux`).

### Key Features

* **Fast Local Catalog & Popularity Ranking:**
  * Streams local AppStream XML / gzip catalogs across `--system` and `--user` remotes without blocking startup.
  * Ranks applications by Flathub monthly downloads (cached locally) and verification status (`Verified`).
  * Displays download and installed sizes right inside the application detail view.
* **Adaptive Display Modes (`v`):**
  * **Icon Grid (Kitty):** Displays crisp cached PNG app icons via the Kitty graphics protocol (both direct and `tmux` Unicode placeholders).
  * **Card Grid:** Periodic-table-style responsive cards that fit any terminal size cleanly.
  * **List:** Compact single-row overview with summary, remote, scope, version, and install counts.
* **Global Navigation Sidebar (`m` / `M`):**
  * Toggleable from any screen to jump between **Home**, **Installed**, **Updates**, **Clean Unused**, and **Categories** (`AudioVideo`, `Development`, `Education`, `Game`, `Graphics`, `Network`, `Office`, `Science`, `System`, `Utility`).
* **Non-Blocking Install & Update Queue (`i` / `I`):**
  * Runs Flatpak installs and per-app/runtime updates sequentially in a dedicated background thread (`flatstore-ops`) so browsing and inspecting permissions never stall.
  * Centered **Install & Task Queue** modal showing active (`Installing`) and pending (`Queue`) cards with app icons, progress bars, `j`/`k` selection, and graceful cancellation (`Cancel (Enter)` on Detail or `x` in Queue) via `SIGINT` without `sudo`.
  * Uninstalls and unused-runtime cleanup run cleanly in the background after confirmation.
* **Built-in Lossless Permission Overrides (`o` on Detail):**
  * Flatseal-compatible 3-state switches (`Default` / `Allow` / `Deny`) for Network & IPC, Display & Audio, Hardware, and Filesystems.
  * Atomically updates `~/.local/share/flatpak/overrides/<AppID>`, handles `:ro`/`:rw`/`:create` suffixes cleanly, removes empty override files automatically, and preserves all custom Flatseal sections/keys verbatim.

---

## Keybindings

| Context | Key | Action |
| :--- | :--- | :--- |
| **Global** | `m` / `M` | Toggle Left Sidebar (`Home`, `Installed`, `Updates`, `Clean Unused`, `Categories`) |
| **Global** | `i` / `I` | Toggle `Install & Task Queue` modal |
| **Browse** | `/` or `Ctrl+F` | Focus search bar |
| **Browse** | `v` | Switch display mode (`Icon Grid`, `Card Grid`, `List`) |
| **Browse** | `Tab` | Toggle `All` / `Installed` filter |
| **Browse** | `h`/`j`/`k`/`l` / Arrows | Navigate list or grid (`g`/`G` top/bottom, `PgUp`/`PgDn` page) |
| **Browse** | `Enter` | Open Application Details |
| **Browse** | `r` / `q` | Refresh catalog / Quit |
| **Detail** | `Enter` | `Install (Enter)`, `Cancel (Enter)`, or `Uninstall (Enter)` |
| **Detail** | `o` | Open 3-state `Permissions & Overrides` editor |
| **Queue Modal** | `j`/`k`/`g`/`G`, `x`, `c` | Select card, cancel task (`x`), clear finished (`c`) |

---

## Building & Running

### Requirements

* Rust toolchain (`rustc` + `cargo`, edition `2021`)
* `flatpak` CLI installed on the system
* *(Optional)* Kitty terminal (with `allow-passthrough on` if running inside `tmux`) for PNG app icons

### Build & Run

```bash
cargo build --release
cargo run --release
```

Or run the compiled binary directly:

```bash
./target/release/flatstore
```

### Arch Linux (`PKGBUILD`)

```bash
git clone https://github.com/whilnew/flatstore.git
cd flatstore/packaging/flatstore-git
makepkg -si
```

---

## Roadmap

* [x] **Phase 1 — Core Discovery & TUI:** Local AppStream XML/gzip parsing, Flathub popularity sorting, `List` / `Card Grid` / Kitty `Icon Grid` (direct & `tmux`), and Application Details.
* [x] **Phase 2 — Lifecycle & Permission Manager (TUI):** Global Sidebar (`m`), sequential Install & Update Queue (`i`) with safe cancellation, `Updates`, `Clean Unused`, app sizes, and lossless 3-state permission overrides (`o`).
* [ ] **Phase 3 — Native GUI (`eframe` / `egui`):** Lightweight desktop interface sharing `flatstore-core` alongside the existing TUI.

---

## Workspace Architecture

| Crate | Purpose |
| :--- | :--- |
| `crates/flatstore-core` | AppStream parser, Flathub popularity cache, `flatpak` CLI integration, lossless INI overrides, and dual-thread async worker (`flatstore-worker` + `flatstore-ops`) |
| `crates/flatstore-tui` | `ratatui` + `crossterm` Terminal UI, Kitty direct/`tmux` renderer, Sidebar, Task Queue modal, and Overrides editor |
| `crates/flatstore-gui` | Planned `eframe`/`egui` graphical frontend (Phase 3) |
| `crates/flatstore` | Unified CLI entry point (`flatstore`) |

---

## Copyright & License

`FlatStore` (`flatstore`)  
Copyright (C) Whilnew

This program is free software; you can redistribute it and/or modify it under the terms of the **GNU General Public License** as published by the Free Software Foundation; either version 2 of the License, or (at your option) any later version. See the [LICENSE](LICENSE) file for the full license text.
