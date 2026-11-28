# Flat Store — Kitty Icon Grid & Multi-View Modes Plan

**Goal:** Add selectable browse view modes (`List`, `CardGrid`, and Kitty-only `IconGrid`), auto-detect Kitty terminals, and render AppStream PNG icons inside grid tiles via Kitty Graphics Protocol (`f=100`).

**Spec:** [2026-11-28-flatstore-kitty-view-modes-design.md](file:///home/whilnew/code/projects/fstore/docs/superpowers/specs/2026-11-28-flatstore-kitty-view-modes-design.md)

## Tasks

- **Task 1:** Add `icons_dir: Option<PathBuf>` & `AppEntry::resolve_icon_path()` (`flatstore-core`: `model.rs`, `appstream.rs`, `catalog.rs`, plus test fixture updates).
- **Task 2:** Add `base64` dependency and implement Kitty detection + protocol encoder/cache (`crates/flatstore-tui/src/kitty.rs`, `terminal.rs`).
- **Task 3:** Implement `ViewMode` (`List`, `CardGrid`, `IconGrid`), Kitty-gated `available_view_modes()`, `v` display menu popup, and 4-way grid navigation in `TuiApp` (`crates/flatstore-tui/src/app.rs`).
- **Task 4:** Implement `CardGrid`, `IconGrid`, `View Menu` popup rendering (`ui.rs`) and `KittyRenderer` sync in `lib.rs`, plus full tests, clippy, and simulated-Kitty PTY verification.
