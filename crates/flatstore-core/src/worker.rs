use std::collections::HashMap;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use crate::appstream::{default_roots, load_appstream_catalog};
use crate::catalog::merge_catalog;
use crate::flatpak_cli::{inspect_permissions, list_installed_apps, list_remotes};
use crate::model::{AppEntry, InstallScope, PermissionReport, RemoteInfo};
use crate::popularity::{
    apply_popularity, default_cache_path, fetch_flathub_popularity, is_stale, load_cache,
    now_unix_secs, save_cache_atomic, FLATHUB_API_BASE,
};
use crate::CoreError;

/// Commands sent from a UI frontend to the background worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkerCommand {
    LoadCatalog,
    LoadPermissions {
        app_id: String,
        scope: InstallScope,
        is_installed: bool,
    },
    Shutdown,
}

/// Events emitted asynchronously by the background worker.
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
}

/// Catalog payload returned by [`CatalogBackend::load_catalog`].
pub type CatalogLoadResult = Result<(Vec<AppEntry>, Vec<RemoteInfo>, Vec<String>), String>;

/// Abstraction over catalog and permission loading for deterministic testing.
pub trait CatalogBackend: Send + 'static {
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
}

/// Handle owning the background worker thread and its non-blocking channels.
pub struct WorkerHandle {
    tx: mpsc::Sender<WorkerCommand>,
    rx: mpsc::Receiver<WorkerEvent>,
    join: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    /// Spawns the worker with the default system Flatpak/AppStream backend.
    pub fn spawn() -> Self {
        Self::spawn_with_backend(Box::new(SystemBackend))
    }

    /// Spawns the worker with a custom [`CatalogBackend`].
    pub fn spawn_with_backend(backend: Box<dyn CatalogBackend>) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCommand>();
        let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();

        let join = thread::Builder::new()
            .name("flatstore-worker".into())
            .spawn(move || {
                while let Ok(cmd) = cmd_rx.recv() {
                    match cmd {
                        WorkerCommand::LoadCatalog => {
                            let _ = evt_tx.send(WorkerEvent::LoadingStarted);
                            match backend.load_catalog() {
                                Ok((apps, remotes, warnings)) => {
                                    let _ = evt_tx.send(WorkerEvent::CatalogLoaded {
                                        apps,
                                        remotes,
                                        warnings,
                                    });
                                    if let Some(Ok(counts)) = backend.sync_popularity() {
                                        let _ = evt_tx.send(WorkerEvent::PopularityUpdated(counts));
                                    }
                                }
                                Err(err) => {
                                    let _ = evt_tx.send(WorkerEvent::CatalogFailed(err));
                                }
                            }
                        }
                        WorkerCommand::LoadPermissions {
                            app_id,
                            scope,
                            is_installed,
                        } => {
                            let report =
                                backend.inspect_permissions(&app_id, scope, is_installed);
                            let _ = evt_tx.send(WorkerEvent::PermissionsLoaded {
                                app_id,
                                scope,
                                report,
                            });
                        }
                        WorkerCommand::Shutdown => break,
                    }
                }
            })
            .expect("failed to spawn flatstore-worker thread");

        Self {
            tx: cmd_tx,
            rx: evt_rx,
            join: Some(join),
        }
    }

    /// Sends a command to the background worker.
    pub fn send(&self, cmd: WorkerCommand) -> Result<(), CoreError> {
        self.tx
            .send(cmd)
            .map_err(|e| CoreError::CommandFailed(format!("worker channel closed: {e}")))
    }

    /// Returns the non-blocking receiver of worker events.
    pub fn receiver(&self) -> &mpsc::Receiver<WorkerEvent> {
        &self.rx
    }

    /// Requests worker shutdown and waits for the thread to exit.
    pub fn shutdown(mut self) {
        let _ = self.tx.send(WorkerCommand::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(WorkerCommand::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AppEntry, InstallScope, InstalledApp, PermissionReport, PermissionSection, RemoteInfo,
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
                }),
                AppEntry::minimal_installed(InstalledApp {
                    id: "org.gimp.GIMP".into(),
                    name: "GIMP".into(),
                    version: "3.0".into(),
                    origin: "flathub".into(),
                    scope: InstallScope::System,
                    arch: "x86_64".into(),
                    branch: "stable".into(),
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
}
