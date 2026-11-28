use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::flatpak_cli::parse_permissions_ini;
use crate::model::{
    OverrideChange, OverrideGroup, OverrideState, OverrideSwitch, PermissionSection,
};
use crate::CoreError;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug)]
struct SwitchDef {
    key: &'static str,
    label: &'static str,
    group: OverrideGroup,
    ini_key: &'static str,
    token: &'static str,
}

const SWITCH_DEFS: &[SwitchDef] = &[
    SwitchDef {
        key: "network",
        label: "Network",
        group: OverrideGroup::NetworkIpc,
        ini_key: "shared",
        token: "network",
    },
    SwitchDef {
        key: "ipc",
        label: "IPC",
        group: OverrideGroup::NetworkIpc,
        ini_key: "shared",
        token: "ipc",
    },
    SwitchDef {
        key: "wayland",
        label: "Wayland",
        group: OverrideGroup::DisplayAudio,
        ini_key: "sockets",
        token: "wayland",
    },
    SwitchDef {
        key: "fallback-x11",
        label: "Fallback X11",
        group: OverrideGroup::DisplayAudio,
        ini_key: "sockets",
        token: "fallback-x11",
    },
    SwitchDef {
        key: "x11",
        label: "X11",
        group: OverrideGroup::DisplayAudio,
        ini_key: "sockets",
        token: "x11",
    },
    SwitchDef {
        key: "pulseaudio",
        label: "PulseAudio",
        group: OverrideGroup::DisplayAudio,
        ini_key: "sockets",
        token: "pulseaudio",
    },
    SwitchDef {
        key: "dri",
        label: "GPU / DRI",
        group: OverrideGroup::Hardware,
        ini_key: "devices",
        token: "dri",
    },
    SwitchDef {
        key: "all",
        label: "All Devices",
        group: OverrideGroup::Hardware,
        ini_key: "devices",
        token: "all",
    },
    SwitchDef {
        key: "home",
        label: "Home Directory",
        group: OverrideGroup::Filesystems,
        ini_key: "filesystems",
        token: "home",
    },
    SwitchDef {
        key: "xdg-download",
        label: "Downloads",
        group: OverrideGroup::Filesystems,
        ini_key: "filesystems",
        token: "xdg-download",
    },
    SwitchDef {
        key: "xdg-documents",
        label: "Documents",
        group: OverrideGroup::Filesystems,
        ini_key: "filesystems",
        token: "xdg-documents",
    },
    SwitchDef {
        key: "xdg-pictures",
        label: "Pictures",
        group: OverrideGroup::Filesystems,
        ini_key: "filesystems",
        token: "xdg-pictures",
    },
    SwitchDef {
        key: "xdg-videos",
        label: "Videos",
        group: OverrideGroup::Filesystems,
        ini_key: "filesystems",
        token: "xdg-videos",
    },
];

fn strip_fs_suffix(raw: &str) -> &str {
    for suffix in [":ro", ":rw", ":create"] {
        if let Some(stripped) = raw.strip_suffix(suffix) {
            return stripped;
        }
    }
    raw
}

fn parse_token_entry(raw: &str) -> (bool, &str) {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('!') {
        (true, strip_fs_suffix(rest.trim()))
    } else {
        (false, strip_fs_suffix(trimmed))
    }
}

fn find_switch(key: &str) -> Option<&'static SwitchDef> {
    SWITCH_DEFS.iter().find(|def| def.key == key)
}

fn eval_context_token(sections: &[PermissionSection], ini_key: &str, token: &str) -> Option<bool> {
    let mut state: Option<bool> = None;
    for sec in sections {
        if !sec.name.eq_ignore_ascii_case("Context") {
            continue;
        }
        for line in &sec.entries {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            if k.trim() != ini_key {
                continue;
            }
            for item in v.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                let (negated, base) = parse_token_entry(item);
                if base == token {
                    state = Some(!negated);
                }
            }
        }
    }
    state
}

/// Validates a Flatpak application ID before using it as an override filename.
pub fn validate_app_id(app_id: &str) -> Result<(), CoreError> {
    if app_id.is_empty()
        || app_id.starts_with('-')
        || app_id == "."
        || app_id == ".."
        || app_id.contains("..")
        || app_id.contains(['/', '\\', '\0'])
        || !app_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return Err(CoreError::InvalidInput(format!(
            "invalid Flatpak app id: {app_id:?}"
        )));
    }
    Ok(())
}

/// Validates a Flatpak ref (`app/id/arch/branch` or `id`) before passing to CLI.
pub fn validate_ref_id(ref_id: &str) -> Result<(), CoreError> {
    if ref_id.is_empty()
        || ref_id.starts_with('-')
        || ref_id == "."
        || ref_id == ".."
        || ref_id.contains("..")
        || ref_id.contains(['\\', '\0'])
        || !ref_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/'))
    {
        return Err(CoreError::InvalidInput(format!(
            "invalid Flatpak ref id: {ref_id:?}"
        )));
    }
    Ok(())
}

/// Builds 3-state permission switches combining base app permissions and local overrides.
pub fn build_override_switches(
    base_sections: &[PermissionSection],
    override_raw: Option<&str>,
) -> Vec<OverrideSwitch> {
    let override_sections = override_raw.map(parse_permissions_ini).unwrap_or_default();
    SWITCH_DEFS
        .iter()
        .map(|def| {
            let base_allowed =
                eval_context_token(base_sections, def.ini_key, def.token).unwrap_or(false);
            let state = match eval_context_token(&override_sections, def.ini_key, def.token) {
                Some(true) => OverrideState::Allow,
                Some(false) => OverrideState::Deny,
                None => OverrideState::Default,
            };
            OverrideSwitch {
                key: def.key,
                label: def.label,
                group: def.group,
                token: def.token,
                base_allowed,
                state,
            }
        })
        .collect()
}

/// Applies requested override changes to existing INI contents losslessly.
pub fn apply_override_changes(
    existing_raw: Option<&str>,
    changes: &[OverrideChange],
) -> Option<String> {
    let mut grouped: BTreeMap<&'static str, Vec<(&'static SwitchDef, OverrideState)>> =
        BTreeMap::new();
    for ch in changes {
        if let Some(def) = find_switch(ch.key) {
            let bucket = grouped.entry(def.ini_key).or_default();
            if let Some(existing) = bucket.iter_mut().find(|(d, _)| d.key == def.key) {
                existing.1 = ch.state;
            } else {
                bucket.push((def, ch.state));
            }
        }
    }

    if grouped.is_empty() {
        return existing_raw
            .filter(|s| s.lines().any(|l| !l.trim().is_empty()))
            .map(ToString::to_string);
    }

    // Parse existing text into ordered sections so unknown keys/sections/comments stay intact.
    let mut sections: Vec<(Option<String>, Vec<String>)> = vec![(None, Vec::new())];
    if let Some(raw) = existing_raw {
        for line in raw.lines() {
            let trimmed = line.trim();
            if let Some(name) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                sections.push((Some(name.trim().to_string()), Vec::new()));
            } else if let Some(last) = sections.last_mut() {
                last.1.push(line.to_string());
            }
        }
    }

    let ctx_idx = sections
        .iter()
        .position(|(name, _)| name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("Context")));

    let target_idx = match ctx_idx {
        Some(idx) => idx,
        None => {
            sections.push((Some("Context".to_string()), Vec::new()));
            sections.len() - 1
        }
    };

    {
        let lines = &mut sections[target_idx].1;
        for (ini_key, edits) in &grouped {
            let mut merged_tokens: Vec<String> = Vec::new();
            let mut first_pos: Option<usize> = None;
            let mut kept_lines: Vec<String> = Vec::with_capacity(lines.len());

            for line in lines.iter() {
                let trimmed = line.trim();
                let is_comment = trimmed.starts_with('#') || trimmed.starts_with(';');
                if !is_comment {
                    if let Some((k, v)) = trimmed.split_once('=') {
                        if k.trim() == *ini_key {
                            if first_pos.is_none() {
                                first_pos = Some(kept_lines.len());
                            }
                            for tok in v.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                                let (_, base) = parse_token_entry(tok);
                                if !edits.iter().any(|(def, _)| def.token == base) {
                                    merged_tokens.push(tok.to_string());
                                }
                            }
                            continue;
                        }
                    }
                }
                kept_lines.push(line.clone());
            }

            for (def, state) in edits {
                match state {
                    OverrideState::Allow => merged_tokens.push(def.token.to_string()),
                    OverrideState::Deny => merged_tokens.push(format!("!{}", def.token)),
                    OverrideState::Default => {}
                }
            }

            if !merged_tokens.is_empty() {
                let formatted = format!("{ini_key}={};", merged_tokens.join(";"));
                let insert_at = first_pos.unwrap_or_else(|| {
                    kept_lines
                        .iter()
                        .rposition(|l| !l.trim().is_empty())
                        .map_or(0, |p| p + 1)
                });
                kept_lines.insert(insert_at, formatted);
            }

            *lines = kept_lines;
        }
    }

    // Reassemble, dropping [Context] if it now contains zero non-blank lines.
    let mut out_lines: Vec<String> = Vec::new();
    for (name, lines) in sections {
        match name {
            None => out_lines.extend(lines),
            Some(sec_name) => {
                let has_content = lines.iter().any(|l| !l.trim().is_empty());
                if sec_name.eq_ignore_ascii_case("Context") && !has_content {
                    continue;
                }
                out_lines.push(format!("[{sec_name}]"));
                out_lines.extend(lines);
            }
        }
    }

    while out_lines.last().is_some_and(|l| l.trim().is_empty()) {
        out_lines.pop();
    }
    if out_lines.iter().all(|l| l.trim().is_empty()) {
        return None;
    }

    let mut result = out_lines.join("\n");
    result.push('\n');
    Some(result)
}

/// Atomically writes or deletes `~/.local/share/flatpak/overrides/<AppID>`.
pub fn save_override_changes(
    overrides_dir: &Path,
    app_id: &str,
    changes: &[OverrideChange],
) -> Result<Option<PathBuf>, CoreError> {
    validate_app_id(app_id)?;
    let path = overrides_dir.join(app_id);
    let existing = match std::fs::read_to_string(&path) {
        Ok(content) => Some(content),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err.into()),
    };

    let Some(updated) = apply_override_changes(existing.as_deref(), changes) else {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        return Ok(None);
    };

    std::fs::create_dir_all(overrides_dir)?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".{app_id}.tmp.{}.{seq}", std::process::id());
    let tmp_path = overrides_dir.join(tmp_name);
    {
        let mut file = std::fs::File::create(&tmp_path)?;
        file.write_all(updated.as_bytes())?;
        file.flush()?;
    }
    std::fs::rename(&tmp_path, &path)?;
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flatpak_cli::parse_permissions_ini;

    #[test]
    fn validates_app_id_against_path_traversal() {
        assert!(validate_app_id("org.example.App").is_ok());
        assert!(validate_app_id("app.zen_browser.zen").is_ok());
        assert!(validate_app_id("").is_err());
        assert!(validate_app_id(".").is_err());
        assert!(validate_app_id("..").is_err());
        assert!(validate_app_id("../etc/passwd").is_err());
        assert!(validate_app_id("org.example/App").is_err());
        assert!(validate_app_id("org.example\\App").is_err());
        assert!(validate_app_id("org..App").is_err());
    }

    #[test]
    fn builds_switches_handling_ro_rw_create_suffixes_and_base_permissions() {
        let base_ini = "\
[Context]
shared=network;ipc;
sockets=wayland;fallback-x11;
devices=dri;
filesystems=home:ro;xdg-documents:create;/mnt/media:rw;
";
        let base_sections = parse_permissions_ini(base_ini);
        let override_raw = "\
[Context]
shared=!network;
filesystems=home:rw;!xdg-download:ro;
";
        let switches = build_override_switches(&base_sections, Some(override_raw));
        let find = |k: &str| switches.iter().find(|s| s.key == k).unwrap().clone();

        let net = find("network");
        assert!(net.base_allowed);
        assert_eq!(net.state, OverrideState::Deny);

        let wayland = find("wayland");
        assert!(wayland.base_allowed);
        assert_eq!(wayland.state, OverrideState::Default);

        let home = find("home");
        assert!(home.base_allowed);
        assert_eq!(home.state, OverrideState::Allow);

        let docs = find("xdg-documents");
        assert!(docs.base_allowed);
        assert_eq!(docs.state, OverrideState::Default);

        let dl = find("xdg-download");
        assert!(!dl.base_allowed);
        assert_eq!(dl.state, OverrideState::Deny);
    }

    #[test]
    fn applies_changes_losslessly_stripping_old_suffixes_and_preserving_flatseal_sections() {
        let existing = "\
# Flatseal managed
[Context]
shared=network;
filesystems=home:ro;/mnt/extra:rw;xdg-documents:create;

[Session Bus Policy]
org.freedesktop.Notifications=talk

[Environment]
MOZ_ENABLE_WAYLAND=1
";
        let updated = apply_override_changes(
            Some(existing),
            &[
                OverrideChange {
                    key: "home",
                    state: OverrideState::Deny,
                },
                OverrideChange {
                    key: "network",
                    state: OverrideState::Default,
                },
                OverrideChange {
                    key: "wayland",
                    state: OverrideState::Allow,
                },
            ],
        )
        .expect("file should remain non-empty");

        assert!(updated.contains("# Flatseal managed"));
        assert!(updated.contains("[Session Bus Policy]"));
        assert!(updated.contains("org.freedesktop.Notifications=talk"));
        assert!(updated.contains("[Environment]"));
        assert!(updated.contains("MOZ_ENABLE_WAYLAND=1"));
        // Stripped old home:ro and replaced cleanly with !home without duplicating
        assert!(!updated.contains("home:ro"));
        assert!(updated.contains("filesystems=/mnt/extra:rw;xdg-documents:create;!home;"));
        // Preserved unrelated suffixes verbatim
        assert!(updated.contains("/mnt/extra:rw"));
        assert!(updated.contains("xdg-documents:create"));
        // network reset to Default removes shared= completely
        assert!(!updated.contains("shared="));
        assert!(updated.contains("sockets=wayland;"));
    }

    #[test]
    fn save_override_changes_writes_atomically_and_removes_file_when_empty() {
        let dir = tempfile::tempdir().unwrap();
        let app_id = "org.example.Demo";

        let path = save_override_changes(
            dir.path(),
            app_id,
            &[OverrideChange {
                key: "xdg-download",
                state: OverrideState::Allow,
            }],
        )
        .unwrap()
        .expect("path returned");
        assert!(path.is_file());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[Context]"));
        assert!(text.contains("filesystems=xdg-download;"));

        // Reset back to Default -> deletes file cleanly
        let after = save_override_changes(
            dir.path(),
            app_id,
            &[OverrideChange {
                key: "xdg-download",
                state: OverrideState::Default,
            }],
        )
        .unwrap();
        assert!(after.is_none());
        assert!(!path.exists());

        // No stray temp files remain
        let entries: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert!(entries.is_empty());
    }
}
