use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::appstream::{default_roots, load_appstream_catalog};
use crate::catalog::merge_catalog;
use crate::flatpak_cli::{
    inspect_permissions, list_installed_apps, list_remote_sizes, list_remotes, list_updates,
    preview_unused, run_lifecycle_op, run_lifecycle_op_cancellable, save_and_inspect_permissions,
};
use crate::model::{
    AppEntry, InstallScope, LifecycleOp, OverrideChange, PendingUpdate, PermissionReport,
    RemoteInfo, UnusedRef,
};
use crate::popularity::{
    apply_popularity, default_cache_path, fetch_flathub_popularity, is_stale, load_cache,
    now_unix_secs, save_cache_atomic, FLATHUB_API_BASE,
};
use crate::CoreError;

/// Commands sent from a UI frontend to the background workers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkerCommand {
    LoadCatalog,
    LoadPermissions {
        app_id: String,
        scope: InstallScope,
        is_installed: bool,
    },
    CheckUpdates,
    CheckUnused,
    EnqueueOp {
        task_id: u64,
        op: LifecycleOp,
    },
    CancelOp {
        task_id: u64,
    },
    SaveOverrides {
        app_id: String,
        scope: InstallScope,
        is_installed: bool,
        changes: Vec<OverrideChange>,
    },
    FetchPromoIcon,
    Shutdown,
}

/// Events emitted asynchronously by the background workers.
#[derive(Clone, Debug)]
pub enum WorkerEvent {
    LoadingStarted,
    CatalogLoaded {
        apps: Vec<AppEntry>,
        remotes: Vec<RemoteInfo>,
        warnings: Vec<String>,
    },
    PopularityUpdated(HashMap<String, u64>),
    PermissionsLoaded {
        app_id: String,
        scope: InstallScope,
        report: Result<PermissionReport, String>,
    },
    CatalogFailed(String),
    UpdatesLoaded(Result<Vec<PendingUpdate>, String>),
    UnusedLoaded(Result<Vec<UnusedRef>, String>),
    OpStarted {
        task_id: u64,
    },
    OpProgress {
        task_id: u64,
        line: String,
        percent: Option<u8>,
    },
    OpFinished {
        task_id: u64,
        ok: bool,
        summary: String,
    },
    OpCancelled {
        task_id: u64,
        summary: String,
    },
    OverridesSaved {
        app_id: String,
        scope: InstallScope,
        result: Result<PermissionReport, String>,
    },
    PromoIconReady(PathBuf),
}

pub const AUR_STORE_ICON_URL: &str =
    "https://raw.githubusercontent.com/TheFarNickel/AUR-store/refs/heads/main/assets/aur-store.png";

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Returns the cache path for the AUR-Store promo icon if `$XDG_CACHE_HOME` or `$HOME` is set.
pub fn default_promo_icon_cache_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".cache"))
        })?;
    Some(base.join("flatstore").join("aur-store.png"))
}

fn is_valid_png_file(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut header = [0u8; 8];
    file.read_exact(&mut header).is_ok() && &header == PNG_MAGIC
}

/// Returns the cached AUR-Store promo icon path if it already exists on disk as a valid PNG.
pub fn cached_promo_icon_if_valid() -> Option<PathBuf> {
    let path = default_promo_icon_cache_path()?;
    is_valid_png_file(&path).then_some(path)
}

/// Downloads and caches the AUR-Store promo icon if not already cached.
pub fn fetch_and_cache_promo_icon() -> Option<PathBuf> {
    let dest = default_promo_icon_cache_path()?;
    if is_valid_png_file(&dest) {
        return Some(dest);
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(8))
        .build();
    let resp = agent.get(AUR_STORE_ICON_URL).call().ok()?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(2 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    if !bytes.starts_with(PNG_MAGIC) {
        return None;
    }

    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).ok()?;
    }
    let tmp_path = dest.with_file_name(format!("aur-store.{}.png.tmp", std::process::id()));
    std::fs::write(&tmp_path, &bytes).ok()?;
    std::fs::rename(&tmp_path, &dest).ok()?;
    Some(dest)
}

/// Catalog payload returned by [`CatalogBackend::load_catalog`].
pub type CatalogLoadResult = Result<(Vec<AppEntry>, Vec<RemoteInfo>, Vec<String>), String>;

/// Abstraction over catalog, permission, and lifecycle backends for deterministic testing.
pub trait CatalogBackend: Send + Sync + 'static {
    fn load_catalog(&self) -> CatalogLoadResult;
    fn inspect_permissions(
        &self,
        app_id: &str,
        scope: InstallScope,
        is_installed: bool,
    ) -> Result<PermissionReport, String>;
    fn sync_popularity(&self) -> Option<Result<HashMap<String, u64>, String>> {
        None
    }
    fn list_updates(&self) -> Result<Vec<PendingUpdate>, String> {
        Ok(Vec::new())
    }
    fn preview_unused(&self) -> Result<Vec<UnusedRef>, String> {
        Ok(Vec::new())
    }
    fn save_overrides(
        &self,
        _app_id: &str,
        _scope: InstallScope,
        _is_installed: bool,
        _changes: &[OverrideChange],
    ) -> Result<PermissionReport, String> {
        Err("save_overrides not implemented for backend".into())
    }
    fn run_lifecycle_op(
        &self,
        _op: &LifecycleOp,
        _on_progress: &mut dyn FnMut(&str, Option<u8>),
    ) -> Result<(), String> {
        Ok(())
    }
    fn run_lifecycle_op_cancellable(
        &self,
        op: &LifecycleOp,
        _cancel_flag: &AtomicBool,
        on_progress: &mut dyn FnMut(&str, Option<u8>),
    ) -> Result<(), String> {
        self.run_lifecycle_op(op, on_progress)
    }
}

/// Default backend querying local AppStream files and the `flatpak` CLI.
pub struct SystemBackend;

impl CatalogBackend for SystemBackend {
    fn load_catalog(&self) -> CatalogLoadResult {
        let roots = default_roots();
        let (appstream_apps, mut warnings) =
            load_appstream_catalog(&roots, std::env::consts::ARCH);

        let remotes = match list_remotes() {
            Ok(r) => r,
            Err(err) => {
                warnings.push(format!("flatpak remotes: {err}"));
                Vec::new()
            }
        };

        let installed = match list_installed_apps() {
            Ok(i) => i,
            Err(err) => {
                warnings.push(format!("flatpak list: {err}"));
                Vec::new()
            }
        };

        let mut merged = merge_catalog(appstream_apps, installed);
        let (remote_sizes, size_warnings) = list_remote_sizes();
        warnings.extend(size_warnings);
        for entry in &mut merged {
            if let Some((dl, inst)) = remote_sizes
                .get(&(entry.id.clone(), entry.remote.clone(), entry.scope))
                .or_else(|| {
                    remote_sizes.get(&(entry.id.clone(), entry.remote.clone(), InstallScope::System))
                })
            {
                if entry.download_size.is_none() {
                    entry.download_size = dl.clone();
                }
                if entry.installed_size.is_none() {
                    entry.installed_size = inst.clone();
                }
            }
        }
        if let Some(cache_path) = default_cache_path() {
            if let Some(cache) = load_cache(&cache_path) {
                apply_popularity(&mut merged, &cache.counts);
            }
        }
        Ok((merged, remotes, warnings))
    }

    fn inspect_permissions(
        &self,
        app_id: &str,
        scope: InstallScope,
        is_installed: bool,
    ) -> Result<PermissionReport, String> {
        inspect_permissions(app_id, scope, is_installed, None).map_err(|e| e.to_string())
    }

    fn sync_popularity(&self) -> Option<Result<HashMap<String, u64>, String>> {
        let cache_path = default_cache_path();
        if let Some(ref path) = cache_path {
            if let Some(existing) = load_cache(path) {
                if !is_stale(&existing, now_unix_secs()) {
                    return None;
                }
            }
        }

        match fetch_flathub_popularity(FLATHUB_API_BASE) {
            Ok(cache) => {
                if let Some(ref path) = cache_path {
                    let _ = save_cache_atomic(path, &cache);
                }
                Some(Ok(cache.counts))
            }
            Err(err) => Some(Err(err.to_string())),
        }
    }

    fn list_updates(&self) -> Result<Vec<PendingUpdate>, String> {
        list_updates().map_err(|e| e.to_string())
    }

    fn preview_unused(&self) -> Result<Vec<UnusedRef>, String> {
        preview_unused().map_err(|e| e.to_string())
    }

    fn save_overrides(
        &self,
        app_id: &str,
        scope: InstallScope,
        is_installed: bool,
        changes: &[OverrideChange],
    ) -> Result<PermissionReport, String> {
        save_and_inspect_permissions(app_id, scope, is_installed, changes, None)
            .map_err(|e| e.to_string())
    }

    fn run_lifecycle_op(
        &self,
        op: &LifecycleOp,
        on_progress: &mut dyn FnMut(&str, Option<u8>),
    ) -> Result<(), String> {
        run_lifecycle_op(op, on_progress).map_err(|e| e.to_string())
    }

    fn run_lifecycle_op_cancellable(
        &self,
        op: &LifecycleOp,
        cancel_flag: &AtomicBool,
        on_progress: &mut dyn FnMut(&str, Option<u8>),
    ) -> Result<(), String> {
        run_lifecycle_op_cancellable(op, cancel_flag, on_progress).map_err(|e| e.to_string())
    }
}

#[derive(Default)]
struct CancelState {
    cancelled_ids: HashSet<u64>,
    active_task_id: Option<u64>,
    active_flag: Option<Arc<AtomicBool>>,
}

enum OpsCommand {
    Run { task_id: u64, op: LifecycleOp },
    Shutdown,
}

/// Handle owning the fast query thread (`flatstore-worker`) and sequential ops thread (`flatstore-ops`).
pub struct WorkerHandle {
    query_tx: mpsc::Sender<WorkerCommand>,
    ops_tx: mpsc::Sender<OpsCommand>,
    rx: mpsc::Receiver<WorkerEvent>,
    shutdown_flag: Arc<AtomicBool>,
    cancel_state: Arc<Mutex<CancelState>>,
    query_join: Option<JoinHandle<()>>,
    ops_join: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    /// Spawns the workers with the default system Flatpak/AppStream backend.
    pub fn spawn() -> Self {
        Self::spawn_with_backend(Box::new(SystemBackend))
    }

    /// Spawns the workers with a custom [`CatalogBackend`].
    pub fn spawn_with_backend(backend: Box<dyn CatalogBackend>) -> Self {
        let backend: Arc<dyn CatalogBackend> = Arc::from(backend);
        let (query_tx, query_rx) = mpsc::channel::<WorkerCommand>();
        let (ops_tx, ops_rx) = mpsc::channel::<OpsCommand>();
        let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();

        let query_backend = Arc::clone(&backend);
        let query_evt_tx = evt_tx.clone();
        let query_join = thread::Builder::new()
            .name("flatstore-worker".into())
            .spawn(move || {
                while let Ok(cmd) = query_rx.recv() {
                    match cmd {
                        WorkerCommand::LoadCatalog => {
                            let _ = query_evt_tx.send(WorkerEvent::LoadingStarted);
                            match query_backend.load_catalog() {
                                Ok((apps, remotes, warnings)) => {
                                    let _ = query_evt_tx.send(WorkerEvent::CatalogLoaded {
                                        apps,
                                        remotes,
                                        warnings,
                                    });
                                    if let Some(Ok(counts)) = query_backend.sync_popularity() {
                                        let _ = query_evt_tx
                                            .send(WorkerEvent::PopularityUpdated(counts));
                                    }
                                }
                                Err(err) => {
                                    let _ = query_evt_tx.send(WorkerEvent::CatalogFailed(err));
                                }
                            }
                        }
                        WorkerCommand::LoadPermissions {
                            app_id,
                            scope,
                            is_installed,
                        } => {
                            let report =
                                query_backend.inspect_permissions(&app_id, scope, is_installed);
                            let _ = query_evt_tx.send(WorkerEvent::PermissionsLoaded {
                                app_id,
                                scope,
                                report,
                            });
                        }
                        WorkerCommand::CheckUpdates => {
                            let res = query_backend.list_updates();
                            let _ = query_evt_tx.send(WorkerEvent::UpdatesLoaded(res));
                        }
                        WorkerCommand::CheckUnused => {
                            let res = query_backend.preview_unused();
                            let _ = query_evt_tx.send(WorkerEvent::UnusedLoaded(res));
                        }
                        WorkerCommand::SaveOverrides {
                            app_id,
                            scope,
                            is_installed,
                            changes,
                        } => {
                            let result = query_backend.save_overrides(
                                &app_id,
                                scope,
                                is_installed,
                                &changes,
                            );
                            let _ = query_evt_tx.send(WorkerEvent::OverridesSaved {
                                app_id,
                                scope,
                                result,
                            });
                        }
                        WorkerCommand::EnqueueOp { .. } | WorkerCommand::CancelOp { .. } => {}
                        WorkerCommand::FetchPromoIcon => {
                            if let Some(path) = fetch_and_cache_promo_icon() {
                                let _ = query_evt_tx.send(WorkerEvent::PromoIconReady(path));
                            }
                        }
                        WorkerCommand::Shutdown => break,
                    }
                }
            })
            .expect("failed to spawn flatstore-worker thread");

        let ops_backend = backend;
        let ops_evt_tx = evt_tx;
        let ops_query_tx = query_tx.clone();
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let ops_shutdown = Arc::clone(&shutdown_flag);
        let cancel_state = Arc::new(Mutex::new(CancelState::default()));
        let ops_cancel_state = Arc::clone(&cancel_state);
        let ops_join = thread::Builder::new()
            .name("flatstore-ops".into())
            .spawn(move || {
                while let Ok(cmd) = ops_rx.recv() {
                    if ops_shutdown.load(Ordering::Acquire) {
                        break;
                    }
                    match cmd {
                        OpsCommand::Shutdown => break,
                        OpsCommand::Run { task_id, op } => {
                            let label = op.short_label();
                            let task_cancel_flag = {
                                let mut guard = ops_cancel_state.lock().unwrap();
                                if guard.cancelled_ids.remove(&task_id) {
                                    drop(guard);
                                    let _ = ops_evt_tx.send(WorkerEvent::OpCancelled {
                                        task_id,
                                        summary: format!("{label} cancelled"),
                                    });
                                    continue;
                                }
                                let flag = Arc::new(AtomicBool::new(false));
                                guard.active_task_id = Some(task_id);
                                guard.active_flag = Some(Arc::clone(&flag));
                                flag
                            };

                            let _ = ops_evt_tx.send(WorkerEvent::OpStarted { task_id });
                            let mut emit_progress = |line: &str, percent: Option<u8>| {
                                let _ = ops_evt_tx.send(WorkerEvent::OpProgress {
                                    task_id,
                                    line: line.to_string(),
                                    percent,
                                });
                            };
                            let run_res = ops_backend.run_lifecycle_op_cancellable(
                                &op,
                                &task_cancel_flag,
                                &mut emit_progress,
                            );

                            {
                                let mut guard = ops_cancel_state.lock().unwrap();
                                guard.active_task_id = None;
                                guard.active_flag = None;
                                guard.cancelled_ids.remove(&task_id);
                            }

                            if task_cancel_flag.load(Ordering::Acquire) {
                                let _ = ops_evt_tx.send(WorkerEvent::OpCancelled {
                                    task_id,
                                    summary: format!("{label} cancelled"),
                                });
                                continue;
                            }

                            match run_res {
                                Ok(()) => {
                                    let _ = ops_evt_tx.send(WorkerEvent::OpFinished {
                                        task_id,
                                        ok: true,
                                        summary: format!("{label} completed"),
                                    });
                                    if !ops_shutdown.load(Ordering::Acquire) {
                                        let _ = ops_query_tx.send(WorkerCommand::LoadCatalog);
                                    }
                                }
                                Err(err) => {
                                    let _ = ops_evt_tx.send(WorkerEvent::OpFinished {
                                        task_id,
                                        ok: false,
                                        summary: format!("{label} failed: {err}"),
                                    });
                                }
                            }
                        }
                    }
                }
            })
            .expect("failed to spawn flatstore-ops thread");

        Self {
            query_tx,
            ops_tx,
            rx: evt_rx,
            shutdown_flag,
            cancel_state,
            query_join: Some(query_join),
            ops_join: Some(ops_join),
        }
    }

    /// Sends a command to the appropriate background worker thread.
    pub fn send(&self, cmd: WorkerCommand) -> Result<(), CoreError> {
        match cmd {
            WorkerCommand::EnqueueOp { task_id, op } => self
                .ops_tx
                .send(OpsCommand::Run { task_id, op })
                .map_err(|e| CoreError::CommandFailed(format!("ops channel closed: {e}"))),
            WorkerCommand::CancelOp { task_id } => {
                let mut guard = self.cancel_state.lock().unwrap();
                if guard.active_task_id == Some(task_id) {
                    if let Some(flag) = &guard.active_flag {
                        flag.store(true, Ordering::Release);
                    }
                } else {
                    guard.cancelled_ids.insert(task_id);
                }
                Ok(())
            }
            WorkerCommand::Shutdown => {
                let _ = self.ops_tx.send(OpsCommand::Shutdown);
                let _ = self.query_tx.send(WorkerCommand::Shutdown);
                Ok(())
            }
            other => self
                .query_tx
                .send(other)
                .map_err(|e| CoreError::CommandFailed(format!("worker channel closed: {e}"))),
        }
    }

    /// Returns the non-blocking receiver of worker events.
    pub fn receiver(&self) -> &mpsc::Receiver<WorkerEvent> {
        &self.rx
    }

    fn stop_threads(&mut self) {
        self.shutdown_flag.store(true, Ordering::Release);
        let _ = self.ops_tx.send(OpsCommand::Shutdown);
        let _ = self.query_tx.send(WorkerCommand::Shutdown);
        if let Some(join) = self.ops_join.take() {
            let _ = join.join();
        }
        if let Some(join) = self.query_join.take() {
            let _ = join.join();
        }
    }

    /// Requests both worker threads to shut down and waits for them to exit.
    pub fn shutdown(mut self) {
        self.stop_threads();
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        self.stop_threads();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AppEntry, InstallScope, InstalledApp, LifecycleOp, OverrideChange, PendingUpdate,
        PermissionReport, PermissionSection, RemoteInfo, UnusedRef,
    };
    use std::time::Duration;

    struct FakeBackend;

    impl CatalogBackend for FakeBackend {
        fn load_catalog(&self) -> Result<(Vec<AppEntry>, Vec<RemoteInfo>, Vec<String>), String> {
            let apps = vec![
                AppEntry::minimal_installed(InstalledApp {
                    id: "app.zen_browser.zen".into(),
                    name: "Zen".into(),
                    version: "1.0".into(),
                    origin: "flathub".into(),
                    scope: InstallScope::User,
                    arch: "x86_64".into(),
                    branch: "stable".into(),
                    installed_size: None,
                }),
                AppEntry::minimal_installed(InstalledApp {
                    id: "org.gimp.GIMP".into(),
                    name: "GIMP".into(),
                    version: "3.0".into(),
                    origin: "flathub".into(),
                    scope: InstallScope::System,
                    arch: "x86_64".into(),
                    branch: "stable".into(),
                    installed_size: None,
                }),
            ];
            let remotes = vec![RemoteInfo {
                name: "flathub".into(),
                title: "Flathub".into(),
                scope: InstallScope::System,
            }];
            Ok((apps, remotes, vec!["sample warning".into()]))
        }

        fn inspect_permissions(
            &self,
            _app_id: &str,
            scope: InstallScope,
            _is_installed: bool,
        ) -> Result<PermissionReport, String> {
            Ok(PermissionReport {
                sections: vec![PermissionSection {
                    name: "Context".into(),
                    entries: vec![format!("scope={}", scope.short_label())],
                }],
                override_path: None,
                override_raw: None,
            })
        }
    }

    #[test]
    fn worker_loads_catalog_and_scoped_permissions_asynchronously() {
        let handle = WorkerHandle::spawn_with_backend(Box::new(FakeBackend));
        handle.send(WorkerCommand::LoadCatalog).unwrap();
        handle
            .send(WorkerCommand::LoadPermissions {
                app_id: "app.zen_browser.zen".into(),
                scope: InstallScope::User,
                is_installed: true,
            })
            .unwrap();

        let e1 = handle.receiver().recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(e1, WorkerEvent::LoadingStarted));

        let e2 = handle.receiver().recv_timeout(Duration::from_secs(2)).unwrap();
        match e2 {
            WorkerEvent::CatalogLoaded {
                apps,
                remotes,
                warnings,
            } => {
                assert_eq!(apps.len(), 2);
                assert_eq!(remotes.len(), 1);
                assert_eq!(warnings, vec!["sample warning".to_string()]);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        let e3 = handle.receiver().recv_timeout(Duration::from_secs(2)).unwrap();
        match e3 {
            WorkerEvent::PermissionsLoaded {
                app_id,
                scope,
                report,
            } => {
                assert_eq!(app_id, "app.zen_browser.zen");
                assert_eq!(scope, InstallScope::User);
                let report = report.unwrap();
                assert_eq!(report.sections[0].entries, vec!["scope=user".to_string()]);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        handle.shutdown();
    }

    #[test]
    fn worker_emits_popularity_updated_after_catalog_loaded() {
        struct SyncingBackend;
        impl CatalogBackend for SyncingBackend {
            fn load_catalog(&self) -> CatalogLoadResult {
                Ok((vec![], vec![], vec![]))
            }
            fn inspect_permissions(
                &self,
                _app_id: &str,
                _scope: InstallScope,
                _is_installed: bool,
            ) -> Result<PermissionReport, String> {
                unreachable!()
            }
            fn sync_popularity(&self) -> Option<Result<HashMap<String, u64>, String>> {
                let mut map = HashMap::new();
                map.insert("org.mozilla.firefox".into(), 180_000);
                Some(Ok(map))
            }
        }

        let handle = WorkerHandle::spawn_with_backend(Box::new(SyncingBackend));
        handle.send(WorkerCommand::LoadCatalog).unwrap();

        assert!(matches!(
            handle.receiver().recv_timeout(Duration::from_secs(2)).unwrap(),
            WorkerEvent::LoadingStarted
        ));
        assert!(matches!(
            handle.receiver().recv_timeout(Duration::from_secs(2)).unwrap(),
            WorkerEvent::CatalogLoaded { .. }
        ));
        match handle.receiver().recv_timeout(Duration::from_secs(2)).unwrap() {
            WorkerEvent::PopularityUpdated(counts) => {
                assert_eq!(counts.get("org.mozilla.firefox"), Some(&180_000));
            }
            other => panic!("unexpected event: {other:?}"),
        }
        handle.shutdown();
    }

    #[test]
    fn worker_runs_queries_without_blocking_on_active_lifecycle_op() {
        use std::sync::{Arc, Mutex};

        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let entered_tx = Mutex::new(Some(entered_tx));
        let release_rx = Mutex::new(release_rx);
        let ran_ops: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let ran_ops_clone = Arc::clone(&ran_ops);

        struct BlockingOpsBackend {
            entered_tx: Mutex<Option<mpsc::Sender<()>>>,
            release_rx: Mutex<mpsc::Receiver<()>>,
            ran_ops: Arc<Mutex<Vec<String>>>,
        }

        impl CatalogBackend for BlockingOpsBackend {
            fn load_catalog(&self) -> CatalogLoadResult {
                Ok((vec![], vec![], vec![]))
            }
            fn inspect_permissions(
                &self,
                app_id: &str,
                scope: InstallScope,
                _is_installed: bool,
            ) -> Result<PermissionReport, String> {
                Ok(PermissionReport {
                    sections: vec![PermissionSection {
                        name: "Context".into(),
                        entries: vec![format!("app={app_id},scope={}", scope.short_label())],
                    }],
                    override_path: None,
                    override_raw: None,
                })
            }
            fn run_lifecycle_op(
                &self,
                op: &LifecycleOp,
                on_progress: &mut dyn FnMut(&str, Option<u8>),
            ) -> Result<(), String> {
                self.ran_ops.lock().unwrap().push(op.short_label());
                on_progress("Downloading 50%", Some(50));
                if let Some(tx) = self.entered_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                    let _ = self.release_rx.lock().unwrap().recv();
                }
                on_progress("Complete 100%", Some(100));
                Ok(())
            }
        }

        let handle = WorkerHandle::spawn_with_backend(Box::new(BlockingOpsBackend {
            entered_tx,
            release_rx,
            ran_ops: ran_ops_clone,
        }));

        handle
            .send(WorkerCommand::EnqueueOp {
                task_id: 1,
                op: LifecycleOp::Install {
                    app_id: "org.example.One".into(),
                    remote: "flathub".into(),
                    scope: InstallScope::System,
                },
            })
            .unwrap();
        handle
            .send(WorkerCommand::EnqueueOp {
                task_id: 2,
                op: LifecycleOp::UpdateAll,
            })
            .unwrap();

        // Wait until op 1 is actively blocked inside flatstore-ops
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        // Fast query thread must immediately respond even while op 1 is blocked!
        handle
            .send(WorkerCommand::LoadPermissions {
                app_id: "org.example.Fast".into(),
                scope: InstallScope::User,
                is_installed: true,
            })
            .unwrap();

        let mut saw_fast_perms = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if let Ok(WorkerEvent::PermissionsLoaded { app_id, .. }) =
                handle.receiver().recv_timeout(Duration::from_millis(200))
            {
                assert_eq!(app_id, "org.example.Fast");
                saw_fast_perms = true;
                break;
            }
        }
        assert!(
            saw_fast_perms,
            "LoadPermissions should complete while ops thread is blocked"
        );

        // Release op 1 and wait for op 2 + catalog refresh
        release_tx.send(()).unwrap();
        let mut finished_ids = Vec::new();
        let mut catalog_refreshes = 0usize;
        let deadline2 = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline2 && finished_ids.len() < 2 {
            if let Ok(evt) = handle.receiver().recv_timeout(Duration::from_millis(200)) {
                match evt {
                    WorkerEvent::OpFinished { task_id, ok, .. } => {
                        assert!(ok);
                        finished_ids.push(task_id);
                    }
                    WorkerEvent::CatalogLoaded { .. } => catalog_refreshes += 1,
                    _ => {}
                }
            }
        }
        // Drain one trailing refresh event
        while let Ok(evt) = handle.receiver().recv_timeout(Duration::from_millis(100)) {
            if matches!(evt, WorkerEvent::CatalogLoaded { .. }) {
                catalog_refreshes += 1;
            }
        }

        assert_eq!(finished_ids, vec![1, 2]);
        assert_eq!(
            *ran_ops.lock().unwrap(),
            vec!["Install (sys)".to_string(), "Update All".to_string()]
        );
        assert!(catalog_refreshes >= 1);

        handle.shutdown();
    }

    #[test]
    fn worker_handles_updates_unused_and_overrides_commands() {
        struct MetaBackend;
        impl CatalogBackend for MetaBackend {
            fn load_catalog(&self) -> CatalogLoadResult {
                Ok((vec![], vec![], vec![]))
            }
            fn inspect_permissions(
                &self,
                _app_id: &str,
                _scope: InstallScope,
                _is_installed: bool,
            ) -> Result<PermissionReport, String> {
                unreachable!()
            }
            fn list_updates(&self) -> Result<Vec<PendingUpdate>, String> {
                Ok(vec![PendingUpdate {
                    id: "org.example.App".into(),
                    ref_id: "app/org.example.App/x86_64/stable".into(),
                    name: "App".into(),
                    version: "2.0".into(),
                    origin: "flathub".into(),
                    scope: InstallScope::System,
                }])
            }
            fn preview_unused(&self) -> Result<Vec<UnusedRef>, String> {
                Ok(vec![UnusedRef {
                    ref_id: "org.example.Platform/23.08".into(),
                    name: "org.example.Platform".into(),
                    scope: InstallScope::System,
                }])
            }
            fn save_overrides(
                &self,
                _app_id: &str,
                _scope: InstallScope,
                _is_installed: bool,
                _changes: &[OverrideChange],
            ) -> Result<PermissionReport, String> {
                Ok(PermissionReport {
                    sections: vec![],
                    override_path: None,
                    override_raw: Some("[Context]\nshared=!network;\n".into()),
                })
            }
        }

        let handle = WorkerHandle::spawn_with_backend(Box::new(MetaBackend));
        handle.send(WorkerCommand::CheckUpdates).unwrap();
        handle.send(WorkerCommand::CheckUnused).unwrap();
        handle
            .send(WorkerCommand::SaveOverrides {
                app_id: "org.example.App".into(),
                scope: InstallScope::System,
                is_installed: true,
                changes: vec![OverrideChange {
                    key: "network",
                    state: crate::model::OverrideState::Deny,
                }],
            })
            .unwrap();

        match handle.receiver().recv_timeout(Duration::from_secs(2)).unwrap() {
            WorkerEvent::UpdatesLoaded(Ok(items)) => assert_eq!(items.len(), 1),
            other => panic!("unexpected: {other:?}"),
        }
        match handle.receiver().recv_timeout(Duration::from_secs(2)).unwrap() {
            WorkerEvent::UnusedLoaded(Ok(items)) => assert_eq!(items.len(), 1),
            other => panic!("unexpected: {other:?}"),
        }
        match handle.receiver().recv_timeout(Duration::from_secs(2)).unwrap() {
            WorkerEvent::OverridesSaved {
                app_id,
                scope,
                result: Ok(report),
            } => {
                assert_eq!(app_id, "org.example.App");
                assert_eq!(scope, InstallScope::System);
                assert!(report
                    .override_raw
                    .as_deref()
                    .unwrap()
                    .contains("!network"));
            }
            other => panic!("unexpected: {other:?}"),
        }
        handle.shutdown();
    }

    #[test]
    fn worker_cancels_running_and_queued_ops() {
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let started_tx = Mutex::new(Some(started_tx));

        struct CancellableBackend {
            started_tx: Mutex<Option<mpsc::Sender<()>>>,
        }

        impl CatalogBackend for CancellableBackend {
            fn load_catalog(&self) -> CatalogLoadResult {
                Ok((vec![], vec![], vec![]))
            }
            fn inspect_permissions(
                &self,
                _app_id: &str,
                _scope: InstallScope,
                _is_installed: bool,
            ) -> Result<PermissionReport, String> {
                unreachable!()
            }
            fn run_lifecycle_op_cancellable(
                &self,
                _op: &LifecycleOp,
                cancel_flag: &AtomicBool,
                _on_progress: &mut dyn FnMut(&str, Option<u8>),
            ) -> Result<(), String> {
                if let Some(tx) = self.started_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                while !cancel_flag.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(10));
                }
                Ok(())
            }
        }

        let handle = WorkerHandle::spawn_with_backend(Box::new(CancellableBackend { started_tx }));
        handle
            .send(WorkerCommand::EnqueueOp {
                task_id: 1,
                op: LifecycleOp::Install {
                    app_id: "org.example.One".into(),
                    remote: "flathub".into(),
                    scope: InstallScope::System,
                },
            })
            .unwrap();
        handle
            .send(WorkerCommand::EnqueueOp {
                task_id: 2,
                op: LifecycleOp::Install {
                    app_id: "org.example.Two".into(),
                    remote: "flathub".into(),
                    scope: InstallScope::System,
                },
            })
            .unwrap();

        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        // Cancel queued task #2 first, then active task #1
        handle.send(WorkerCommand::CancelOp { task_id: 2 }).unwrap();
        handle.send(WorkerCommand::CancelOp { task_id: 1 }).unwrap();

        let mut cancelled_ids = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline && cancelled_ids.len() < 2 {
            if let Ok(WorkerEvent::OpCancelled { task_id, .. }) =
                handle.receiver().recv_timeout(Duration::from_millis(200))
            {
                cancelled_ids.push(task_id);
            }
        }
        assert_eq!(cancelled_ids, vec![1, 2]);
        handle.shutdown();
    }
}
