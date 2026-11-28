# Flat Store — Popularity & Verification Sort Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans or superpowers:subagent-driven-development to implement this plan task-by-task.

**Goal:** Sort Flat Store's home catalog and search tiers by Flathub `installs_last_month` descending (with `verified` fallback), backed by a 24h local cache and non-blocking Flathub API v2 background sync.

**Architecture:** `flatstore-core` parses `flathub::verification::verified` from local AppStream XML, loads/saves `$XDG_CACHE_HOME/flatstore/popularity.json` (24h TTL), and syncs `https://flathub.org/api/v2/collection/popular` on `flatstore-worker` after `CatalogLoaded` without blocking UI startup. `search::filter_apps` sorts home and each search-match tier by `(downloads DESC, verified DESC, name ASC, id ASC)`. `flatstore-tui` handles `WorkerEvent::PopularityUpdated` and displays compact monthly install counts and verification status.

**Tech Stack:** Rust (`edition = "2021"`), `ureq`, `serde`, `serde_json`, `quick-xml`, `ratatui`.

**Spec:** [2026-11-28-flatstore-popularity-sort-design.md](file:///home/whilnew/code/projects/fstore/docs/superpowers/specs/2026-11-28-flatstore-popularity-sort-design.md)

## Global Constraints

- Never block UI startup on network requests; local AppStream + local popularity cache load first.
- Network errors or offline state must never crash or clear the catalog; fall back to `verified DESC, name ASC`.
- Keep popularity cache writes atomic (write temp file + rename).
- In search mode, preserve relevance tiers (`name` prefix > `name` substring > `id` > `summary`) and sort by downloads within each tier.

---

### Task 1: Dependencies, `AppEntry` Trust/Popularity Fields & AppStream `verified` Parsing

**Files:**
- Modify: `Cargo.toml`, `crates/flatstore-core/Cargo.toml`
- Modify: `crates/flatstore-core/src/model.rs`, `crates/flatstore-core/src/appstream.rs`, `crates/flatstore-core/src/catalog.rs`, `crates/flatstore-core/src/search.rs`
- Modify: `crates/flatstore-tui/src/app.rs`, `crates/flatstore-tui/src/ui.rs` (update `AppEntry` struct literals in existing tests)

- [ ] **Step 1: Add `ureq`, `serde`, `serde_json` to `Cargo.toml` and `crates/flatstore-core/Cargo.toml`**
- [ ] **Step 2: Write failing test `parses_flathub_verified_custom_tag` in `crates/flatstore-core/src/appstream.rs`**
- [ ] **Step 3: Run test to verify failure**
- [ ] **Step 4: Add `verified: bool` and `monthly_downloads: Option<u64>` to `AppEntry` and parse `<custom><value key="flathub::verification::verified">` in `appstream.rs`**
- [ ] **Step 5: Run `cargo test --workspace --offline` to verify pass and commit**

---

### Task 2: Flathub Popularity Cache & API v2 Sync (`crates/flatstore-core/src/popularity.rs`)

**Files:**
- Create: `crates/flatstore-core/src/popularity.rs`
- Modify: `crates/flatstore-core/src/lib.rs`

- [ ] **Step 1: Write failing unit tests in `popularity.rs`** covering `parse_popular_page`, `save_cache_atomic`/`load_cache`, `is_stale` (24h TTL), and `apply_popularity` (only `flathub` remote).
- [ ] **Step 2: Run tests to verify failure**
- [ ] **Step 3: Implement `popularity.rs`** (`PopularityCache`, `default_cache_path`, `load_cache`, `save_cache_atomic`, `is_stale`, `parse_popular_page`, `fetch_flathub_popularity`, `apply_popularity`).
- [ ] **Step 4: Run `cargo test -p flatstore-core --offline` to verify pass and commit**

---

### Task 3: Popularity-First Sorting (`search.rs`) & Non-Blocking Sync (`worker.rs`)

**Files:**
- Modify: `crates/flatstore-core/src/search.rs`
- Modify: `crates/flatstore-core/src/worker.rs`

- [ ] **Step 1: Write failing tests in `search.rs` and `worker.rs`** covering home download-DESC + verified-DESC sorting, per-tier download sorting during search, and `WorkerEvent::PopularityUpdated` emission after `CatalogLoaded`.
- [ ] **Step 2: Run tests to verify failure**
- [ ] **Step 3: Implement updated ranking in `search.rs` and `PopularityUpdated` + `SystemBackend::sync_popularity` in `worker.rs`**
- [ ] **Step 4: Run `cargo test -p flatstore-core --offline` to verify pass and commit**

---

### Task 4: TUI Display & Live Re-Sort on `PopularityUpdated` (`flatstore-tui`)

**Files:**
- Modify: `crates/flatstore-tui/src/app.rs`
- Modify: `crates/flatstore-tui/src/ui.rs`

- [ ] **Step 1: Write failing tests in `app.rs` and `ui.rs`** covering `PopularityUpdated` reordering, `format_downloads` formatting, and `TestBackend` rendering of install counts and `Verified` metadata.
- [ ] **Step 2: Run tests to verify failure**
- [ ] **Step 3: Implement `PopularityUpdated` handling in `TuiApp` and UI rendering in `ui.rs`**
- [ ] **Step 4: Run `cargo test --workspace --offline`, `cargo clippy --workspace --all-targets --offline -- -D warnings`, and verify on live Flathub data via PTY**
- [ ] **Step 5: Commit**
