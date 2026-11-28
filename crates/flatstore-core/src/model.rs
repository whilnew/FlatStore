use std::path::PathBuf;

/// Installation scope of a Flatpak remote or application.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum InstallScope {
    System,
    User,
}

impl InstallScope {
    /// Short human-readable tag for UI display.
    pub fn short_label(&self) -> &'static str {
        match self {
            Self::System => "sys",
            Self::User => "user",
        }
    }

    /// Flatpak CLI flag corresponding to this scope.
    pub fn flatpak_flag(&self) -> &'static str {
        match self {
            Self::System => "--system",
            Self::User => "--user",
        }
    }
}

/// Unique identity key for a store entry across remotes and scopes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AppKey {
    pub id: String,
    pub remote: String,
    pub scope: InstallScope,
}

/// Configured Flatpak remote metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteInfo {
    pub name: String,
    pub title: String,
    pub scope: InstallScope,
}

/// Installed Flatpak application record from `flatpak list`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledApp {
    pub id: String,
    pub name: String,
    pub version: String,
    pub origin: String,
    pub scope: InstallScope,
    pub arch: String,
    pub branch: String,
}

/// Unified catalog entry combining AppStream metadata and installation state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub developer: Option<String>,
    pub license: Option<String>,
    pub homepage: Option<String>,
    pub latest_version: Option<String>,
    pub runtime: Option<String>,
    pub categories: Vec<String>,
    pub icon_name: Option<String>,
    pub icons_dir: Option<PathBuf>,
    pub remote: String,
    pub scope: InstallScope,
    pub verified: bool,
    pub monthly_downloads: Option<u64>,
    pub installed: Option<InstalledApp>,
}

impl AppEntry {
    /// Returns the unique `(id, remote, scope)` key for this entry.
    pub fn key(&self) -> AppKey {
        AppKey {
            id: self.id.clone(),
            remote: self.remote.clone(),
            scope: self.scope,
        }
    }

    /// Creates a minimal entry when an installed app is missing from AppStream cache.
    pub fn minimal_installed(app: InstalledApp) -> Self {
        Self {
            id: app.id.clone(),
            name: if app.name.is_empty() {
                app.id.clone()
            } else {
                app.name.clone()
            },
            summary: String::new(),
            description: String::new(),
            developer: None,
            license: None,
            homepage: None,
            latest_version: if app.version.is_empty() {
                None
            } else {
                Some(app.version.clone())
            },
            runtime: None,
            categories: Vec::new(),
            icon_name: None,
            icons_dir: None,
            remote: app.origin.clone(),
            scope: app.scope,
            verified: false,
            monthly_downloads: None,
            installed: Some(app),
        }
    }

    /// Resolves a local cached PNG icon path (`64x64` preferred, then `128x128`).
    pub fn resolve_icon_path(&self) -> Option<PathBuf> {
        let icons_dir = self.icons_dir.as_ref()?;
        let name = self.icon_name.as_deref()?;
        if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
            return None;
        }
        for subdir in ["64x64", "128x128"] {
            let candidate = icons_dir.join(subdir).join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }
}

/// One INI section of Flatpak permissions (e.g. `[Context]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionSection {
    pub name: String,
    pub entries: Vec<String>,
}

/// Read-only permission and override snapshot for an application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionReport {
    pub sections: Vec<PermissionSection>,
    pub override_path: Option<PathBuf>,
    pub override_raw: Option<String>,
}

/// Catalog filter mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterMode {
    All,
    Installed,
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn resolve_icon_path_prefers_64_then_128() {
        let tmp = tempfile::tempdir().unwrap();
        let icons = tmp.path().join("icons");
        std::fs::create_dir_all(icons.join("64x64")).unwrap();
        std::fs::create_dir_all(icons.join("128x128")).unwrap();
        let p128 = icons.join("128x128/app.test.App.png");
        std::fs::write(&p128, b"png128").unwrap();

        let mut entry = AppEntry::minimal_installed(InstalledApp {
            id: "app.test.App".into(),
            name: "Test".into(),
            version: "1.0".into(),
            origin: "flathub".into(),
            scope: InstallScope::System,
            arch: "x86_64".into(),
            branch: "stable".into(),
        });
        entry.icon_name = Some("app.test.App.png".into());
        entry.icons_dir = Some(icons.clone());

        assert_eq!(entry.resolve_icon_path().as_deref(), Some(p128.as_path()));

        let p64 = icons.join("64x64/app.test.App.png");
        std::fs::write(&p64, b"png64").unwrap();
        assert_eq!(entry.resolve_icon_path().as_deref(), Some(p64.as_path()));
    }
}
