use std::collections::HashMap;

use crate::model::{AppEntry, AppKey, InstalledApp};

/// Merges AppStream catalog entries with installed Flatpak apps, keyed by `(id, remote, scope)`.
///
/// If an installed app has no AppStream entry in its exact `(id, origin, scope)` but matches
/// `(id, origin)` in another scope, it inherits metadata from that AppStream entry rather than
/// falling back to a metadata-less stub.
pub fn merge_catalog(mut appstream_apps: Vec<AppEntry>, installed: Vec<InstalledApp>) -> Vec<AppEntry> {
    let mut exact_index: HashMap<AppKey, usize> = HashMap::with_capacity(appstream_apps.len());
    let mut remote_index: HashMap<(String, String), usize> =
        HashMap::with_capacity(appstream_apps.len());

    for (idx, entry) in appstream_apps.iter().enumerate() {
        exact_index.insert(entry.key(), idx);
        remote_index
            .entry((entry.id.clone(), entry.remote.clone()))
            .or_insert(idx);
    }

    let mut extra_entries = Vec::new();
    for inst in installed {
        let exact_key = AppKey {
            id: inst.id.clone(),
            remote: inst.origin.clone(),
            scope: inst.scope,
        };
        if let Some(&idx) = exact_index.get(&exact_key) {
            if appstream_apps[idx].installed_size.is_none() {
                appstream_apps[idx].installed_size = inst.installed_size.clone();
            }
            appstream_apps[idx].installed = Some(inst);
            continue;
        }

        if let Some(&template_idx) = remote_index.get(&(inst.id.clone(), inst.origin.clone())) {
            let mut cloned = appstream_apps[template_idx].clone();
            cloned.scope = inst.scope;
            if inst.installed_size.is_some() {
                cloned.installed_size = inst.installed_size.clone();
            }
            cloned.installed = Some(inst);
            extra_entries.push(cloned);
        } else {
            extra_entries.push(AppEntry::minimal_installed(inst));
        }
    }

    appstream_apps.extend(extra_entries);
    appstream_apps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppEntry, AppKey, InstallScope, InstalledApp};

    fn sample_entry(id: &str, remote: &str, scope: InstallScope, summary: &str) -> AppEntry {
        AppEntry {
            id: id.into(),
            name: format!("Name {id}"),
            summary: summary.into(),
            description: format!("Desc {id}"),
            developer: Some("Dev".into()),
            license: None,
            homepage: None,
            latest_version: Some("1.0.0".into()),
            download_size: None,
            installed_size: None,
            runtime: None,
            categories: Vec::new(),
            icon_name: None,
            icons_dir: None,
            remote: remote.into(),
            scope,
            verified: false,
            monthly_downloads: None,
            installed: None,
        }
    }

    #[test]
    fn merge_catalog_keeps_distinct_keys_and_enriches_cross_scope_install() {
        let appstream = vec![
            sample_entry("app.foo", "flathub", InstallScope::System, "Rich summary"),
            sample_entry("app.foo", "flathub-beta", InstallScope::System, "Beta summary"),
        ];
        let installed = vec![
            InstalledApp {
                id: "app.foo".into(),
                name: "Foo".into(),
                version: "1.0.0".into(),
                origin: "flathub".into(),
                scope: InstallScope::User,
                arch: "x86_64".into(),
                branch: "stable".into(),
                installed_size: None,
            },
            InstalledApp {
                id: "org.sideload.App".into(),
                name: "Sideload".into(),
                version: "0.2.0".into(),
                origin: "local".into(),
                scope: InstallScope::User,
                arch: "x86_64".into(),
                branch: "master".into(),
                installed_size: None,
            },
        ];

        let merged = merge_catalog(appstream, installed);
        assert_eq!(merged.len(), 4);

        let sys_flathub = merged
            .iter()
            .find(|a| {
                a.key()
                    == AppKey {
                        id: "app.foo".into(),
                        remote: "flathub".into(),
                        scope: InstallScope::System,
                    }
            })
            .unwrap();
        assert!(sys_flathub.installed.is_none());

        let sys_beta = merged
            .iter()
            .find(|a| {
                a.key()
                    == AppKey {
                        id: "app.foo".into(),
                        remote: "flathub-beta".into(),
                        scope: InstallScope::System,
                    }
            })
            .unwrap();
        assert!(sys_beta.installed.is_none());

        let user_flathub = merged
            .iter()
            .find(|a| {
                a.key()
                    == AppKey {
                        id: "app.foo".into(),
                        remote: "flathub".into(),
                        scope: InstallScope::User,
                    }
            })
            .unwrap();
        assert!(user_flathub.installed.is_some());
        assert_eq!(user_flathub.summary, "Rich summary");
        assert_eq!(user_flathub.description, "Desc app.foo");

        let sideload = merged
            .iter()
            .find(|a| {
                a.key()
                    == AppKey {
                        id: "org.sideload.App".into(),
                        remote: "local".into(),
                        scope: InstallScope::User,
                    }
            })
            .unwrap();
        assert!(sideload.installed.is_some());
        assert_eq!(sideload.name, "Sideload");
    }
}
