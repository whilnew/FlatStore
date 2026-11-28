use crate::model::{AppEntry, FilterMode, InstallScope};

struct RankEntry<'a> {
    tier: u8,
    has_downloads: bool,
    downloads: u64,
    verified: bool,
    name_lc: String,
    id: &'a str,
    remote: &'a str,
    scope: InstallScope,
    idx: usize,
}

/// Filters and ranks indices into `apps` without cloning `AppEntry` records.
///
/// Home (`query` empty) sorts by monthly downloads descending, then verified status descending,
/// then name ascending. Non-empty queries preserve relevance tiers first and apply the same
/// downloads/verified/name order within each tier.
pub fn filter_apps(apps: &[AppEntry], query: &str, mode: FilterMode) -> Vec<usize> {
    filter_apps_with_category(apps, query, mode, None)
}

/// Filters and ranks indices into `apps`, optionally restricting to an AppStream category.
pub fn filter_apps_with_category(
    apps: &[AppEntry],
    query: &str,
    mode: FilterMode,
    category: Option<&str>,
) -> Vec<usize> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let cat_lc = category.map(|c| c.trim().to_lowercase()).filter(|c| !c.is_empty());

    let mut ranked: Vec<RankEntry<'_>> = Vec::new();

    for (idx, app) in apps.iter().enumerate() {
        if mode == FilterMode::Installed && app.installed.is_none() {
            continue;
        }
        if let Some(ref wanted_cat) = cat_lc {
            let has_cat = app
                .categories
                .iter()
                .any(|c| c.eq_ignore_ascii_case(wanted_cat));
            if !has_cat {
                continue;
            }
        }

        let name_lc = app.name.to_lowercase();
        let has_downloads = app.monthly_downloads.is_some();
        let downloads = app.monthly_downloads.unwrap_or(0);

        if tokens.is_empty() {
            ranked.push(RankEntry {
                tier: 0,
                has_downloads,
                downloads,
                verified: app.verified,
                name_lc,
                id: app.id.as_str(),
                remote: app.remote.as_str(),
                scope: app.scope,
                idx,
            });
            continue;
        }

        let id_lc = app.id.to_lowercase();
        let summary_lc = app.summary.to_lowercase();

        let mut best_tier = u8::MAX;
        let mut all_match = true;
        for tok in &tokens {
            let tier = if name_lc.starts_with(tok.as_str()) {
                0
            } else if name_lc.contains(tok.as_str()) {
                1
            } else if id_lc.contains(tok.as_str()) {
                2
            } else if summary_lc.contains(tok.as_str()) {
                3
            } else {
                all_match = false;
                break;
            };
            best_tier = best_tier.min(tier);
        }

        if all_match {
            ranked.push(RankEntry {
                tier: best_tier,
                has_downloads,
                downloads,
                verified: app.verified,
                name_lc,
                id: app.id.as_str(),
                remote: app.remote.as_str(),
                scope: app.scope,
                idx,
            });
        }
    }

    ranked.sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| b.has_downloads.cmp(&a.has_downloads))
            .then_with(|| b.downloads.cmp(&a.downloads))
            .then_with(|| b.verified.cmp(&a.verified))
            .then_with(|| a.name_lc.cmp(&b.name_lc))
            .then_with(|| a.id.cmp(b.id))
            .then_with(|| a.remote.cmp(b.remote))
            .then_with(|| a.scope.cmp(&b.scope))
    });
    ranked.into_iter().map(|r| r.idx).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppEntry, FilterMode, InstallScope, InstalledApp};

    fn entry(id: &str, name: &str, summary: &str, installed: bool) -> AppEntry {
        AppEntry {
            id: id.into(),
            name: name.into(),
            summary: summary.into(),
            description: String::new(),
            developer: None,
            license: None,
            homepage: None,
            latest_version: None,
            download_size: None,
            installed_size: None,
            runtime: None,
            categories: Vec::new(),
            icon_name: None,
            icons_dir: None,
            remote: "flathub".into(),
            scope: InstallScope::System,
            verified: false,
            monthly_downloads: None,
            installed: if installed {
                Some(InstalledApp {
                    id: id.into(),
                    name: name.into(),
                    version: "1.0".into(),
                    origin: "flathub".into(),
                    scope: InstallScope::System,
                    arch: "x86_64".into(),
                    branch: "stable".into(),
                    installed_size: None,
                })
            } else {
                None
            },
        }
    }

    #[test]
    fn filter_apps_respects_mode_tokens_and_ranking() {
        let apps = vec![
            entry("org.summary.Match", "Alpha", "Great zen editor", false),
            entry("app.zen_browser.zen", "BrowserX", "Fast web browser", true),
            entry("org.other.App", "My Zen Tool", "Utility", false),
            entry("org.prefix.App", "Zenith", "Note app", true),
        ];

        // Empty query -> alphabetical over All
        let all_sorted = filter_apps(&apps, "", FilterMode::All);
        assert_eq!(all_sorted, vec![0, 1, 2, 3]);

        // Empty query -> Installed only
        let inst_only = filter_apps(&apps, "", FilterMode::Installed);
        assert_eq!(inst_only, vec![1, 3]);

        // Multi-token across name + summary/id
        let multi = filter_apps(&apps, "zen browser", FilterMode::All);
        assert_eq!(multi, vec![1]);

        // Ranking for "zen": name prefix ("Zenith") < name substring ("My Zen Tool") < id ("app.zen_browser.zen") < summary ("Alpha")
        let ranked = filter_apps(&apps, "zen", FilterMode::All);
        assert_eq!(ranked, vec![3, 2, 1, 0]);
    }

    #[test]
    fn filter_apps_sorts_home_and_search_tiers_by_downloads_then_verified() {
        let mut a = entry("org.alpha.App", "Alpha", "Plain", false);
        a.monthly_downloads = None;
        a.verified = false;

        let mut b = entry("org.zebra.App", "Zebra", "Plain", false);
        b.monthly_downloads = None;
        b.verified = true;

        let mut c = entry("org.zen.Low", "ZenLow", "Tool", false);
        c.monthly_downloads = Some(100);

        let mut d = entry("org.zen.High", "ZenHigh", "Tool", false);
        d.monthly_downloads = Some(5000);

        let mut e = entry("org.sub.Mega", "Super Zen Mega", "Popular", false);
        e.monthly_downloads = Some(999_999);

        let apps = vec![a, b, c, d, e];

        // Home: downloads DESC -> verified DESC -> name ASC
        assert_eq!(filter_apps(&apps, "", FilterMode::All), vec![4, 3, 2, 1, 0]);

        // Search "zen": name prefix tier (3, 2) ahead of name substring tier (4),
        // and within prefix tier, 5000 downloads (3) beats 100 downloads (2)
        assert_eq!(
            filter_apps(&apps, "zen", FilterMode::All),
            vec![3, 2, 4]
        );
    }

    #[test]
    fn filter_apps_with_category_filters_case_insensitively_and_preserves_popularity() {
        let mut g1 = entry("org.game.One", "GameOne", "Fun", false);
        g1.categories = vec!["Game".into(), "ActionGame".into()];
        g1.monthly_downloads = Some(100);

        let mut g2 = entry("org.game.Two", "GameTwo", "More fun", false);
        g2.categories = vec!["Game".into()];
        g2.monthly_downloads = Some(500);

        let mut dev = entry("org.dev.Ide", "Code", "Editor", true);
        dev.categories = vec!["Development".into()];
        dev.monthly_downloads = Some(9_000);

        let apps = vec![g1, g2, dev];

        assert_eq!(
            filter_apps_with_category(&apps, "", FilterMode::All, Some("game")),
            vec![1, 0]
        );
        assert_eq!(
            filter_apps_with_category(&apps, "one", FilterMode::All, Some("Game")),
            vec![0]
        );
        assert_eq!(
            filter_apps_with_category(&apps, "", FilterMode::Installed, Some("Game")),
            Vec::<usize>::new()
        );
    }
}
