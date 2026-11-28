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
    pub installed_size: Option<String>,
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
    pub download_size: Option<String>,
    pub installed_size: Option<String>,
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
            download_size: None,
            installed_size: app.installed_size.clone(),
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

    /// Formats download and/or installed size for the Detail metadata view.
    pub fn size_display(&self) -> Option<String> {
        let dl = self
            .download_size
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let inst = self
            .installed
            .as_ref()
            .and_then(|i| i.installed_size.as_deref())
            .or(self.installed_size.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        match (self.installed.is_some(), dl, inst) {
            (true, Some(d), Some(i)) => Some(format!("{i} installed ({d} download)")),
            (true, None, Some(i)) => Some(format!("{i} installed")),
            (false, Some(d), Some(i)) => Some(format!("{d} download / {i} installed")),
            (false, Some(d), None) => Some(format!("{d} download")),
            (false, None, Some(i)) => Some(format!("{i} installed")),
            (true, Some(d), None) => Some(format!("{d} download")),
            (_, None, None) => None,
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

/// Pending Flatpak application update record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingUpdate {
    pub id: String,
    pub ref_id: String,
    pub name: String,
    pub version: String,
    pub origin: String,
    pub scope: InstallScope,
}

/// Unused Flatpak runtime or extension reported by `flatpak uninstall --unused`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnusedRef {
    pub ref_id: String,
    pub name: String,
    pub scope: InstallScope,
}

/// Asynchronous lifecycle operation queued onto `flatstore-ops`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LifecycleOp {
    Install {
        app_id: String,
        remote: String,
        scope: InstallScope,
    },
    Uninstall {
        app_id: String,
        scope: InstallScope,
        delete_data: bool,
    },
    UpdateRef {
        app_id: String,
        ref_id: String,
        scope: InstallScope,
    },
    UpdateAll,
    CleanUnused,
}

impl LifecycleOp {
    /// Returns the application ID if this operation targets a single application.
    pub fn target_app_id(&self) -> Option<&str> {
        match self {
            Self::Install { app_id, .. }
            | Self::Uninstall { app_id, .. }
            | Self::UpdateRef { app_id, .. } => Some(app_id),
            Self::UpdateAll | Self::CleanUnused => None,
        }
    }

    /// Short human-readable action tag for UI badges and queue cards.
    pub fn short_label(&self) -> String {
        match self {
            Self::Install { scope, .. } => format!("Install ({})", scope.short_label()),
            Self::Uninstall {
                scope,
                delete_data: false,
                ..
            } => format!("Uninstall ({})", scope.short_label()),
            Self::Uninstall {
                scope,
                delete_data: true,
                ..
            } => format!("Uninstall ({}, +data)", scope.short_label()),
            Self::UpdateRef { scope, .. } => format!("Update ({})", scope.short_label()),
            Self::UpdateAll => "Update All".into(),
            Self::CleanUnused => "Clean Unused".into(),
        }
    }
}

/// Logical grouping for Flatpak override switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OverrideGroup {
    NetworkIpc,
    DisplayAudio,
    Hardware,
    Filesystems,
}

impl OverrideGroup {
    pub fn title(self) -> &'static str {
        match self {
            Self::NetworkIpc => "Network & IPC",
            Self::DisplayAudio => "Display & Audio",
            Self::Hardware => "Hardware",
            Self::Filesystems => "Filesystems",
        }
    }
}

/// Three-state Flatpak permission override setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverrideState {
    Default,
    Allow,
    Deny,
}

impl OverrideState {
    /// Cycles `Default -> Allow -> Deny -> Default`.
    pub fn cycle_next(self) -> Self {
        match self {
            Self::Default => Self::Allow,
            Self::Allow => Self::Deny,
            Self::Deny => Self::Default,
        }
    }

    /// Cycles backwards `Default -> Deny -> Allow -> Default`.
    pub fn cycle_prev(self) -> Self {
        match self {
            Self::Default => Self::Deny,
            Self::Allow => Self::Default,
            Self::Deny => Self::Allow,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Allow => "Allow",
            Self::Deny => "Deny",
        }
    }
}

/// Built-in 3-state permission toggle row derived from manifest defaults and user overrides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverrideSwitch {
    pub key: &'static str,
    pub label: &'static str,
    pub group: OverrideGroup,
    pub token: &'static str,
    pub base_allowed: bool,
    pub state: OverrideState,
}

/// Requested state update for one known override switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverrideChange {
    pub key: &'static str,
    pub state: OverrideState,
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
            installed_size: Some("441.9 MB".into()),
        });
        assert_eq!(
            entry.size_display().as_deref(),
            Some("441.9 MB installed")
        );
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
            installed_size: None,
        });
        entry.icon_name = Some("app.test.App.png".into());
        entry.icons_dir = Some(icons.clone());

        assert_eq!(entry.resolve_icon_path().as_deref(), Some(p128.as_path()));

        let p64 = icons.join("64x64/app.test.App.png");
        std::fs::write(&p64, b"png64").unwrap();
        assert_eq!(entry.resolve_icon_path().as_deref(), Some(p64.as_path()));
    }

    #[test]
    fn override_state_cycles_default_allow_deny() {
        let s = OverrideState::Default;
        let s = s.cycle_next();
        assert_eq!(s, OverrideState::Allow);
        let s = s.cycle_next();
        assert_eq!(s, OverrideState::Deny);
        let s = s.cycle_next();
        assert_eq!(s, OverrideState::Default);
    }

    #[test]
    fn lifecycle_op_labels_and_targets() {
        let inst = LifecycleOp::Install {
            app_id: "org.example.App".into(),
            remote: "flathub".into(),
            scope: InstallScope::User,
        };
        assert_eq!(inst.target_app_id(), Some("org.example.App"));
        assert_eq!(inst.short_label(), "Install (user)");

        let uninst = LifecycleOp::Uninstall {
            app_id: "org.example.App".into(),
            scope: InstallScope::System,
            delete_data: true,
        };
        assert_eq!(uninst.target_app_id(), Some("org.example.App"));
        assert_eq!(uninst.short_label(), "Uninstall (sys, +data)");

        let upd = LifecycleOp::UpdateRef {
            app_id: "com.discordapp.Discord".into(),
            ref_id: "app/com.discordapp.Discord/x86_64/stable".into(),
            scope: InstallScope::System,
        };
        assert_eq!(upd.target_app_id(), Some("com.discordapp.Discord"));
        assert_eq!(upd.short_label(), "Update (sys)");

        assert_eq!(LifecycleOp::UpdateAll.target_app_id(), None);
        assert_eq!(LifecycleOp::UpdateAll.short_label(), "Update All");
        assert_eq!(LifecycleOp::CleanUnused.short_label(), "Clean Unused");
    }
}
