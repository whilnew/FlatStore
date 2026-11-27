use std::path::{Path, PathBuf};
use std::process::Command;

use crate::model::{InstallScope, InstalledApp, PermissionReport, PermissionSection, RemoteInfo};
use crate::CoreError;

fn parse_scope(field: &str) -> InstallScope {
    if field
        .split([',', ';'])
        .any(|part| part.trim().eq_ignore_ascii_case("user"))
    {
        InstallScope::User
    } else {
        InstallScope::System
    }
}

/// Parses `LC_ALL=C flatpak remotes --columns=name,title,options`.
pub fn parse_remotes_tsv(output: &str) -> Vec<RemoteInfo> {
    output
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim_end_matches('\r');
            if trimmed.trim().is_empty() {
                return None;
            }
            let mut cols = trimmed.split('\t');
            let name = cols.next()?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            let title = cols.next().unwrap_or(&name).trim().to_string();
            let options = cols.next().unwrap_or("");
            Some(RemoteInfo {
                name,
                title,
                scope: parse_scope(options),
            })
        })
        .collect()
}

/// Parses `LC_ALL=C flatpak list --app --columns=application,name,version,origin,installation,arch,branch`.
pub fn parse_installed_tsv(output: &str) -> Vec<InstalledApp> {
    output
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim_end_matches('\r');
            if trimmed.trim().is_empty() {
                return None;
            }
            let cols: Vec<&str> = trimmed.split('\t').collect();
            let id = cols.first()?.trim();
            if id.is_empty() {
                return None;
            }
            let name = cols.get(1).copied().unwrap_or("").trim();
            let version = cols.get(2).copied().unwrap_or("").trim();
            let origin = cols.get(3).copied().unwrap_or("").trim();
            let installation = cols.get(4).copied().unwrap_or("system");
            let arch = cols.get(5).copied().unwrap_or("").trim();
            let branch = cols.get(6).copied().unwrap_or("").trim();
            Some(InstalledApp {
                id: id.to_string(),
                name: name.to_string(),
                version: version.to_string(),
                origin: origin.to_string(),
                scope: parse_scope(installation),
                arch: arch.to_string(),
                branch: branch.to_string(),
            })
        })
        .collect()
}

/// Parses INI-like output from `flatpak info --show-permissions`.
pub fn parse_permissions_ini(output: &str) -> Vec<PermissionSection> {
    let mut sections: Vec<PermissionSection> = Vec::new();
    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            sections.push(PermissionSection {
                name: name.trim().to_string(),
                entries: Vec::new(),
            });
        } else if let Some(current) = sections.last_mut() {
            current.entries.push(line.to_string());
        } else {
            sections.push(PermissionSection {
                name: "General".to_string(),
                entries: vec![line.to_string()],
            });
        }
    }
    sections
}

/// Returns `$XDG_DATA_HOME/flatpak/overrides` or `~/.local/share/flatpak/overrides`.
pub fn default_overrides_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .map(|base| base.join("flatpak/overrides"))
}

/// Reads a per-app Flatpak override file in read-only mode if it exists.
pub fn read_override_file(overrides_dir: &Path, app_id: &str) -> (Option<PathBuf>, Option<String>) {
    let path = overrides_dir.join(app_id);
    if !path.is_file() {
        return (None, None);
    }
    match std::fs::read_to_string(&path) {
        Ok(content) => (Some(path), Some(content)),
        Err(_) => (Some(path), None),
    }
}

fn run_flatpak(args: &[&str]) -> Result<String, CoreError> {
    let output = Command::new("flatpak").env("LC_ALL", "C").args(args).output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(CoreError::CommandFailed(if stderr.is_empty() {
            format!("flatpak {} exited with {}", args.join(" "), output.status)
        } else {
            stderr
        }));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Lists configured Flatpak remotes across system and user installations.
pub fn list_remotes() -> Result<Vec<RemoteInfo>, CoreError> {
    let stdout = run_flatpak(&["remotes", "--columns=name,title,options"])?;
    Ok(parse_remotes_tsv(&stdout))
}

/// Lists installed Flatpak applications across system and user installations.
pub fn list_installed_apps() -> Result<Vec<InstalledApp>, CoreError> {
    let stdout = run_flatpak(&[
        "list",
        "--app",
        "--columns=application,name,version,origin,installation,arch,branch",
    ])?;
    Ok(parse_installed_tsv(&stdout))
}

/// Inspects runtime permissions (when installed) and any existing local override file (read-only).
pub fn inspect_permissions(
    app_id: &str,
    scope: InstallScope,
    is_installed: bool,
    overrides_dir: Option<&Path>,
) -> Result<PermissionReport, CoreError> {
    let sections = if is_installed {
        let stdout = run_flatpak(&[
            "info",
            "--show-permissions",
            scope.flatpak_flag(),
            app_id,
        ])?;
        parse_permissions_ini(&stdout)
    } else {
        Vec::new()
    };

    let resolved_dir = overrides_dir
        .map(Path::to_path_buf)
        .or_else(default_overrides_dir);
    let (override_path, override_raw) = match resolved_dir.as_deref() {
        Some(dir) => read_override_file(dir, app_id),
        None => (None, None),
    };

    Ok(PermissionReport {
        sections,
        override_path,
        override_raw,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::InstallScope;

    #[test]
    fn parses_remotes_and_installed_tsv() {
        let remotes_out = "flathub\tFlathub\tsystem\nflathub-beta\tFlathub Beta\tuser,no-enumerate\n";
        let remotes = parse_remotes_tsv(remotes_out);
        assert_eq!(remotes.len(), 2);
        assert_eq!(remotes[0].name, "flathub");
        assert_eq!(remotes[0].title, "Flathub");
        assert_eq!(remotes[0].scope, InstallScope::System);
        assert_eq!(remotes[1].name, "flathub-beta");
        assert_eq!(remotes[1].scope, InstallScope::User);

        let installed_out = "app.zen_browser.zen\tZen\t1.24.3b\tflathub\tsystem\tx86_64\tstable\ncom.example.Tool\tTool\t0.1.0\tflathub-beta\tuser\tx86_64\tbeta\n";
        let installed = parse_installed_tsv(installed_out);
        assert_eq!(installed.len(), 2);
        assert_eq!(installed[0].id, "app.zen_browser.zen");
        assert_eq!(installed[0].scope, InstallScope::System);
        assert_eq!(installed[1].id, "com.example.Tool");
        assert_eq!(installed[1].scope, InstallScope::User);
        assert_eq!(installed[1].branch, "beta");
    }

    #[test]
    fn parses_permissions_ini_sections() {
        let ini = "\
[Context]
shared=ipc;network;
sockets=wayland;fallback-x11;

[Session Bus Policy]
org.freedesktop.FileManager1=talk

[Environment]
DICPATH=/usr/share/hunspell
";
        let sections = parse_permissions_ini(ini);
        assert_eq!(sections.len(), 3);
        assert_eq!(sections[0].name, "Context");
        assert_eq!(
            sections[0].entries,
            vec!["shared=ipc;network;", "sockets=wayland;fallback-x11;"]
        );
        assert_eq!(sections[1].name, "Session Bus Policy");
        assert_eq!(sections[2].name, "Environment");
    }

    #[test]
    fn inspect_permissions_for_uninstalled_app_skips_cli_and_reads_override() {
        let tmp = tempfile::tempdir().unwrap();
        let report_missing =
            inspect_permissions("org.example.App", InstallScope::System, false, Some(tmp.path()))
                .unwrap();
        assert!(report_missing.sections.is_empty());
        assert!(report_missing.override_raw.is_none());

        let ov_path = tmp.path().join("org.example.App");
        std::fs::write(&ov_path, "[Context]\nshared=network;\n").unwrap();
        let report_present =
            inspect_permissions("org.example.App", InstallScope::System, false, Some(tmp.path()))
                .unwrap();
        assert!(report_present.sections.is_empty());
        assert_eq!(report_present.override_path.as_deref(), Some(ov_path.as_path()));
        assert_eq!(
            report_present.override_raw.as_deref(),
            Some("[Context]\nshared=network;\n")
        );
    }
}
