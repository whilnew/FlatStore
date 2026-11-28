use crate::model::{AppEntry, FilterMode};

/// Filters and ranks indices into `apps` without cloning `AppEntry` records.
pub fn filter_apps(apps: &[AppEntry], query: &str, mode: FilterMode) -> Vec<usize> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();

    let mut ranked: Vec<(u8, String, &str, usize)> = Vec::new();

    for (idx, app) in apps.iter().enumerate() {
        if mode == FilterMode::Installed && app.installed.is_none() {
            continue;
        }

        let name_lc = app.name.to_lowercase();
        if tokens.is_empty() {
            ranked.push((0, name_lc, app.id.as_str(), idx));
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
            ranked.push((best_tier, name_lc, app.id.as_str(), idx));
        }
    }

    ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(b.2)));
    ranked.into_iter().map(|(_, _, _, idx)| idx).collect()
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
            runtime: None,
            categories: Vec::new(),
            icon_name: None,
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
}
