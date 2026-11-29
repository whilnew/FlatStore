use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::model::{
    InstallScope, InstalledApp, LifecycleOp, OverrideChange, PendingUpdate, PermissionReport,
    PermissionSection, RemoteInfo, UnusedRef,
};
use crate::overrides::{save_override_changes, validate_app_id, validate_ref_id};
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

fn normalize_size(raw: &str) -> Option<String> {
    let cleaned = raw.replace('\u{00A0}', " ");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "?" {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Parses `LC_ALL=C flatpak list --app --columns=application,name,version,origin,installation,arch,branch,size`.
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
            let installed_size = cols.get(7).copied().and_then(normalize_size);
            Some(InstalledApp {
                id: id.to_string(),
                name: name.to_string(),
                version: version.to_string(),
                origin: origin.to_string(),
                scope: parse_scope(installation),
                arch: arch.to_string(),
                branch: branch.to_string(),
                installed_size,
            })
        })
        .collect()
}

/// Cached download and installed sizes keyed by `(app_id, origin, scope)`.
pub type RemoteSizeMap = HashMap<(String, String, InstallScope), (Option<String>, Option<String>)>;

/// Parses `LC_ALL=C flatpak remote-ls --cached --app <scope_flag> --columns=application,origin,download-size,installed-size`.
pub fn parse_remote_sizes_tsv(output: &str, scope: InstallScope, out: &mut RemoteSizeMap) {
    for line in output.lines() {
        let trimmed = line.trim_end_matches('\r');
        if trimmed.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('\t').collect();
        let Some(id) = cols.first().map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            continue;
        };
        let origin = cols.get(1).copied().unwrap_or("").trim();
        let download_size = cols.get(2).copied().and_then(normalize_size);
        let installed_size = cols.get(3).copied().and_then(normalize_size);
        out.entry((id.to_string(), origin.to_string(), scope))
            .or_insert((download_size, installed_size));
    }
}

/// Reads cached download and installed sizes for catalog apps without hitting the network.
pub fn list_remote_sizes() -> (RemoteSizeMap, Vec<String>) {
    let mut map = RemoteSizeMap::new();
    let mut warnings = Vec::new();
    for scope in [InstallScope::System, InstallScope::User] {
        match run_flatpak(&[
            "remote-ls",
            "--cached",
            "--app",
            scope.flatpak_flag(),
            "--columns=application,origin,download-size,installed-size",
        ]) {
            Ok(stdout) => parse_remote_sizes_tsv(&stdout, scope, &mut map),
            Err(err) => warnings.push(format!("flatpak remote-ls ({}): {err}", scope.short_label())),
        }
    }
    (map, warnings)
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
    if validate_app_id(app_id).is_err() {
        return (None, None);
    }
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
        "--columns=application,name,version,origin,installation,arch,branch,size",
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

/// Saves override changes to the overrides directory and returns the refreshed [`PermissionReport`].
pub fn save_and_inspect_permissions(
    app_id: &str,
    scope: InstallScope,
    is_installed: bool,
    changes: &[OverrideChange],
    overrides_dir: Option<&Path>,
) -> Result<PermissionReport, CoreError> {
    let dir = overrides_dir
        .map(Path::to_path_buf)
        .or_else(default_overrides_dir)
        .ok_or_else(|| {
            CoreError::CommandFailed("cannot resolve ~/.local/share/flatpak/overrides".into())
        })?;
    save_override_changes(&dir, app_id, changes)?;
    inspect_permissions(app_id, scope, is_installed, Some(&dir))
}

/// Parses `LC_ALL=C flatpak remote-ls --updates <scope_flag> --columns=application,name,version,origin,ref`.
pub fn parse_updates_tsv(output: &str, scope: InstallScope) -> Vec<PendingUpdate> {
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
            let name = cols.get(1).copied().unwrap_or(id).trim();
            let version = cols.get(2).copied().unwrap_or("").trim();
            let origin = cols.get(3).copied().unwrap_or("").trim();
            let ref_col = cols.get(4).copied().unwrap_or("").trim();
            Some(PendingUpdate {
                id: id.to_string(),
                ref_id: if ref_col.is_empty() {
                    id.to_string()
                } else {
                    ref_col.to_string()
                },
                name: if name.is_empty() {
                    id.to_string()
                } else {
                    name.to_string()
                },
                version: version.to_string(),
                origin: origin.to_string(),
                scope,
            })
        })
        .collect()
}

/// Queries available Flatpak updates across system and user installations.
pub fn list_updates() -> Result<Vec<PendingUpdate>, CoreError> {
    let mut updates = Vec::new();
    for scope in [InstallScope::System, InstallScope::User] {
        let stdout = run_flatpak(&[
            "remote-ls",
            "--updates",
            scope.flatpak_flag(),
            "--columns=application,name,version,origin,ref",
        ])?;
        updates.extend(parse_updates_tsv(&stdout, scope));
    }
    Ok(updates)
}

/// Parses `LC_ALL=C flatpak uninstall --unused` non-destructive preview output.
pub fn parse_unused_preview(output: &str, scope: InstallScope) -> Vec<UnusedRef> {
    let mut items = Vec::new();
    for raw in output.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.contains("Nothing unused to uninstall")
            || trimmed.starts_with("These runtimes")
            || trimmed.starts_with("Proceed with these changes")
            || trimmed.starts_with("ID")
        {
            continue;
        }
        // Rows look like: "1.  org.freedesktop.Platform.GL.default  23.08  r"
        let Some((num_part, rest)) = trimmed.split_once('.') else {
            continue;
        };
        if num_part.is_empty() || !num_part.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let cols: Vec<&str> = rest.split_whitespace().collect();
        let Some(&id_col) = cols.first() else {
            continue;
        };
        let branch_col = cols.get(1).copied().unwrap_or("");
        let ref_id = if branch_col.is_empty() {
            id_col.to_string()
        } else {
            format!("{id_col}/{branch_col}")
        };
        items.push(UnusedRef {
            ref_id,
            name: id_col.to_string(),
            scope,
        });
    }
    items
}

/// Non-destructively previews unused runtimes and extensions across system and user scopes.
pub fn preview_unused() -> Result<Vec<UnusedRef>, CoreError> {
    let mut all = Vec::new();
    for scope in [InstallScope::System, InstallScope::User] {
        let mut child = Command::new("flatpak")
            .env("LC_ALL", "C")
            .args(["uninstall", "--unused", scope.flatpak_flag()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(b"n\n");
        }
        let output = child.wait_with_output()?;
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let parsed = parse_unused_preview(&combined, scope);
        if parsed.is_empty()
            && !output.status.success()
            && !combined.contains("Nothing unused to uninstall")
        {
            let err_msg = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(CoreError::CommandFailed(if err_msg.is_empty() {
                format!("flatpak uninstall --unused failed with {}", output.status)
            } else {
                err_msg
            }));
        }
        all.extend(parsed);
    }
    Ok(all)
}

/// Extracts the most recent `0..=100` percentage from a CLI output chunk/line.
pub fn parse_progress_percent(line: &str) -> Option<u8> {
    for word in line.split_whitespace().rev() {
        if let Some(num) = word.strip_suffix('%') {
            if let Ok(pct) = num.trim_matches(|c: char| !c.is_ascii_digit()).parse::<u8>() {
                if pct <= 100 {
                    return Some(pct);
                }
            }
        }
    }
    None
}

/// Builds sanitized CLI arguments for a [`LifecycleOp`].
pub fn lifecycle_args(op: &LifecycleOp) -> Result<Vec<String>, CoreError> {
    match op {
        LifecycleOp::Install {
            app_id,
            remote,
            scope,
        } => {
            validate_app_id(app_id)?;
            let remote_trimmed = remote.trim();
            if remote_trimmed.is_empty() || remote_trimmed.starts_with('-') {
                return Err(CoreError::InvalidInput(format!(
                    "invalid remote name: {remote:?}"
                )));
            }
            Ok(vec![
                "install".into(),
                "-y".into(),
                "--noninteractive".into(),
                scope.flatpak_flag().into(),
                remote.clone(),
                app_id.clone(),
            ])
        }
        LifecycleOp::Uninstall {
            app_id,
            scope,
            delete_data,
        } => {
            validate_app_id(app_id)?;
            let mut args = vec!["uninstall".into(), "-y".into(), "--noninteractive".into()];
            if *delete_data {
                args.push("--delete-data".into());
            }
            args.push(scope.flatpak_flag().into());
            args.push(app_id.clone());
            Ok(args)
        }
        LifecycleOp::UpdateRef { ref_id, scope, .. } => {
            validate_ref_id(ref_id)?;
            Ok(vec![
                "update".into(),
                "-y".into(),
                "--noninteractive".into(),
                scope.flatpak_flag().into(),
                ref_id.clone(),
            ])
        }
        LifecycleOp::UpdateAll => Ok(vec!["update".into(), "-y".into(), "--noninteractive".into()]),
        LifecycleOp::CleanUnused => Ok(vec![
            "uninstall".into(),
            "-y".into(),
            "--noninteractive".into(),
            "--unused".into(),
        ]),
    }
}

fn spawn_stream_reader<R: Read + Send + 'static>(
    mut reader: R,
    tx: mpsc::Sender<String>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buf = [0u8; 512];
        let mut line = Vec::<u8>::new();
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    for &b in &buf[..n] {
                        if b == b'\r' || b == b'\n' {
                            if !line.is_empty() {
                                let text = String::from_utf8_lossy(&line).trim().to_string();
                                if !text.is_empty() {
                                    let _ = tx.send(text);
                                }
                                line.clear();
                            }
                        } else {
                            line.push(b);
                        }
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        if !line.is_empty() {
            let text = String::from_utf8_lossy(&line).trim().to_string();
            if !text.is_empty() {
                let _ = tx.send(text);
            }
        }
    })
}

/// Executes a Flatpak lifecycle command while streaming `\r`/`\n` progress updates.
pub fn run_lifecycle_op<F>(op: &LifecycleOp, on_progress: F) -> Result<(), CoreError>
where
    F: FnMut(&str, Option<u8>),
{
    let never_cancel = AtomicBool::new(false);
    run_lifecycle_op_cancellable(op, &never_cancel, on_progress)
}

/// Executes a Flatpak lifecycle command, aborting gracefully with `SIGINT` when `cancel_flag` is set.
pub fn run_lifecycle_op_cancellable<F>(
    op: &LifecycleOp,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> Result<(), CoreError>
where
    F: FnMut(&str, Option<u8>),
{
    let args = lifecycle_args(op)?;
    let mut child = Command::new("flatpak")
        .env("LC_ALL", "C")
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let (tx, rx) = mpsc::channel::<String>();
    let t_out = child.stdout.take().map(|r| spawn_stream_reader(r, tx.clone()));
    let t_err = child.stderr.take().map(|r| spawn_stream_reader(r, tx.clone()));
    drop(tx);

    let mut recent_lines: Vec<String> = Vec::new();
    let mut sent_sigint_at: Option<Instant> = None;
    let mut sent_sigterm = false;

    loop {
        match rx.recv_timeout(Duration::from_millis(60)) {
            Ok(line) => {
                let pct = parse_progress_percent(&line);
                on_progress(&line, pct);
                if recent_lines.len() >= 8 {
                    recent_lines.remove(0);
                }
                recent_lines.push(line);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        if cancel_flag.load(Ordering::Acquire) {
            let pid = child.id().to_string();
            if sent_sigint_at.is_none() {
                let _ = Command::new("kill").args(["-INT", &pid]).status();
                sent_sigint_at = Some(Instant::now());
            } else if !sent_sigterm
                && sent_sigint_at.is_some_and(|t| t.elapsed() >= Duration::from_secs(2))
            {
                let _ = Command::new("kill").args(["-TERM", &pid]).status();
                sent_sigterm = true;
            }
        }
    }

    if let Some(h) = t_out {
        let _ = h.join();
    }
    if let Some(h) = t_err {
        let _ = h.join();
    }

    let status = child.wait()?;
    if cancel_flag.load(Ordering::Acquire) {
        return Ok(());
    }
    if !status.success() {
        let detail = recent_lines
            .last()
            .cloned()
            .unwrap_or_else(|| format!("flatpak {} exited with {status}", args.join(" ")));
        return Err(CoreError::CommandFailed(detail));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{InstallScope, LifecycleOp};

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

        let installed_out = "app.zen_browser.zen\tZen\t1.24.3b\tflathub\tsystem\tx86_64\tstable\t441.9\u{00A0}MB\ncom.example.Tool\tTool\t0.1.0\tflathub-beta\tuser\tx86_64\tbeta\n";
        let installed = parse_installed_tsv(installed_out);
        assert_eq!(installed.len(), 2);
        assert_eq!(installed[0].id, "app.zen_browser.zen");
        assert_eq!(installed[0].scope, InstallScope::System);
        assert_eq!(installed[0].installed_size.as_deref(), Some("441.9 MB"));
        assert_eq!(installed[1].id, "com.example.Tool");
        assert_eq!(installed[1].scope, InstallScope::User);
        assert_eq!(installed[1].branch, "beta");
        assert_eq!(installed[1].installed_size, None);

        let mut sizes = RemoteSizeMap::new();
        parse_remote_sizes_tsv(
            "org.gimp.GIMP\tflathub\t210.4\u{00A0}MB\t540.2\u{00A0}MB\n",
            InstallScope::System,
            &mut sizes,
        );
        assert_eq!(
            sizes.get(&("org.gimp.GIMP".into(), "flathub".into(), InstallScope::System)),
            Some(&(Some("210.4 MB".into()), Some("540.2 MB".into())))
        );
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

    #[test]
    fn parses_updates_tsv_across_scopes() {
        let sys_out = "org.mozilla.firefox\tFirefox\t133.0\tflathub\tapp/org.mozilla.firefox/x86_64/stable\norg.gnome.Platform\tGNOME Application Platform version 51\t\tflathub\truntime/org.gnome.Platform/x86_64/51\n";
        let user_out = "com.example.Beta\tBeta Tool\t0.2\tflathub-beta\n";
        let mut updates = parse_updates_tsv(sys_out, InstallScope::System);
        updates.extend(parse_updates_tsv(user_out, InstallScope::User));
        assert_eq!(updates.len(), 3);
        assert_eq!(updates[0].id, "org.mozilla.firefox");
        assert_eq!(updates[0].ref_id, "app/org.mozilla.firefox/x86_64/stable");
        assert_eq!(updates[0].version, "133.0");
        assert_eq!(updates[0].scope, InstallScope::System);
        assert_eq!(updates[1].id, "org.gnome.Platform");
        assert_eq!(updates[1].ref_id, "runtime/org.gnome.Platform/x86_64/51");
        assert_eq!(updates[2].id, "com.example.Beta");
        assert_eq!(updates[2].ref_id, "com.example.Beta");
        assert_eq!(updates[2].scope, InstallScope::User);
    }

    #[test]
    fn parses_unused_preview_ignoring_pinned_and_empty_notices() {
        assert!(parse_unused_preview("Nothing unused to uninstall.\n", InstallScope::System).is_empty());

        let sample = "\
These runtimes in installation 'system' are pinned and won't be removed; see flatpak-pin(1):
  runtime/org.kde.Platform/x86_64/6.8
        ID                                             Branch                Op
 1.     org.freedesktop.Platform.GL.default            23.08                 r
 2.     org.gnome.Platform.Locale                      45                    r

Proceed with these changes to the system installation? [y/N]:
";
        let unused = parse_unused_preview(sample, InstallScope::System);
        assert_eq!(unused.len(), 2);
        assert_eq!(unused[0].ref_id, "org.freedesktop.Platform.GL.default/23.08");
        assert_eq!(unused[0].name, "org.freedesktop.Platform.GL.default");
        assert_eq!(unused[0].scope, InstallScope::System);
        assert_eq!(unused[1].ref_id, "org.gnome.Platform.Locale/45");
    }

    #[test]
    fn parses_progress_percent_from_cr_and_nl_lines() {
        assert_eq!(parse_progress_percent("Downloading: 42%  3.1 MB/s"), Some(42));
        assert_eq!(parse_progress_percent("100% done"), Some(100));
        assert_eq!(parse_progress_percent("Installing app..."), None);
        assert_eq!(parse_progress_percent("140%"), None);
    }

    #[test]
    fn lifecycle_args_map_scopes_and_delete_data() {
        assert_eq!(
            lifecycle_args(&LifecycleOp::Install {
                app_id: "org.example.App".into(),
                remote: "flathub".into(),
                scope: InstallScope::User,
            })
            .unwrap(),
            vec![
                "install",
                "-y",
                "--noninteractive",
                "--user",
                "flathub",
                "org.example.App"
            ]
        );
        assert_eq!(
            lifecycle_args(&LifecycleOp::Uninstall {
                app_id: "org.example.App".into(),
                scope: InstallScope::System,
                delete_data: true,
            })
            .unwrap(),
            vec![
                "uninstall",
                "-y",
                "--noninteractive",
                "--delete-data",
                "--system",
                "org.example.App"
            ]
        );
        assert_eq!(
            lifecycle_args(&LifecycleOp::UpdateRef {
                app_id: "org.example.App".into(),
                ref_id: "app/org.example.App/x86_64/stable".into(),
                scope: InstallScope::System,
            })
            .unwrap(),
            vec![
                "update",
                "-y",
                "--noninteractive",
                "--system",
                "app/org.example.App/x86_64/stable"
            ]
        );
        assert_eq!(
            lifecycle_args(&LifecycleOp::UpdateAll).unwrap(),
            vec!["update", "-y", "--noninteractive"]
        );
        assert_eq!(
            lifecycle_args(&LifecycleOp::CleanUnused).unwrap(),
            vec!["uninstall", "-y", "--noninteractive", "--unused"]
        );
    }

    #[test]
    fn save_and_inspect_permissions_updates_override_in_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let report = save_and_inspect_permissions(
            "org.example.App",
            InstallScope::User,
            false,
            &[crate::model::OverrideChange {
                key: "network",
                state: crate::model::OverrideState::Deny,
            }],
            Some(tmp.path()),
        )
        .unwrap();
        assert!(report
            .override_raw
            .as_deref()
            .unwrap()
            .contains("shared=!network;"));
    }
}
