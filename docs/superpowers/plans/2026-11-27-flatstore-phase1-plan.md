# Flat Store (Phase 1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build Phase 1 of `flatstore` (`io.github.whilnew.FlatStore`): a 4-crate Rust Cargo workspace with a streaming AppStream + Flatpak read/search core, non-blocking background worker, interactive `ratatui` TUI (browse, search, read-only detail & permissions), `flatstore-gui` stub, and `clap` CLI dispatcher.

**Architecture:** `flatstore-core` handles all disk I/O (streaming `appstream.xml` / fallback `.xml.gz`), `LC_ALL=C flatpak` subprocess queries, `(id, remote, scope)` catalog joining, index-based filtering, and an `std::sync::mpsc` background worker thread. `flatstore-tui` runs a pure state machine (`TuiApp`) fed by terminal key events and worker messages, rendered via `ratatui` with an RAII terminal guard. `flatstore` parses `--tui` / `--gui` or inspects `WAYLAND_DISPLAY` / `DISPLAY` to launch TUI or the Phase 1 GUI stub.

**Tech Stack:** Rust (`edition = "2021"`, `rustc 1.99.1`), `quick-xml`, `flate2`, `thiserror`, `anyhow`, `ratatui`, `crossterm`, `clap` (derive), `tempfile` (dev).

**Spec:** [2026-11-27-flatstore-phase1-design.md](file:///home/whilnew/code/projects/fstore/docs/superpowers/specs/2026-11-27-flatstore-phase1-design.md)

## Global Constraints

- Exact 4-crate workspace layout under `crates/`: `flatstore-core`, `flatstore-tui`, `flatstore-gui` (stub), `flatstore` (CLI binary).
- Package metadata: App ID `io.github.whilnew.FlatStore`, author `Phạm Minh Duy <whilnew>`.
- Do NOT add `eframe` or `egui` dependencies in Phase 1; `flatstore-gui` stays a lightweight stub returning a clear Phase 3 notice.
- Read-only in Phase 1: never install, uninstall, update, run `--unused`, or write to `~/.local/share/flatpak/overrides/`.
- Never load full AppStream XML into a DOM tree; stream with `quick-xml`, reading `appstream.xml` directly first and falling back to `appstream.xml.gz`.
- Run all `flatpak` subprocess commands with `LC_ALL=C` and `--columns=...`.
- Never block the UI thread on disk I/O or `flatpak` execution; communicate via `std::sync::mpsc`.
- Key `AppEntry` identity strictly by `(id, remote, scope)` and carry `(app_id, scope)` on `WorkerEvent::PermissionsLoaded`.
- Guarantee terminal raw-mode & alternate-screen restoration on both normal exit and panic.

## Review Focus

1. Localized `<name xml:lang="...">`, `<summary xml:lang="...">`, `<description xml:lang="...">` tags appearing *after* the untagged default tag in `appstream.xml` must not overwrite the default text (and should fall back to `xml:lang="en"` only if no untagged tag exists). *(Pinned in Task 2)*
2. Dual-scope / multi-remote installs: an app installed `--user` from `flathub` when `flathub` AppStream cache exists only in `system` must inherit metadata from `(id, origin)` rather than rendering as a blank stub, while true multi-remote entries remain distinct by `(id, remote, scope)` and `PermissionsLoaded` filters by `(app_id, scope)`. *(Pinned in Task 3 & Task 5)*
3. Missing AppStream directories, malformed XML, or truncated `.xml.gz` must yield warnings or empty catalogs without panicking or freezing the worker. *(Pinned in Task 2 & Task 4)*
4. Inspecting an uninstalled app or an app without local overrides must produce a clear `PermissionReport` (empty runtime sections / `None` override) rather than failing the Detail view. *(Pinned in Task 3)*
5. TUI input state edge cases: typing `q` while search input is focused must insert `'q'` rather than quitting; `Enter` in search mode exits focus without immediately opening Detail; `Esc` clears non-empty query when unfocused; `ui::render` handles empty/loading/detail states cleanly. *(Pinned in Task 5)*

---

## File Structure

- `Cargo.toml` — Workspace manifest & shared dependency versions
- `.gitignore` — Ignore `/target`, editor/OS swap files
- `crates/flatstore-core/Cargo.toml` & `src/lib.rs` — Public core API exports & `CoreError`
- `crates/flatstore-core/src/model.rs` — `InstallScope`, `AppKey`, `RemoteInfo`, `InstalledApp`, `AppEntry`, `PermissionSection`, `PermissionReport`, `FilterMode`
- `crates/flatstore-core/src/appstream.rs` — AppStream directory discovery + streaming `quick-xml` / `.xml.gz` parser
- `crates/flatstore-core/src/flatpak_cli.rs` — `LC_ALL=C flatpak` execution, TSV/INI parsers, read-only override reader
- `crates/flatstore-core/src/catalog.rs` — Joining AppStream entries with `InstalledApp` by `(id, remote, scope)` + cross-scope fallback
- `crates/flatstore-core/src/search.rs` — Index-based `filter_apps` & relevance sorting
- `crates/flatstore-core/src/worker.rs` — `WorkerCommand`, `WorkerEvent`, `WorkerHandle` on `std::sync::mpsc`
- `crates/flatstore-tui/Cargo.toml` & `src/lib.rs` — Event loop & public `run()` entrypoint
- `crates/flatstore-tui/src/terminal.rs` — RAII `TerminalGuard` & panic hook
- `crates/flatstore-tui/src/app.rs` — Pure `TuiApp` state machine, views, scroll/filter/key handling
- `crates/flatstore-tui/src/ui.rs` — `ratatui` rendering for Browse & Detail screens
- `crates/flatstore-gui/Cargo.toml` & `src/lib.rs` — Phase 1 GUI stub `run()`
- `crates/flatstore/Cargo.toml`, `src/cli.rs`, `src/main.rs` — `clap` CLI & `WAYLAND_DISPLAY`/`DISPLAY` auto-detection

---

### Task 1: Workspace Scaffolding & Core Domain Models

**Files:**
- Create: `.gitignore`, `Cargo.toml`
- Create: `crates/flatstore-core/Cargo.toml`, `crates/flatstore-core/src/lib.rs`, `crates/flatstore-core/src/model.rs`
- Create: `crates/flatstore-tui/Cargo.toml`, `crates/flatstore-tui/src/lib.rs`
- Create: `crates/flatstore-gui/Cargo.toml`, `crates/flatstore-gui/src/lib.rs`
- Create: `crates/flatstore/Cargo.toml`, `crates/flatstore/src/main.rs`

**Interfaces:**
- Produces in `flatstore_core`: `CoreError` (`Io`, `Xml`, `CommandFailed`), and `model::{InstallScope, AppKey, RemoteInfo, InstalledApp, AppEntry, PermissionSection, PermissionReport, FilterMode}`.
- Produces in `flatstore_gui`: `pub fn run() -> anyhow::Result<()>`.
- Produces in `flatstore_tui`: `pub fn run() -> anyhow::Result<()>` (placeholder until Task 5).

- [ ] **Step 1: Initialize git repository and workspace manifests**

Run `git init` in `/home/whilnew/code/projects/fstore` (if `.git` does not exist) and create `.gitignore` (`target/`, `*.swp`, `.DS_Store`) plus root `Cargo.toml` with `[workspace]` (`resolver = "2"`, `members = ["crates/*"]`), `[workspace.package]` (`version = "0.1.0"`, `edition = "2021"`, `authors = ["Phạm Minh Duy <whilnew>"]`), and `[workspace.dependencies]` pinning `quick-xml = "0.36"`, `flate2 = "1.0"`, `thiserror = "1.0"`, `anyhow = "1.0"`, `ratatui = "0.29"`, `crossterm = "0.28"`, `clap = { version = "4.5", features = ["derive"] }`, `tempfile = "3"`.

- [ ] **Step 2: Write failing unit tests in `crates/flatstore-core/src/model.rs` and `crates/flatstore-gui/src/lib.rs`**

```rust
// crates/flatstore-core/src/model.rs (#[cfg(test)] mod tests)
#[test]
fn app_entry_key_preserves_id_remote_and_scope() {
    let entry = AppEntry::minimal_installed(InstalledApp {
        id: "app.zen_browser.zen".into(),
        name: "Zen".into(),
        version: "1.24.3b".into(),
        origin: "flathub".into(),
        scope: InstallScope::User,
        arch: "x86_64".into(),
        branch: "stable".into(),
    });
    assert_eq!(
        entry.key(),
        AppKey {
            id: "app.zen_browser.zen".into(),
            remote: "flathub".into(),
            scope: InstallScope::User,
        }
    );
    assert_eq!(entry.scope.short_label(), "user");
    assert_eq!(InstallScope::System.short_label(), "sys");
}
```

```rust
// crates/flatstore-gui/src/lib.rs (#[cfg(test)] mod tests)
#[test]
fn gui_stub_reports_phase3_notice_without_error() {
    assert!(phase1_notice().contains("Phase 3"));
    assert!(phase1_notice().contains("--tui"));
}
```

- [ ] **Step 3: Run tests to verify they fail before implementation**

Run: `cargo test --workspace`
Expected: FAIL (missing crate files / undefined types `AppEntry`, `InstalledApp`, `AppKey`, `InstallScope`, `phase1_notice`).

- [ ] **Step 4: Implement crate manifests, `model.rs`, `lib.rs`, and stubs**

Create the 4 crate `Cargo.toml` files and minimal `src/` files:
- `crates/flatstore-core/src/model.rs`:
  - `InstallScope { System, User }` with `short_label(&self) -> &'static str` (`"sys"` / `"user"`) and `flatpak_flag(&self) -> &'static str` (`"--system"` / `"--user"`).
  - `AppKey { pub id: String, pub remote: String, pub scope: InstallScope }` (`Clone, Debug, PartialEq, Eq, Hash`).
  - `RemoteInfo { pub name: String, pub title: String, pub scope: InstallScope }`.
  - `InstalledApp { pub id: String, pub name: String, pub version: String, pub origin: String, pub scope: InstallScope, pub arch: String, pub branch: String }`.
  - `AppEntry` with fields from Spec §5.2 (`id`, `name`, `summary`, `description`, `developer`, `license`, `homepage`, `latest_version`, `runtime`, `categories`, `icon_name`, `remote`, `scope`, `installed: Option<InstalledApp>`), plus `pub fn key(&self) -> AppKey` and `pub fn minimal_installed(app: InstalledApp) -> Self`.
  - `PermissionSection { pub name: String, pub entries: Vec<String> }`.
  - `PermissionReport { pub sections: Vec<PermissionSection>, pub override_path: Option<PathBuf>, pub override_raw: Option<String> }`.
  - `FilterMode { All, Installed }`.
- `crates/flatstore-core/src/lib.rs`: define `CoreError` (`#[derive(Debug, thiserror::Error)]`) and `pub mod model;`.
- `crates/flatstore-gui/src/lib.rs`: `pub fn phase1_notice() -> &'static str` and `pub fn run() -> anyhow::Result<()>` printing `phase1_notice()`.
- `crates/flatstore-tui/src/lib.rs` and `crates/flatstore/src/main.rs`: minimal compilable placeholders.

- [ ] **Step 5: Run workspace tests & check**

Run: `cargo test --workspace`
Expected: PASS (all unit tests in `flatstore-core` and `flatstore-gui` pass; workspace compiles cleanly).

- [ ] **Step 6: Commit**

```bash
git add .gitignore Cargo.toml Cargo.lock crates/
git commit -m "chore: scaffold 4-crate workspace and core domain models"
```

---

### Task 2: AppStream Discovery & Streaming XML/Gzip Parser (`flatstore-core`)

**Files:**
- Create: `crates/flatstore-core/src/appstream.rs`
- Modify: `crates/flatstore-core/src/lib.rs` (export `pub mod appstream;`)

**Interfaces:**
- Consumes: `model::{AppEntry, InstallScope}`, `CoreError`.
- Produces in `flatstore_core::appstream`:
  - `pub struct AppStreamRoot { pub base_dir: PathBuf, pub scope: InstallScope }`
  - `pub struct AppStreamSource { pub path: PathBuf, pub remote: String, pub scope: InstallScope, pub is_gzip: bool }`
  - `pub fn default_roots() -> Vec<AppStreamRoot>`
  - `pub fn discover_appstream_files(roots: &[AppStreamRoot], arch: &str) -> Vec<AppStreamSource>`
  - `pub fn parse_appstream_reader<R: BufRead>(reader: R, remote: &str, scope: InstallScope) -> Result<Vec<AppEntry>, CoreError>`
  - `pub fn load_appstream_catalog(roots: &[AppStreamRoot], arch: &str) -> (Vec<AppEntry>, Vec<String>)`

- [ ] **Step 1: Write failing tests in `crates/flatstore-core/src/appstream.rs`**

Include tests covering:
1. `filters_non_app_components_and_preserves_default_lang`: feed XML containing a `runtime`, an `addon`, and a `desktop-application` with `<name>Jan</name><name xml:lang="pl">Jan PL</name>`, `<summary>Offline AI</summary><summary xml:lang="pl">PL</summary>`, `<description><p>Line 1</p><ul><li>Item A</li><li>Item B</li></ul></description><description xml:lang="pl"><p>PL</p></description>`, `<icon type="cached" width="64" height="64">ai.jan.Jan.png</icon>`, `<release timestamp="200" version="0.8.8"/><release timestamp="100" version="0.8.7"/>`, `<bundle type="flatpak" runtime="org.gnome.Platform/x86_64/51">app/ai.jan.Jan/x86_64/stable</bundle>`. Assert only 1 `AppEntry` returned (`ai.jan.Jan`), `name == "Jan"`, `summary == "Offline AI"`, `description` contains `"Line 1"` and `"- Item A"`, `latest_version == Some("0.8.8")`, `runtime == Some("org.gnome.Platform/x86_64/51")`, `icon_name == Some("ai.jan.Jan.png")`.
2. `falls_back_to_en_when_untagged_missing`: XML with only `<summary xml:lang="pl">...</summary><summary xml:lang="en">English Summary</summary>` yields `"English Summary"`.
3. `discovers_xml_before_gz_and_falls_back_to_gz`: using `tempfile::tempdir()`, create `<base>/flathub/x86_64/active/appstream.xml` and `appstream.xml.gz`, verify `discover_appstream_files` picks `.xml` (`is_gzip == false`); create `<base>/fedora/x86_64/active/appstream.xml.gz` only, verify `is_gzip == true` and `load_appstream_catalog` decompresses and parses it.
4. `handles_malformed_xml_and_missing_dirs_with_warnings_no_panic`: `load_appstream_catalog` on a nonexistent root + a corrupt `.xml.gz` file returns warnings without panicking.
5. `deduplicates_duplicate_ids_within_same_remote_and_scope`: two `<component>` blocks with the same `<id>` in one XML yield 1 `AppEntry`.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p flatstore-core appstream`
Expected: FAIL (`appstream` module not found).

- [ ] **Step 3: Implement `crates/flatstore-core/src/appstream.rs`**

Implementation approach:
- `default_roots()`: checks `/var/lib/flatpak/appstream` (`System`) and `$XDG_DATA_HOME/flatpak/appstream` or `$HOME/.local/share/flatpak/appstream` (`User`).
- `discover_appstream_files(roots, arch)`: iterates subdirectories `<root>/<remote>/<arch>/active/`; prefers `appstream.xml` if it exists, otherwise `appstream.xml.gz`.
- `parse_appstream_reader`: streaming `quick_xml::Reader::from_reader` state machine tracking current `<component>` type (`desktop-application` | `desktop` | `console-application`), ignoring nested `xml:lang` elements unless `xml:lang="en"` fallback is needed, flattening `<p>` / `<li>` inside `<description>` cleanly, picking highest-timestamp `<release>` (or first if timestamps missing), deduplicating by `id` within the source file via a `HashMap<String, usize>` into the result `Vec<AppEntry>`.
- `load_appstream_catalog`: opens each discovered `AppStreamSource` (using `BufReader::new(File)` or `BufReader::new(GzDecoder::new(File))`), collects entries and pushes any per-file errors into `warnings` rather than aborting other remotes.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -p flatstore-core appstream`
Expected: PASS (all 5 tests pass).

- [ ] **Step 5: Commit**

```bash
git add crates/flatstore-core/src/lib.rs crates/flatstore-core/src/appstream.rs
git commit -m "feat(core): add AppStream discovery and streaming XML/gzip parser"
```

---

### Task 3: Flatpak CLI Parsers, Catalog Merge & Read-Only Permissions (`flatstore-core`)

**Files:**
- Create: `crates/flatstore-core/src/flatpak_cli.rs`
- Create: `crates/flatstore-core/src/catalog.rs`
- Modify: `crates/flatstore-core/src/lib.rs` (export `pub mod flatpak_cli; pub mod catalog;`)

**Interfaces:**
- Consumes: `model::*`, `CoreError`.
- Produces in `flatstore_core::flatpak_cli`:
  - `pub fn parse_remotes_tsv(output: &str) -> Vec<RemoteInfo>`
  - `pub fn parse_installed_tsv(output: &str) -> Vec<InstalledApp>`
  - `pub fn parse_permissions_ini(output: &str) -> Vec<PermissionSection>`
  - `pub fn default_overrides_dir() -> Option<PathBuf>`
  - `pub fn read_override_file(overrides_dir: &Path, app_id: &str) -> (Option<PathBuf>, Option<String>)`
  - `pub fn list_remotes() -> Result<Vec<RemoteInfo>, CoreError>`
  - `pub fn list_installed_apps() -> Result<Vec<InstalledApp>, CoreError>`
  - `pub fn inspect_permissions(app_id: &str, scope: InstallScope, is_installed: bool, overrides_dir: Option<&Path>) -> Result<PermissionReport, CoreError>`
- Produces in `flatstore_core::catalog`:
  - `pub fn merge_catalog(appstream_apps: Vec<AppEntry>, installed: Vec<InstalledApp>) -> Vec<AppEntry>`

- [ ] **Step 1: Write failing tests in `flatpak_cli.rs` and `catalog.rs`**

Include tests covering:
1. `parses_remotes_and_installed_tsv`: sample tab-separated lines from `flatpak remotes --columns=name,title,options` (`flathub\tFlathub\tsystem`, `flathub-beta\tFlathub Beta\tuser,no-enumerate`) and `flatpak list --app --columns=application,name,version,origin,installation,arch,branch`, verifying `InstallScope::System` vs `InstallScope::User`.
2. `parses_permissions_ini_sections`: sample `flatpak info --show-permissions` output (`[Context]`, `shared=ipc;network;`, `[Session Bus Policy]`, `[Environment]`) parsed into `Vec<PermissionSection>`.
3. `inspect_permissions_for_uninstalled_app_skips_cli_and_reads_override`: using `tempfile::tempdir()` as `overrides_dir`, verifies `inspect_permissions("org.example.App", InstallScope::System, false, Some(dir.path()))` returns empty `sections` and reads existing override file if present (and `None` if absent).
4. `merge_catalog_keeps_distinct_keys_and_enriches_cross_scope_install`:
   - `app.foo` exists in AppStream for `(flathub, System)` and `(flathub-beta, System)`; `InstalledApp` has `app.foo` from `(flathub, User)` and `org.sideload.App` from `(local, User)` with no AppStream match.
   - Assert result contains: `(app.foo, flathub, System)` uninstalled, `(app.foo, flathub-beta, System)` uninstalled, `(app.foo, flathub, User)` installed **with enriched metadata from `(app.foo, flathub, System)`**, and `(org.sideload.App, local, User)` installed minimal stub.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p flatstore-core flatpak_cli catalog`
Expected: FAIL (`flatpak_cli` and `catalog` modules not found).

- [ ] **Step 3: Implement `flatpak_cli.rs` and `catalog.rs`**

- `flatpak_cli.rs`:
  - Pure parsers `parse_remotes_tsv`, `parse_installed_tsv`, `parse_permissions_ini`, `read_override_file`.
  - Subprocess helpers running `Command::new("flatpak").env("LC_ALL", "C").args(...)` for `list_remotes`, `list_installed_apps`, and `inspect_permissions` (only invoking `flatpak info --show-permissions <scope_flag> <app_id>` when `is_installed == true`).
- `catalog.rs`:
  - Index AppStream entries by `AppKey { id, remote, scope }` and secondary lookup by `(id, remote)` for cross-scope fallback enrichment.
  - For each `InstalledApp`: if exact `(id, origin, scope)` exists, set `installed = Some(app)`; else if `(id, origin)` exists in another scope, clone that `AppEntry` with `scope = app.scope` and `installed = Some(app)`; else push `AppEntry::minimal_installed(app)`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -p flatstore-core flatpak_cli catalog`
Expected: PASS (all tests pass).

- [ ] **Step 5: Commit**

```bash
git add crates/flatstore-core/src/lib.rs crates/flatstore-core/src/flatpak_cli.rs crates/flatstore-core/src/catalog.rs
git commit -m "feat(core): add flatpak CLI parsers, override reader, and catalog merge"
```

---

### Task 4: Search/Filter Engine & Non-Blocking Background Worker (`flatstore-core`)

**Files:**
- Create: `crates/flatstore-core/src/search.rs`
- Create: `crates/flatstore-core/src/worker.rs`
- Modify: `crates/flatstore-core/src/lib.rs` (export `pub mod search; pub mod worker;`)

**Interfaces:**
- Consumes: `model::*`, `appstream::*`, `flatpak_cli::*`, `catalog::*`, `CoreError`.
- Produces in `flatstore_core::search`:
  - `pub fn filter_apps(apps: &[AppEntry], query: &str, mode: FilterMode) -> Vec<usize>`
- Produces in `flatstore_core::worker`:
  - `pub enum WorkerCommand { LoadCatalog, LoadPermissions { app_id: String, scope: InstallScope, is_installed: bool }, Shutdown }`
  - `pub enum WorkerEvent { LoadingStarted, CatalogLoaded { apps: Vec<AppEntry>, remotes: Vec<RemoteInfo>, warnings: Vec<String> }, PermissionsLoaded { app_id: String, scope: InstallScope, report: Result<PermissionReport, String> }, CatalogFailed(String) }`
  - `pub trait CatalogBackend: Send + 'static` (small seam for deterministic worker unit tests; default `SystemBackend` uses `appstream` + `flatpak_cli`)
  - `pub struct WorkerHandle` with `spawn() -> Self`, `spawn_with_backend(backend: Box<dyn CatalogBackend>) -> Self`, `send(&self, cmd: WorkerCommand) -> Result<(), CoreError>`, `receiver(&self) -> &mpsc::Receiver<WorkerEvent>`, `shutdown(self)`.

- [ ] **Step 1: Write failing tests in `search.rs` and `worker.rs`**

Include tests covering:
1. `filter_apps_respects_mode_tokens_and_ranking`:
   - Empty query sorts `All` alphabetically by `name` (case-insensitive) and `Installed` keeps only `installed.is_some()`.
   - Multi-token query `"zen browser"` matches across `name`/`id`/`summary` case-insensitively.
   - Ranking places `name` prefix match ahead of `name` substring match, ahead of `id` match, ahead of `summary` match.
2. `worker_loads_catalog_and_scoped_permissions_asynchronously`:
   - Mock `CatalogBackend` returning 2 apps (one `User`, one `System`) + 1 warning; send `LoadCatalog` and `LoadPermissions { app_id, scope: InstallScope::User, is_installed: true }`; assert `LoadingStarted`, `CatalogLoaded`, and `PermissionsLoaded { app_id, scope: InstallScope::User, .. }` arrive on `receiver()`, then `shutdown()` joins cleanly.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p flatstore-core search worker`
Expected: FAIL (`search` and `worker` modules not found).

- [ ] **Step 3: Implement `search.rs` and `worker.rs`**

- `search.rs`: tokenize query by whitespace (`to_ascii_lowercase()`), filter by `FilterMode`, require every token to match at least one of `(name, id, summary)`, compute best match tier (`0` name prefix, `1` name substring, `2` id substring, `3` summary substring), sort by `(tier, name_lowercase, id)`.
- `worker.rs`: spawn `"flatstore-worker"` `std::thread`; process `WorkerCommand` loop cleanly; on `LoadCatalog` run `load_appstream_catalog`, `list_remotes`, `list_installed_apps`, `merge_catalog`, collecting non-fatal CLI/AppStream issues into `warnings` so missing Flatpak/AppStream still yields usable feedback (or `CatalogFailed` only on unrecoverable failure); on `Drop` or `shutdown()` send `Shutdown` and join handle.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -p flatstore-core`
Expected: PASS (all unit tests across `flatstore-core` pass).

- [ ] **Step 5: Commit**

```bash
git add crates/flatstore-core/src/lib.rs crates/flatstore-core/src/search.rs crates/flatstore-core/src/worker.rs
git commit -m "feat(core): add index-based search/filter and mpsc background worker"
```

---

### Task 5: Interactive TUI (`flatstore-tui`)

**Files:**
- Create: `crates/flatstore-tui/src/terminal.rs`
- Create: `crates/flatstore-tui/src/app.rs`
- Create: `crates/flatstore-tui/src/ui.rs`
- Modify: `crates/flatstore-tui/src/lib.rs`

**Interfaces:**
- Consumes: `flatstore_core::model::*`, `flatstore_core::search::filter_apps`, `flatstore_core::worker::{WorkerCommand, WorkerEvent, WorkerHandle}`.
- Produces in `flatstore_tui`:
  - `pub fn run() -> anyhow::Result<()>`
  - Internal testable `TuiApp` (`new()`, `apply_worker_event()`, `handle_key()`, `selected_entry()`, `view()`, `search_focused()`, `query()`, `filter_mode()`, `should_quit()`).

- [ ] **Step 1: Write failing tests in `crates/flatstore-tui/src/app.rs` and `ui.rs`**

Include tests covering:
1. `search_focus_typing_q_appends_char_and_enter_exits_focus`:
   - Send `/` -> `search_focused() == true`.
   - Send `'q'` -> `query() == "q"`, `should_quit() == false`.
   - Send `Enter` -> `search_focused() == false`, `view() == View::Browse`, `query() == "q"`.
   - Send `Enter` again (when list non-empty) -> opens `View::Detail` and returns `Some(WorkerCommand::LoadPermissions { app_id, scope, is_installed })`.
   - Send `Esc` in `View::Detail` -> returns to `View::Browse`; send `Esc` in `View::Browse` (unfocused, non-empty query) -> clears query; send `q` -> `should_quit() == true`.
2. `navigation_and_tab_filter_toggle`:
   - `j`/`k`/`Down`/`Up`/`g`/`G` move selection within bounds; `Tab` toggles `FilterMode::All` ↔ `FilterMode::Installed` and recomputes filtered indices.
3. `permissions_event_ignores_mismatched_scope`:
   - Open Detail for `(app.zen, flathub, User)`, deliver `PermissionsLoaded` for `(app.zen, System)`, verify detail permissions remain `Loading`; deliver `(app.zen, User)`, verify detail permissions update.
4. `ui_renders_loading_browse_and_detail_on_test_backend`:
   - Render `TuiApp` through `ratatui::backend::TestBackend::new(100, 30)` across loading, populated browse, and detail states without panicking and verify expected text (`"Flat Store"`, app name, scope tag) appears in buffer.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p flatstore-tui`
Expected: FAIL (modules `app`, `ui`, `terminal` not found).

- [ ] **Step 3: Implement `terminal.rs`, `app.rs`, `ui.rs`, and `lib.rs`**

- `terminal.rs`: `TerminalGuard` enabling raw mode + `EnterAlternateScreen`, restoring via `disable_raw_mode()` + `LeaveAlternateScreen` in `Drop`, plus `install_panic_hook()` chaining onto the previous panic hook to restore terminal before printing panic backtrace.
- `app.rs`: `TuiApp` holding `apps`, `filtered_indices`, `selected`, `filter_mode`, `query`, `search_focused`, `view` (`Browse` | `Detail { key: AppKey, scroll: u16, permissions: PermissionState }`), `loading: bool`, `status_message: String`, `should_quit: bool`. `handle_key(KeyEvent) -> Option<WorkerCommand>` handles `/` and `Ctrl+F`, `Esc`, `Enter`, `q`, `j`/`k`/`Up`/`Down`/`PgUp`/`PgDn`/`g`/`G`, `Tab`, `r`.
- `ui.rs`: clean flat high-contrast layout using `Layout`:
  - `Browse`: Top bar (Search input box with cursor highlight + `[All (N)] / [Installed (M)]` tabs), Middle scrollable `List` with `[✓]`/`[ ]`, app name, truncated summary, and right-aligned `remote · scope` (and installed version if installed), Bottom bar (status / warnings / key hints).
  - `Detail`: Header box (name, `id`, installed badge, `remote · scope`), Metadata block (developer, license, latest version, runtime, homepage, categories), scrollable Description + Read-only Permissions & Override section, Footer key hints (`Esc/q: Back  j/k: Scroll`).
- `lib.rs`: `run()` initializes `TerminalGuard`, spawns `WorkerHandle::spawn()`, sends `WorkerCommand::LoadCatalog`, runs reactive event loop (`event::poll(Duration::from_millis(50))`, drain `rx.try_recv()`, redraw only when dirty or resized).

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -p flatstore-tui`
Expected: PASS (all TUI state and TestBackend render tests pass).

- [ ] **Step 5: Commit**

```bash
git add crates/flatstore-tui/
git commit -m "feat(tui): implement interactive Browse/Detail TUI with terminal guard"
```

---

### Task 6: CLI Dispatcher (`flatstore`) & End-to-End Verification

**Files:**
- Create: `crates/flatstore/src/cli.rs`
- Modify: `crates/flatstore/src/main.rs`

**Interfaces:**
- Consumes: `flatstore_tui::run`, `flatstore_gui::run`.
- Produces in `flatstore::cli`:
  - `pub enum UiMode { Gui, Tui }`
  - `pub struct Cli { pub gui: bool, pub tui: bool }` (`#[derive(Parser)]`)
  - `pub fn resolve_mode(gui: bool, tui: bool, wayland_display: Option<&str>, x11_display: Option<&str>) -> UiMode`

- [ ] **Step 1: Write failing tests in `crates/flatstore/src/cli.rs`**

```rust
#[test]
fn resolves_flags_and_display_environment() {
    assert_eq!(resolve_mode(false, true, Some("wayland-0"), Some(":0")), UiMode::Tui);
    assert_eq!(resolve_mode(true, false, None, None), UiMode::Gui);
    assert_eq!(resolve_mode(false, false, Some("wayland-0"), None), UiMode::Gui);
    assert_eq!(resolve_mode(false, false, None, Some(":0")), UiMode::Gui);
    assert_eq!(resolve_mode(false, false, Some(""), Some("")), UiMode::Tui);
    assert_eq!(resolve_mode(false, false, None, None), UiMode::Tui);
}

#[test]
fn clap_rejects_conflicting_gui_and_tui_flags() {
    use clap::Parser;
    assert!(Cli::try_parse_from(["flatstore", "--gui", "--tui"]).is_err());
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p flatstore`
Expected: FAIL (`cli` module not found).

- [ ] **Step 3: Implement `crates/flatstore/src/cli.rs` and `crates/flatstore/src/main.rs`**

- `cli.rs`: `#[derive(Parser)] #[command(name = "flatstore", version, about = "Flat Store — Lightweight Flatpak Manager")]` with `#[arg(long, conflicts_with = "tui")] pub gui: bool`, `#[arg(long, conflicts_with = "gui")] pub tui: bool`, and `resolve_mode(...)`.
- `main.rs`: parse `Cli`, read `std::env::var("WAYLAND_DISPLAY").ok()` and `std::env::var("DISPLAY").ok()`, dispatch to `flatstore_gui::run()` or `flatstore_tui::run()`.

- [ ] **Step 4: Run full workspace tests, clippy, and real-data verification**

Run:
1. `cargo test --workspace` — Expected: all tests PASS, 0 failures.
2. `cargo clippy --workspace --all-targets -- -D warnings` — Expected: 0 warnings, 0 errors.
3. `cargo run -p flatstore -- --help` and `cargo run -p flatstore -- --gui` — Expected: clean help output and clear Phase 3 GUI stub notice.
4. Measure real local AppStream load on `/var/lib/flatpak/appstream/flathub/x86_64/active/appstream.xml` via a release/debug smoke test or `cargo run -p flatstore -- --tui` interactive check (verify ~3,400+ apps load smoothly, installed apps like Zen/VS Code/OBS are marked `[✓]`, search filters instantly, detail + permissions load cleanly, terminal restores cleanly on `q`).

- [ ] **Step 5: Commit**

```bash
git add crates/flatstore/
git commit -m "feat(cli): wire flatstore mode detection and finalize Phase 1"
```
