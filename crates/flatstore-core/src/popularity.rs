use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::model::AppEntry;
use crate::CoreError;

/// Default cache validity duration (24 hours).
pub const POPULARITY_TTL_SECS: u64 = 24 * 60 * 60;
pub const FLATHUB_API_BASE: &str = "https://flathub.org";

const PER_PAGE: usize = 1000;
const MAX_PAGES: usize = 50;
const HTTP_TIMEOUT_SECS: u64 = 10;

/// Cached per-app monthly download counts fetched from Flathub API v2.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PopularityCache {
    pub fetched_at_unix: u64,
    pub counts: HashMap<String, u64>,
}

/// Parsed single page from `/api/v2/collection/popular`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PopularPage {
    pub total_pages: usize,
    pub entries: Vec<(String, u64)>,
}

#[derive(Deserialize)]
struct ApiPopularResponse {
    #[serde(rename = "totalPages", default)]
    total_pages: usize,
    #[serde(default)]
    hits: Vec<ApiPopularHit>,
}

#[derive(Deserialize)]
struct ApiPopularHit {
    #[serde(default)]
    app_id: Option<String>,
    #[serde(default)]
    installs_last_month: Option<u64>,
}

/// Returns `$XDG_CACHE_HOME/flatstore/popularity.json` or `~/.cache/flatstore/popularity.json`.
pub fn default_cache_path() -> Option<PathBuf> {
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .map(|base| base.join("flatstore/popularity.json"))
}

/// Current UNIX timestamp in seconds.
pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Returns `true` when `now_unix` is more than [`POPULARITY_TTL_SECS`] past `cache.fetched_at_unix`.
pub fn is_stale(cache: &PopularityCache, now_unix: u64) -> bool {
    now_unix.saturating_sub(cache.fetched_at_unix) > POPULARITY_TTL_SECS
}

/// Loads [`PopularityCache`] from `path`, returning `None` if absent or unreadable/corrupt.
pub fn load_cache(path: &Path) -> Option<PopularityCache> {
    let file = File::open(path).ok()?;
    serde_json::from_reader(BufReader::new(file)).ok()
}

/// Writes [`PopularityCache`] atomically using a temporary sibling file and rename.
pub fn save_cache_atomic(path: &Path, cache: &PopularityCache) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.tmp.{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("popularity.json"),
        std::process::id()
    );
    let tmp_path = path.with_file_name(tmp_name);
    let file = File::create(&tmp_path)?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer(&mut writer, cache)
        .map_err(|e| CoreError::CommandFailed(format!("serialize popularity cache: {e}")))?;
    writer.flush()?;
    drop(writer);
    std::fs::rename(&tmp_path, path)?;
    Ok(())
}

/// Parses a single `/api/v2/collection/popular` JSON page.
pub fn parse_popular_page(json: &str) -> Result<PopularPage, CoreError> {
    let parsed: ApiPopularResponse = serde_json::from_str(json)
        .map_err(|e| CoreError::CommandFailed(format!("invalid Flathub popularity JSON: {e}")))?;
    let entries = parsed
        .hits
        .into_iter()
        .filter_map(|hit| match (hit.app_id, hit.installs_last_month) {
            (Some(id), Some(count)) if !id.is_empty() => Some((id, count)),
            _ => None,
        })
        .collect();
    Ok(PopularPage {
        total_pages: parsed.total_pages.max(1),
        entries,
    })
}

/// Fetches all pages of Flathub's `/api/v2/collection/popular` endpoint.
pub fn fetch_flathub_popularity(base_url: &str) -> Result<PopularityCache, CoreError> {
    let base = base_url.trim_end_matches('/');
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
        .user_agent("flatstore/0.1")
        .build();

    let mut counts = HashMap::new();
    let mut page = 1usize;
    let mut total_pages = 1usize;

    while page <= total_pages && page <= MAX_PAGES {
        let url = format!("{base}/api/v2/collection/popular?page={page}&per_page={PER_PAGE}");
        let body = agent
            .get(&url)
            .call()
            .map_err(|e| CoreError::CommandFailed(format!("Flathub API request failed: {e}")))?
            .into_string()?;
        let parsed = parse_popular_page(&body)?;
        if page == 1 {
            total_pages = parsed.total_pages.min(MAX_PAGES);
        }
        for (id, count) in parsed.entries {
            counts.insert(id, count);
        }
        page += 1;
    }

    Ok(PopularityCache {
        fetched_at_unix: now_unix_secs(),
        counts,
    })
}

/// Applies monthly download counts onto matching `flathub` catalog entries.
pub fn apply_popularity(apps: &mut [AppEntry], counts: &HashMap<String, u64>) {
    for app in apps {
        if app.remote == "flathub" {
            app.monthly_downloads = counts.get(&app.id).copied();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppEntry, InstallScope, InstalledApp};

    #[test]
    fn parses_flathub_popular_page_json() {
        let json = r#"{
            "totalPages": 4,
            "hits": [
                {"app_id": "org.vinegarhq.Sober", "installs_last_month": 232238},
                {"app_id": "org.mozilla.firefox", "installs_last_month": 180500}
            ]
        }"#;
        let page = parse_popular_page(json).expect("valid json");
        assert_eq!(page.total_pages, 4);
        assert_eq!(page.entries.len(), 2);
        assert_eq!(page.entries[0], ("org.vinegarhq.Sober".into(), 232238));
        assert_eq!(page.entries[1], ("org.mozilla.firefox".into(), 180500));
    }

    #[test]
    fn saves_and_loads_cache_atomically_and_checks_ttl() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("nested/popularity.json");
        let mut counts = HashMap::new();
        counts.insert("org.mozilla.firefox".into(), 180_500);
        let cache = PopularityCache {
            fetched_at_unix: 1_000_000,
            counts,
        };
        save_cache_atomic(&path, &cache).expect("save");
        let loaded = load_cache(&path).expect("load");
        assert_eq!(loaded, cache);

        assert!(!is_stale(&loaded, 1_000_000 + 3600));
        assert!(!is_stale(&loaded, 1_000_000 + POPULARITY_TTL_SECS));
        assert!(is_stale(&loaded, 1_000_000 + POPULARITY_TTL_SECS + 1));
    }

    #[test]
    fn apply_popularity_sets_flathub_only_and_ignores_other_remotes() {
        let mut flathub_app = AppEntry::minimal_installed(InstalledApp {
            id: "org.mozilla.firefox".into(),
            name: "Firefox".into(),
            version: "130".into(),
            origin: "flathub".into(),
            scope: InstallScope::System,
            arch: "x86_64".into(),
            branch: "stable".into(),
            installed_size: None,
        });
        let mut beta_app = AppEntry::minimal_installed(InstalledApp {
            id: "org.mozilla.firefox".into(),
            name: "Firefox".into(),
            version: "131".into(),
            origin: "flathub-beta".into(),
            scope: InstallScope::System,
            arch: "x86_64".into(),
            branch: "beta".into(),
            installed_size: None,
        });

        let mut counts = HashMap::new();
        counts.insert("org.mozilla.firefox".into(), 180_500);

        let mut apps = vec![flathub_app.clone(), beta_app.clone()];
        apply_popularity(&mut apps, &counts);
        assert_eq!(apps[0].monthly_downloads, Some(180_500));
        assert_eq!(apps[1].monthly_downloads, None);

        flathub_app.monthly_downloads = Some(180_500);
        beta_app.monthly_downloads = None;
        assert_eq!(apps[0], flathub_app);
        assert_eq!(apps[1], beta_app);
    }
}
