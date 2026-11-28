# Flat Store (`flatstore`) — Phase 2 Implementation Plan

> **For agentic workers:** Follow strict TDD (`RED -> GREEN -> REFACTOR`) for every task. Run `cargo test --workspace --offline` and `cargo clippy --workspace --all-targets --offline -- -D warnings` after every change. Keep `bypass_sandbox` off for all offline Cargo commands.

**Goal:** Turn `flatstore` into a complete Flatpak app & permission manager on TUI + Core with a global Left Sidebar (`m`/`M`), global centered Install & Task Queue modal (`i`/`I`) featuring Kitty PNG icons and full-width progress cards, non-blocking dual-thread worker (`flatstore-worker` + `flatstore-ops`), lifecycle ops (`Install`, `Uninstall`, `UpdateAll`, `CleanUnused`), and safe 3-state lossless Overrides (`o`).

**Architecture:**
- `flatstore-core`: adds `overrides.rs` (3-state `:ro`/`:rw`/`:create` lossless INI parser/writer + atomic save), extends `model.rs` (`PendingUpdate`, `UnusedRef`, `LifecycleOp`, `OverrideSwitch`, `OverrideState`, `OverrideChange`), extends `search.rs` (`filter_apps_with_category`), extends `flatpak_cli.rs` (`list_updates`, `preview_unused`, `run_lifecycle_op` with real-time `\r`/`\n` progress streaming), and splits `WorkerHandle` in `worker.rs` into a fast-query thread (`flatstore-worker`) and a sequential execution thread (`flatstore-ops`).
- `flatstore-tui`: adds `SidebarSection` + global `m`/`M` sidebar (`Home`, `Installed`, `Updates`, `CleanUnused`, `Categories`), `View::Updates` / `View::CleanUnused` screens with `Enter` confirm action buttons, `TaskQueueItem` queue state + global `i`/`I` centered `Install & Task Queue` modal with `Installing` & `Queue` full-width vertical cards (adaptive left `6×3` Kitty icon or flush-left layout when non-Kitty/no icon + full-width progress bar), `ConfirmModal`, and `OverridesModal` (`o` on `Detail`).

**Tech Stack:** Rust (`edition = "2021"`), `ratatui`, `crossterm`, `quick-xml`, `flate2`, `serde`, `serde_json`, `thiserror`, `ureq`, `tempfile` (no new external crate dependencies required).

**Spec Reference:** [2026-11-28-flatstore-phase2-design.md](file:///home/whilnew/code/projects/fstore/docs/superpowers/specs/2026-11-28-flatstore-phase2-design.md)

---

### Global Constraints
1. **Non-blocking dual threads:** `LoadCatalog`, `LoadPermissions`, `CheckUpdates`, `CheckUnused`, and `SaveOverrides` MUST run on `flatstore-worker` so they are never blocked behind a long `flatpak install` / `flatpak update` running sequentially on `flatstore-ops`.
2. **Kitty protocol correctness:** Only use `KITTY_WINDOW_ID` for detection. Inside modals (`QueueModal`, `ViewMenu`, `ConfirmModal`, `OverridesModal`), never leave stale `U+10EEEE` placeholders or background icons behind cleared regions (`frame_info.icon_placements` must contain ONLY visible un-occluded icons, and `QueueModal` card icons take over `should_render_icons = true` cleanly).
3. **Lossless Overrides:** Never drop unknown sections, unknown keys, comments, or custom filesystem paths (`[Session Bus Policy]`, `[Environment]`, custom paths) from `~/.local/share/flatpak/overrides/<AppID>`. Strip all prior token variants (`tok`, `tok:ro`, `tok:rw`, `tok:create`, `!tok`, `!tok:ro`, etc.) before applying a toggle. Delete empty override files when resetting everything to `Default`. Validate `app_id` against path traversal.
4. **Confirm before destructive actions & constrain remotes:** `Uninstall` (`--delete-data` toggle), `UpdateAll`, and `CleanUnused` require confirmation modal. `Install` scope selector only allows scopes configured in `remotes` for `entry.remote`, defaulting to `entry.scope`. On `Install` completion, sync `Detail`'s `AppKey.scope` to the installed scope.

### Review Focus
- Race conditions or dropped events between `flatstore-ops` and `flatstore-worker` shutdown/drop.
- Progress stream deadlocks (`stdout` + `stderr` must be drained concurrently or merged safely without blocking on full OS pipe buffers).
- INI edge cases: `;`-terminated vs non-`;`-terminated values, whitespace, `:ro`/`:rw`/`:create`, trailing `!home` overrides, case sensitivity, empty sections cleanup.
- TUI focus & key routing: `m`/`M` and `i`/`I` must work across `Browse`, `Detail`, `Updates`, `CleanUnused`, yet yield properly when `search_focused == true` or inside sub-modals (`Confirm`, `Overrides`, `ViewMenu`).

---

### File Map
- Modify: `crates/flatstore-core/Cargo.toml` — check if `tempfile` is already `[dev-dependencies]` (keep offline compatible).
- Create: `crates/flatstore-core/src/overrides.rs` — 3-state lossless INI overrides parser/editor/validator/atomic saver + unit tests.
- Modify: `crates/flatstore-core/src/lib.rs` — export `pub mod overrides;` and `CoreError::InvalidInput(String)`.
- Modify: `crates/flatstore-core/src/model.rs` — `PendingUpdate`, `UnusedRef`, `LifecycleOp`, `OverrideGroup`, `OverrideState`, `OverrideSwitch`, `OverrideChange`.
- Modify: `crates/flatstore-core/src/search.rs` — `filter_apps_with_category(apps, query, mode, category)`.
- Modify: `crates/flatstore-core/src/flatpak_cli.rs` — `parse_updates_tsv`, `list_updates`, `parse_unused_preview`, `preview_unused`, `parse_progress_percent`, `run_lifecycle_op`, updated `inspect_permissions` / save integration.
- Modify: `crates/flatstore-core/src/worker.rs` — `CheckUpdates`, `CheckUnused`, `EnqueueOp`, `SaveOverrides`, `UpdatesLoaded`, `UnusedLoaded`, `OpStarted`, `OpProgress`, `OpFinished`, `OverridesSaved`, dual-thread `WorkerHandle` (`flatstore-worker` + `flatstore-ops`).
- Modify: `crates/flatstore-tui/src/app.rs` — `SidebarSection`, `View::{Browse, Detail, Updates, CleanUnused}`, `ConfirmModal`, `OverridesModal`, `TaskQueueItem`, `TaskStatus`, global `m`/`M` & `i`/`I` handlers, `o` overrides modal, queue tracking + post-op Detail scope sync.
- Modify: `crates/flatstore-tui/src/ui.rs` — Left Sidebar (`m`/`M`), `Updates` & `Clean Unused` views, centered `Install & Task Queue` modal (`Installing` + `Queue` full-width vertical cards with left Kitty icon / flush-left fallback + Gauge), `ConfirmModal`, `OverridesModal`, updated footer status summary (`Installing: <name> (<pct>%) · Queue: <n> [i]`).

---

### Task 1: Core Phase 2 Models & Category Search (`flatstore-core`)

**Files:**
- Modify: `crates/flatstore-core/src/model.rs`
- Modify: `crates/flatstore-core/src/search.rs`

- [ ] **Step 1 (RED):** Add unit tests in `crates/flatstore-core/src/model.rs` for `OverrideState::cycle_next()` (`Default -> Allow -> Deny -> Default`) and `LifecycleOp::label()`, and in `crates/flatstore-core/src/search.rs` for `filter_apps_with_category` (filtering by `"Game"` case-insensitively while preserving monthly downloads descending order and combining with query search).
- [ ] **Step 2:** Run `cargo test -p flatstore-core --offline` and verify tests fail to compile (symbols missing).
- [ ] **Step 3 (GREEN):** Implement in `model.rs`:
  - `PendingUpdate { id, name, version, origin, scope }`
  - `UnusedRef { ref_id, name, scope }`
  - `LifecycleOp { Install { app_id, remote, scope }, Uninstall { app_id, scope, delete_data }, UpdateAll, CleanUnused }` with `target_app_id()` & `short_label()` helpers
  - `OverrideGroup { NetworkIpc, DisplayAudio, Hardware, Filesystems }`
  - `OverrideState { Default, Allow, Deny }` with `cycle_next()` / `label()`
  - `OverrideSwitch { key, label, group, base_allowed, state }`
  - `OverrideChange { key: &'static str, state: OverrideState }`
  And implement `filter_apps_with_category(apps: &[AppEntry], query: &str, mode: FilterMode, category: Option<&str>) -> Vec<usize>` in `search.rs`, keeping `filter_apps(...)` delegating with `None`.
- [ ] **Step 4:** Run `cargo test -p flatstore-core --offline` and verify all tests pass. Commit.

---

### Task 2: Safe 3-State Lossless Overrides Parser & Atomic Writer (`overrides.rs`)

**Files:**
- Create: `crates/flatstore-core/src/overrides.rs`
- Modify: `crates/flatstore-core/src/lib.rs`

- [ ] **Step 1 (RED):** Write thorough unit tests in `crates/flatstore-core/src/overrides.rs`:
  1. Path traversal / invalid `app_id` rejection (`../foo`, `a/b`, empty, `.`).
  2. Building switches from base `PermissionSection` (`flatpak info --show-permissions` output with `home:ro`, `xdg-download:create`, `wayland`, `!x11`) combined with existing local override file.
  3. Suffix normalization & preservation: toggling `home` from existing `filesystems=home:ro;/mnt/extra:rw;xdg-documents:create;` to `Deny` strips `home:ro` and sets `!home;`, while preserving `/mnt/extra:rw` and `xdg-documents:create` verbatim!
  4. Toggling `Default -> Allow -> Deny -> Default` clears the override entry; resetting all switches back to `Default` deletes `~/.local/share/flatpak/overrides/<AppID>` if no other sections/keys exist.
  5. Lossless preservation of `[Session Bus Policy]`, `[System Bus Policy]`, `[Environment]`, custom paths, and `# comments` when toggling `[Context]` switches.
  6. Atomic write leaves no stray temp files in `overrides_dir`.
- [ ] **Step 2:** Run `cargo test -p flatstore-core --offline overrides` — expect failure before implementation.
- [ ] **Step 3 (GREEN):** Implement `overrides.rs`:
  - `SWITCH_DEFS`: 13 known switches (`network`, `ipc`, `wayland`, `fallback-x11`, `x11`, `pulseaudio`, `dri`, `all`, `home`, `xdg-download`, `xdg-documents`, `xdg-pictures`, `xdg-videos`) mapped to section `Context` keys (`shared`, `sockets`, `devices`, `filesystems`).
  - `validate_app_id(app_id: &str) -> Result<(), CoreError>`.
  - `build_override_switches(base_sections: &[PermissionSection], override_raw: Option<&str>) -> Vec<OverrideSwitch>`.
  - `apply_override_changes(existing_raw: Option<&str>, changes: &[OverrideChange]) -> Option<String>`.
  - `save_override_changes(overrides_dir: &Path, app_id: &str, changes: &[OverrideChange]) -> Result<Option<PathBuf>, CoreError>` (creates `overrides_dir` if writing, writes sibling temp file + `fs::rename`, removes file if `apply_override_changes` returns `None`).
- [ ] **Step 4:** Run `cargo test -p flatstore-core --offline`, verify pass. Commit.

---

### Task 3: Flatpak Updates, Unused Preview & Streaming Progress (`flatpak_cli.rs`)

**Files:**
- Modify: `crates/flatstore-core/src/flatpak_cli.rs`

- [ ] **Step 1 (RED):** Add unit tests in `flatpak_cli.rs` for:
  1. `parse_updates_tsv`: parses multi-line TSV (`id\tname\tversion\torigin\tinstallation`), handles `user` vs `system`.
  2. `parse_unused_preview`: handles `"Nothing unused to uninstall."` -> `Ok(vec![])`, and parses numbered/tabulated unused refs cleanly while filtering header/footer prompt lines (`"ID"`, `"These runtimes..."`, `"Proceed with these changes..."`, `pinned` lines).
  3. `parse_progress_percent`: extracts `u8` (`0..=100`) from `\r`/`\n` CLI chunks (`"Receiving objects: 42% (10/24)"`, `" 100%  12.4 MB/s"`), returning `None` for non-progress lines.
  4. `save_and_inspect_permissions`: saves override changes in a `tempdir` and re-reads updated `PermissionReport` (`is_installed = false` avoids calling live `flatpak info`).
- [ ] **Step 2:** Run `cargo test -p flatstore-core --offline flatpak_cli` and confirm failure.
- [ ] **Step 3 (GREEN):** Implement `parse_updates_tsv`, `list_updates()`, `parse_unused_preview`, `preview_unused()`, `parse_progress_percent`, `run_lifecycle_op(op, on_progress)` (spawning `LC_ALL=C flatpak ...` with piped `stdout` + `stderr` read on scoped reader threads so `\r` and `\n` chunks stream immediately without blocking), and `save_and_inspect_permissions(...)`.
- [ ] **Step 4:** Run `cargo test -p flatstore-core --offline` and verify pass. Commit.

---

### Task 4: Non-Blocking Dual-Thread Worker (`worker.rs`)

**Files:**
- Modify: `crates/flatstore-core/src/worker.rs`

- [ ] **Step 1 (RED):** Write unit tests in `worker.rs`:
  1. Dual-thread non-blocking test: fake backend blocks inside `run_lifecycle_op` on an `mpsc` barrier while sending `EnqueueOp { task_id: 1, .. }`. Verify that `WorkerCommand::LoadPermissions` still completes and emits `WorkerEvent::PermissionsLoaded` immediately BEFORE releasing the barrier!
  2. Sequential ops queue test: enqueue two ops (`task_id: 1`, `task_id: 2`), verify events arrive strictly in order: `OpStarted(1) -> OpProgress(1, ..) -> OpFinished(1, ok: true) -> OpStarted(2) -> OpFinished(2)`, followed by automatic catalog refresh (`CatalogLoaded`).
  3. `SaveOverrides` & `CheckUpdates` & `CheckUnused` event emission tests.
- [ ] **Step 2:** Run `cargo test -p flatstore-core --offline worker` and verify compilation fails.
- [ ] **Step 3 (GREEN):** Extend `CatalogBackend` (using `Arc<dyn CatalogBackend + Sync>` or separate trait `Clone` / `Arc<B>` wrapper so both `flatstore-worker` and `flatstore-ops` share the backend cleanly without locking UI queries!). Add `WorkerCommand::{CheckUpdates, CheckUnused, EnqueueOp, SaveOverrides}` and `WorkerEvent::{UpdatesLoaded, UnusedLoaded, OpStarted, OpProgress, OpFinished, OverridesSaved}`. Update `SystemBackend` and `WorkerHandle` (`spawn` + clean `shutdown` joining both `flatstore-worker` and `flatstore-ops`).
- [ ] **Step 4:** Run `cargo test --workspace --offline` (make sure existing `flatstore` CLI / `flatstore-tui` callers stay compiling too!) and commit.

---

### Task 5: Global Task Queue State & Centered `Installing` + `Queue` Modal (`flatstore-tui`)

**Files:**
- Modify: `crates/flatstore-tui/src/app.rs`
- Modify: `crates/flatstore-tui/src/ui.rs`
- Modify: `crates/flatstore-tui/src/lib.rs` (only if minor wiring needed)

- [ ] **Step 1 (RED):** Add unit tests in `app.rs` and `ui.rs` (`ratatui::backend::TestBackend`):
  1. Pressing `Enter` on `Detail` opens `ConfirmModal` (`Install` with remote-constrained scopes or `Uninstall` with `delete_data` checkbox toggled via `Space`); confirming pushes `TaskQueueItem`, opens `queue_modal_open = true`, emits `EnqueueOp`, and subsequent `OpStarted` / `OpProgress` / `OpFinished` update active vs queued items properly.
  2. Multi-app queueing: enqueueing App A then App B keeps App A in active slot and App B in `Queue`; when App A finishes (`OpFinished`), App B becomes `Installing` on `OpStarted(2)`.
  3. Post-install scope sync: installing App A with chosen `User` scope updates `Detail`'s `AppKey.scope` to `User` once refreshed catalog arrives.
  4. Global `i`/`I` toggles `queue_modal_open` from `Browse` AND `Detail` (but NOT while `search_focused == true`).
  5. `ui.rs` tests for `Install & Task Queue` modal:
     - Kitty ON + icon PNG present: card places `IconPlacement` on left (`Constraint::Length(8)`) and progress `Gauge` to the right, `frame_info.should_render_icons == true`, background grid icons excluded!
     - Kitty OFF (or `UpdateAll` / no icon): card renders title and full-width progress bar flush-left (`0` icon gap), `icon_placements` empty.
- [ ] **Step 2:** Run `cargo test -p flatstore-tui --offline` and confirm failure.
- [ ] **Step 3 (GREEN):** Implement `TaskStatus`, `TaskQueueItem`, `ConfirmModal`, `queue_modal_open`, queue helper methods, global `i`/`I` handling, live footer progress hint (`Installing: <name> (<pct>%) · Queue: <n> [i]`), and `render_queue_modal` + `render_confirm_modal` in `ui.rs`. Ensure `Detail` action button cleanly triggers confirm modal on `Enter` and `Install & Task Queue` cards stack vertically with full-width borders (`Installing` section top, `Queue` section below).
- [ ] **Step 4:** Run `cargo test --workspace --offline` and commit.

---

### Task 6: Global Left Sidebar (`m`/`M`), `Updates`, `Clean Unused` & `Categories`

**Files:**
- Modify: `crates/flatstore-tui/src/app.rs`
- Modify: `crates/flatstore-tui/src/ui.rs`

- [ ] **Step 1 (RED):** Write unit tests in `app.rs` & `ui.rs`:
  1. Global `m`/`M` toggles `sidebar_open` & `sidebar_focused` from `Browse`, `Detail`, `Updates`, and `CleanUnused` (ignored when `search_focused == true` or inside sub-modals). Pressing `m`/`M` again closes Sidebar and keeps current view focused.
  2. Pressing `Enter` on Sidebar section closes Sidebar, switches active section (`Home`, `Installed`, `Updates` issuing `CheckUpdates`, `CleanUnused` issuing `CheckUnused`, or `Category("Game")` applying category filter on `Browse`), and if currently on `Detail` switches back to the selected section view cleanly.
  3. `Updates` view renders `Update All (Enter)` action button and pending update rows; `Enter` opens confirm modal and queues `LifecycleOp::UpdateAll`.
  4. `Clean Unused` view renders `Clean Unused (Enter)` action button and unused ref rows; `Enter` opens confirm modal and queues `LifecycleOp::CleanUnused`.
  5. Category expansion/selection inside Sidebar filters `Browse` using `filter_apps_with_category`.
- [ ] **Step 2:** Run `cargo test -p flatstore-tui --offline` and confirm failure.
- [ ] **Step 3 (GREEN):** Implement `SidebarSection`, `CATEGORIES`, `View::Updates`, `View::CleanUnused`, Sidebar navigation state & key handling in `app.rs`, and `render_sidebar`, `render_updates`, `render_clean_unused` + updated footer hints (`m: Menu`, `i: Queue`) in `ui.rs` (remembering that when Sidebar narrows main Browse area, grid columns recalculate from inner width and Kitty icons stay aligned!).
- [ ] **Step 4:** Run `cargo test --workspace --offline` and commit.

---

### Task 7: Built-in 3-State Overrides Modal (`o` on `Detail`) & Final Verification

**Files:**
- Modify: `crates/flatstore-tui/src/app.rs`
- Modify: `crates/flatstore-tui/src/ui.rs`

- [ ] **Step 1 (RED):** Write unit tests in `app.rs` & `ui.rs`:
  1. Pressing `o` on `Detail` (when `PermissionState::Ready`) opens `OverridesModal` populated with the 13 `OverrideSwitch` rows; `j`/`k` navigates rows; `Space`/`Enter`/`l` cycles `Default -> Allow -> Deny -> Default` and emits `WorkerCommand::SaveOverrides`.
  2. Receiving `WorkerEvent::OverridesSaved { result: Ok(new_report), .. }` refreshes `Detail`'s `PermissionState::Ready(new_report)` and updates switch states inside the modal without losing cursor position.
  3. `ui.rs` renders centered `Permissions & Overrides` modal cleanly showing `[Default]` / `[Allow]` / `[Deny]` tags + base runtime status indicator.
- [ ] **Step 2:** Run `cargo test -p flatstore-tui --offline` and confirm failure.
- [ ] **Step 3 (GREEN):** Implement `OverridesModal` state, key handler (`o`, `j`/`k`, `Space`/`Enter`/`h`/`l`, `Esc`/`q`), `OverridesSaved` handling in `app.rs`, and `render_overrides_modal` in `ui.rs`. Update `Detail` footer/header hint to advertise `o: Permissions` and `m: Menu  i: Queue`.
- [ ] **Step 4 (Final Verification):**
  - Run `cargo test --workspace --offline` (all tests green).
  - Run `cargo clippy --workspace --all-targets --offline -- -D warnings` (zero warnings/errors).
  - Run `cargo build --release --offline`.
  - Verify live binary `target/release/flatstore --tui` smoke behavior cleanly (and dispatch whole-branch final code review subagent before reporting completion).
