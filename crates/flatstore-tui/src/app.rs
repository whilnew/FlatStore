use std::collections::HashSet;
use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use flatstore_core::model::{
    AppEntry, AppKey, FilterMode, InstallScope, LifecycleOp, OverrideChange, OverrideSwitch,
    PendingUpdate, PermissionReport, RemoteInfo, UnusedRef,
};
use flatstore_core::overrides::build_override_switches;
use flatstore_core::popularity::apply_popularity;
use flatstore_core::search::filter_apps_with_category;
use flatstore_core::worker::{WorkerCommand, WorkerEvent};
use ratatui::widgets::ListState;
use crate::sixel::TerminalGraphics;

pub const AUR_STORE_REPO_URL: &str = "https://github.com/TheFarNickel/AUR-Store";
pub const AUR_STORE_PROMO_TEXT: &str = "Enjoy this store? Consider installing AUR-Store too!";

/// Curated top-level AppStream categories shown in the global Sidebar.
pub const SIDEBAR_CATEGORIES: &[&str] = &[
    "AudioVideo",
    "Development",
    "Education",
    "Game",
    "Graphics",
    "Network",
    "Office",
    "Science",
    "System",
    "Utility",
];

/// Navigable top-level sections in the global Left Sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SidebarSection {
    Home,
    Installed,
    Updates,
    CleanUnused,
    Category(String),
}

impl SidebarSection {
    pub fn all_sections() -> Vec<Self> {
        let mut items = vec![
            Self::Home,
            Self::Installed,
            Self::Updates,
            Self::CleanUnused,
        ];
        for cat in SIDEBAR_CATEGORIES {
            items.push(Self::Category((*cat).to_string()));
        }
        items
    }

    pub fn label(&self) -> String {
        match self {
            Self::Home => "Home".into(),
            Self::Installed => "Installed".into(),
            Self::Updates => "Updates".into(),
            Self::CleanUnused => "Clean Unused".into(),
            Self::Category(c) => c.clone(),
        }
    }
}

/// Lifecycle state of an entry in the global task queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

/// Effective per-app installation/action state derived from catalog + active queues.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppLifecycleState {
    NotInstalled,
    Queued,
    Installing,
    Cancelling,
    Uninstalling,
    Installed,
}

/// One queued or active Flatpak lifecycle task shown inside the Task Queue modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskQueueItem {
    pub task_id: u64,
    pub op: LifecycleOp,
    pub title: String,
    pub action_label: String,
    pub icon_path: Option<PathBuf>,
    pub percent: Option<u8>,
    pub status_line: String,
    pub status: TaskStatus,
}

/// Interactive 3-state Flatpak permission override editor modal (`o` on Detail).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverridesModal {
    pub key: AppKey,
    pub app_name: String,
    pub is_installed: bool,
    pub switches: Vec<OverrideSwitch>,
    pub selected: usize,
    pub saving: bool,
    pub pending_saves: usize,
    pub error: Option<String>,
}

/// Confirmation dialog shown before dispatching mutating Flatpak commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmModal {
    Install {
        key: AppKey,
        app_name: String,
        icon_path: Option<PathBuf>,
        available_scopes: Vec<InstallScope>,
        scope_idx: usize,
    },
    Uninstall {
        key: AppKey,
        app_name: String,
        icon_path: Option<PathBuf>,
        delete_data: bool,
    },
    UpdateAll {
        count: usize,
    },
    CleanUnused {
        count: usize,
    },
}

/// Async loading state of the detail screen's permission report.
#[derive(Clone, Debug)]
pub enum PermissionState {
    Loading,
    Ready(PermissionReport),
    Error(String),
}

/// Display layout modes in Browse screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    List,
    CardGrid,
    IconGrid,
}

impl ViewMode {
    pub fn label_for(self, graphics: TerminalGraphics) -> &'static str {
        match self {
            Self::List => "List",
            Self::CardGrid => "Card Grid",
            Self::IconGrid => match graphics {
                TerminalGraphics::Foot => "Icon Grid (Foot/Sixel)",
                TerminalGraphics::Kitty | TerminalGraphics::None => "Icon Grid (Kitty)",
            },
        }
    }

    pub fn description_for(self, graphics: TerminalGraphics) -> &'static str {
        match self {
            Self::List => "Single-row per app with full summary",
            Self::CardGrid => "Periodic-table style text tiles",
            Self::IconGrid => match graphics {
                TerminalGraphics::Foot => "Tiles with Sixel PNG icon on top, name below",
                TerminalGraphics::Kitty | TerminalGraphics::None => {
                    "Tiles with Kitty PNG icon on top, name below"
                }
            },
        }
    }
}

/// Active screen in the TUI.
#[derive(Clone, Debug)]
pub enum View {
    Browse,
    Detail {
        key: AppKey,
        scroll: u16,
        permissions: PermissionState,
    },
    Updates,
    CleanUnused,
}

/// Silent background lifecycle operation (`Uninstall`, `CleanUnused`) tracked without the Install modal.
#[derive(Clone, Debug, PartialEq, Eq)]
struct BackgroundTask {
    task_id: u64,
    op: LifecycleOp,
    title: String,
    active: bool,
}

/// Pure, testable TUI state machine.
pub struct TuiApp {
    apps: Vec<AppEntry>,
    remotes: Vec<RemoteInfo>,
    filtered_indices: Vec<usize>,
    list_state: ListState,
    filter_mode: FilterMode,
    query: String,
    search_focused: bool,
    view: View,
    graphics: TerminalGraphics,
    view_mode: ViewMode,
    view_menu_open: bool,
    view_menu_selected: usize,
    grid_cols: usize,
    grid_rows: usize,
    grid_scroll_row: usize,
    loading: bool,
    status_message: String,
    env_warning: Option<String>,
    warnings: Vec<String>,
    installed_count: usize,
    page_size: usize,
    should_quit: bool,
    next_task_id: u64,
    tasks: Vec<TaskQueueItem>,
    background_tasks: Vec<BackgroundTask>,
    cancelling_tasks: HashSet<u64>,
    queue_modal_open: bool,
    queue_scroll: usize,
    queue_cursor: usize,
    confirm_modal: Option<ConfirmModal>,
    overrides_modal: Option<OverridesModal>,
    pending_commands: Vec<WorkerCommand>,
    detail_needs_perm_refresh: Option<String>,
    sidebar_open: bool,
    sidebar_cursor: usize,
    active_section: SidebarSection,
    active_category: Option<String>,
    updates: Vec<PendingUpdate>,
    updates_loading: bool,
    updates_error: Option<String>,
    updates_state: ListState,
    unused: Vec<UnusedRef>,
    unused_loading: bool,
    unused_error: Option<String>,
    unused_state: ListState,
    promo_icon_path: Option<PathBuf>,
}

impl Default for TuiApp {
    fn default() -> Self {
        Self::new()
    }
}

impl TuiApp {
    pub fn new() -> Self {
        Self::new_with_kitty(false)
    }

    pub fn new_with_kitty(kitty_supported: bool) -> Self {
        let graphics = if kitty_supported {
            TerminalGraphics::Kitty
        } else {
            TerminalGraphics::None
        };
        Self::new_with_graphics(graphics)
    }

    pub fn new_with_graphics(graphics: TerminalGraphics) -> Self {
        let image_supported = graphics.is_supported();
        let default_mode = if image_supported {
            ViewMode::IconGrid
        } else {
            ViewMode::List
        };
        #[cfg(not(test))]
        let promo_icon_path = if image_supported {
            flatstore_core::worker::cached_promo_icon_if_valid()
        } else {
            None
        };
        #[cfg(test)]
        let promo_icon_path = None;
        Self {
            apps: Vec::new(),
            remotes: Vec::new(),
            filtered_indices: Vec::new(),
            list_state: ListState::default(),
            filter_mode: FilterMode::All,
            query: String::new(),
            search_focused: false,
            view: View::Browse,
            graphics,
            view_mode: default_mode,
            view_menu_open: false,
            view_menu_selected: 0,
            grid_cols: 3,
            grid_rows: 3,
            grid_scroll_row: 0,
            loading: true,
            status_message: "Loading catalog...".to_string(),
            env_warning: None,
            warnings: Vec::new(),
            installed_count: 0,
            page_size: 15,
            should_quit: false,
            next_task_id: 1,
            tasks: Vec::new(),
            background_tasks: Vec::new(),
            cancelling_tasks: HashSet::new(),
            queue_modal_open: false,
            queue_scroll: 0,
            queue_cursor: 0,
            confirm_modal: None,
            overrides_modal: None,
            pending_commands: Vec::new(),
            detail_needs_perm_refresh: None,
            sidebar_open: false,
            sidebar_cursor: 0,
            active_section: SidebarSection::Home,
            active_category: None,
            updates: Vec::new(),
            updates_loading: false,
            updates_error: None,
            updates_state: ListState::default(),
            unused: Vec::new(),
            unused_loading: false,
            unused_error: None,
            unused_state: ListState::default(),
            promo_icon_path,
        }
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn search_focused(&self) -> bool {
        self.search_focused
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn filter_mode(&self) -> FilterMode {
        self.filter_mode
    }

    pub fn should_quit(&self) -> bool {
        self.should_quit
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    pub fn status_message(&self) -> &str {
        &self.status_message
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub fn env_warning(&self) -> Option<&str> {
        self.env_warning.as_deref()
    }

    pub fn set_env_warning(&mut self, msg: Option<String>) {
        self.env_warning = msg;
    }

    pub fn total_count(&self) -> usize {
        self.apps.len()
    }

    pub fn installed_count(&self) -> usize {
        self.installed_count
    }

    pub fn filtered_count(&self) -> usize {
        self.filtered_indices.len()
    }

    pub fn filtered_apps(&self) -> impl Iterator<Item = &AppEntry> {
        self.filtered_indices.iter().map(|&idx| &self.apps[idx])
    }

    pub fn list_state_mut(&mut self) -> &mut ListState {
        &mut self.list_state
    }

    pub fn set_page_size(&mut self, rows: usize) {
        self.page_size = rows.max(1);
    }

    pub fn view_mode(&self) -> ViewMode {
        self.view_mode
    }

    pub fn graphics(&self) -> TerminalGraphics {
        self.graphics
    }

    pub fn kitty_supported(&self) -> bool {
        self.graphics.is_supported()
    }

    pub fn available_view_modes(&self) -> Vec<ViewMode> {
        if self.graphics.is_supported() {
            vec![ViewMode::IconGrid, ViewMode::CardGrid, ViewMode::List]
        } else {
            vec![ViewMode::List, ViewMode::CardGrid]
        }
    }

    pub fn view_menu_open(&self) -> bool {
        self.view_menu_open
    }

    pub fn view_menu_selected(&self) -> usize {
        self.view_menu_selected
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.list_state.selected()
    }

    pub fn grid_scroll_row(&self) -> usize {
        self.grid_scroll_row
    }

    pub fn set_grid_dims(&mut self, cols: usize, rows: usize) {
        self.grid_cols = cols.max(1);
        self.grid_rows = rows.max(1);
        self.sync_grid_scroll();
    }

    pub fn selected_entry(&self) -> Option<&AppEntry> {
        let pos = self.list_state.selected()?;
        let &app_idx = self.filtered_indices.get(pos)?;
        self.apps.get(app_idx)
    }

    pub fn find_by_key(&self, key: &AppKey) -> Option<&AppEntry> {
        self.apps.iter().find(|a| &a.key() == key)
    }

    pub fn confirm_modal(&self) -> Option<&ConfirmModal> {
        self.confirm_modal.as_ref()
    }

    pub fn overrides_modal(&self) -> Option<&OverridesModal> {
        self.overrides_modal.as_ref()
    }

    pub fn queue_modal_open(&self) -> bool {
        self.queue_modal_open
    }

    pub fn queue_scroll(&self) -> usize {
        self.queue_scroll
    }

    /// Returns the `task_id` currently highlighted inside the Task Queue modal.
    pub fn queue_selected_task_id(&self) -> Option<u64> {
        let active = self.active_task();
        let offset = usize::from(active.is_some());
        if let Some(act) = active {
            if self.queue_cursor == 0 {
                return Some(act.task_id);
            }
        }
        self.queued_tasks()
            .get(self.queue_cursor.saturating_sub(offset))
            .map(|t| t.task_id)
    }

    fn queue_item_count(&self) -> usize {
        usize::from(self.active_task().is_some()) + self.queued_tasks().len()
    }

    pub fn sidebar_open(&self) -> bool {
        self.sidebar_open
    }

    pub fn sidebar_cursor(&self) -> usize {
        self.sidebar_cursor
    }

    pub fn is_promo_selected(&self) -> bool {
        self.sidebar_cursor == SidebarSection::all_sections().len()
    }

    pub fn promo_icon_path(&self) -> Option<&PathBuf> {
        self.promo_icon_path.as_ref()
    }

    #[cfg(test)]
    pub fn set_promo_icon_path(&mut self, path: Option<PathBuf>) {
        self.promo_icon_path = path;
    }

    pub fn active_section(&self) -> &SidebarSection {
        &self.active_section
    }

    pub fn active_category(&self) -> Option<&str> {
        self.active_category.as_deref()
    }

    pub fn updates(&self) -> &[PendingUpdate] {
        &self.updates
    }

    pub fn updates_loading(&self) -> bool {
        self.updates_loading
    }

    pub fn updates_error(&self) -> Option<&str> {
        self.updates_error.as_deref()
    }

    pub fn updates_state_mut(&mut self) -> &mut ListState {
        &mut self.updates_state
    }

    pub fn unused(&self) -> &[UnusedRef] {
        &self.unused
    }

    pub fn unused_loading(&self) -> bool {
        self.unused_loading
    }

    pub fn unused_error(&self) -> Option<&str> {
        self.unused_error.as_deref()
    }

    pub fn unused_state_mut(&mut self) -> &mut ListState {
        &mut self.unused_state
    }

    /// Returns the currently executing task or, when idle, the most recently finished task.
    pub fn active_task(&self) -> Option<&TaskQueueItem> {
        self.tasks
            .iter()
            .find(|t| t.status == TaskStatus::Running)
            .or_else(|| {
                self.tasks.iter().rev().find(|t| {
                    matches!(
                        t.status,
                        TaskStatus::Succeeded | TaskStatus::Failed | TaskStatus::Cancelled
                    )
                })
            })
    }

    /// Returns queued tasks waiting in FIFO order.
    pub fn queued_tasks(&self) -> Vec<&TaskQueueItem> {
        self.tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Queued)
            .collect()
    }

    /// Compact summary shown in footer while operations run or wait in the queue.
    pub fn queue_status_badge(&self) -> Option<String> {
        let running = self.tasks.iter().find(|t| t.status == TaskStatus::Running);
        let queued = self
            .tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Queued)
            .count();
        match (running, queued) {
            (Some(r), q) => {
                let pct = r.percent.map_or("...".to_string(), |p| format!("{p}%"));
                if q > 0 {
                    Some(format!("{}: {} ({pct}) · Queue: {q} [i]", r.action_label, r.title))
                } else {
                    Some(format!("{}: {} ({pct}) [i]", r.action_label, r.title))
                }
            }
            (None, q) if q > 0 => Some(format!("Queue: {q} [i]")),
            _ => None,
        }
    }

    pub fn is_uninstall_pending(&self, app_id: &str) -> bool {
        self.background_tasks
            .iter()
            .any(|b| b.op.target_app_id() == Some(app_id))
    }

    pub fn app_lifecycle_state(&self, entry: &AppEntry) -> AppLifecycleState {
        if self.is_uninstall_pending(&entry.id) {
            return AppLifecycleState::Uninstalling;
        }
        if let Some(task) = self.tasks.iter().find(|t| {
            matches!(t.status, TaskStatus::Queued | TaskStatus::Running)
                && t.op.target_app_id() == Some(entry.id.as_str())
                && matches!(
                    t.op,
                    LifecycleOp::Install { .. } | LifecycleOp::UpdateRef { .. }
                )
        }) {
            if self.cancelling_tasks.contains(&task.task_id) {
                return AppLifecycleState::Cancelling;
            }
            return match task.status {
                TaskStatus::Running => AppLifecycleState::Installing,
                TaskStatus::Queued => AppLifecycleState::Queued,
                _ => unreachable!(),
            };
        }
        if entry.installed.is_some() {
            AppLifecycleState::Installed
        } else {
            AppLifecycleState::NotInstalled
        }
    }

    fn cancel_task(&mut self, task_id: u64) -> Option<WorkerCommand> {
        let item = self.tasks.iter_mut().find(|t| {
            t.task_id == task_id && matches!(t.status, TaskStatus::Queued | TaskStatus::Running)
        })?;
        if !self.cancelling_tasks.insert(task_id) {
            return None;
        }
        item.status_line = "Cancelling...".into();
        self.status_message = format!("Cancelling {}...", item.title);
        Some(WorkerCommand::CancelOp { task_id })
    }

    pub fn drain_worker_commands(&mut self) -> Vec<WorkerCommand> {
        std::mem::take(&mut self.pending_commands)
    }

    #[cfg(test)]
    pub fn enqueue_test_update_all(&mut self) {
        let _ = self.enqueue_op(LifecycleOp::UpdateAll, "All Flatpak Apps".into(), None);
    }

    fn enqueue_op(
        &mut self,
        op: LifecycleOp,
        title: String,
        icon_path: Option<PathBuf>,
    ) -> WorkerCommand {
        let task_id = self.next_task_id;
        self.next_task_id += 1;
        let action_label = op.short_label();
        self.tasks.push(TaskQueueItem {
            task_id,
            op: op.clone(),
            title,
            action_label,
            icon_path,
            percent: None,
            status_line: "Waiting in queue...".into(),
            status: TaskStatus::Queued,
        });
        self.queue_modal_open = true;
        WorkerCommand::EnqueueOp { task_id, op }
    }

    fn enqueue_background_op(&mut self, op: LifecycleOp, title: String) -> WorkerCommand {
        let task_id = self.next_task_id;
        self.next_task_id += 1;
        self.status_message = format!("{}: {}...", op.short_label(), title);
        self.background_tasks.push(BackgroundTask {
            task_id,
            op: op.clone(),
            title,
            active: false,
        });
        WorkerCommand::EnqueueOp { task_id, op }
    }

    fn configured_scopes_for_remote(&self, remote: &str, fallback: InstallScope) -> Vec<InstallScope> {
        let mut scopes: Vec<InstallScope> = Vec::new();
        for r in &self.remotes {
            if r.name == remote && !scopes.contains(&r.scope) {
                scopes.push(r.scope);
            }
        }
        if scopes.is_empty() {
            scopes.push(fallback);
        }
        scopes
    }

    fn open_detail_confirm_or_cancel(&mut self, key: &AppKey) -> Option<WorkerCommand> {
        let entry = self.find_by_key(key)?.clone();
        match self.app_lifecycle_state(&entry) {
            AppLifecycleState::Installing | AppLifecycleState::Queued => {
                let task_id = self
                    .tasks
                    .iter()
                    .find(|t| {
                        matches!(t.status, TaskStatus::Queued | TaskStatus::Running)
                            && t.op.target_app_id() == Some(entry.id.as_str())
                            && matches!(
                                t.op,
                                LifecycleOp::Install { .. } | LifecycleOp::UpdateRef { .. }
                            )
                    })?
                    .task_id;
                return self.cancel_task(task_id);
            }
            AppLifecycleState::Cancelling => {
                self.status_message = format!("Cancelling {}...", entry.name);
                return None;
            }
            AppLifecycleState::Uninstalling => {
                self.status_message = format!("Already uninstalling {}...", entry.name);
                return None;
            }
            AppLifecycleState::NotInstalled | AppLifecycleState::Installed => {}
        }
        let icon_path = entry.resolve_icon_path();
        if entry.installed.is_some() {
            self.confirm_modal = Some(ConfirmModal::Uninstall {
                key: entry.key(),
                app_name: entry.name,
                icon_path,
                delete_data: false,
            });
        } else {
            let available_scopes = self.configured_scopes_for_remote(&entry.remote, entry.scope);
            let scope_idx = available_scopes
                .iter()
                .position(|&s| s == entry.scope)
                .unwrap_or(0);
            self.confirm_modal = Some(ConfirmModal::Install {
                key: entry.key(),
                app_name: entry.name,
                icon_path,
                available_scopes,
                scope_idx,
            });
        }
        None
    }

    /// Applies an event emitted by the background worker.
    pub fn apply_worker_event(&mut self, event: WorkerEvent) {
        match event {
            WorkerEvent::LoadingStarted => {
                self.loading = true;
                self.status_message = "Loading AppStream & Flatpak catalog...".to_string();
            }
            WorkerEvent::CatalogLoaded {
                apps,
                remotes,
                warnings,
            } => {
                self.loading = false;
                self.installed_count = apps.iter().filter(|a| a.installed.is_some()).count();
                self.apps = apps;
                if !remotes.is_empty() || self.remotes.is_empty() {
                    self.remotes = remotes.clone();
                }
                self.warnings = warnings;
                self.refilter();

                let remote_count = self.remotes.len().max(remotes.len());

                if let View::Detail {
                    key, permissions, ..
                } = &mut self.view
                {
                    let matched = self
                        .apps
                        .iter()
                        .find(|a| a.key() == *key)
                        .or_else(|| {
                            self.apps
                                .iter()
                                .find(|a| a.id == key.id && a.installed.is_some())
                        })
                        .or_else(|| self.apps.iter().find(|a| a.id == key.id));

                    if let Some(entry) = matched {
                        *key = entry.key();
                        if self.detail_needs_perm_refresh.as_deref() == Some(key.id.as_str()) {
                            self.detail_needs_perm_refresh = None;
                            *permissions = PermissionState::Loading;
                            self.pending_commands.push(WorkerCommand::LoadPermissions {
                                app_id: key.id.clone(),
                                scope: key.scope,
                                is_installed: entry.installed.is_some(),
                            });
                        }
                    } else {
                        self.view = View::Browse;
                    }
                }

                let warn_suffix = if self.warnings.is_empty() {
                    String::new()
                } else {
                    format!(" ({} warning(s))", self.warnings.len())
                };
                self.status_message = format!(
                    "Ready: {} apps, {} installed across {} remote(s){}",
                    self.apps.len(),
                    self.installed_count,
                    remote_count,
                    warn_suffix
                );
            }
            WorkerEvent::PopularityUpdated(counts) => {
                apply_popularity(&mut self.apps, &counts);
                self.refilter();
            }
            WorkerEvent::PermissionsLoaded {
                app_id,
                scope,
                report,
            } => {
                if let View::Detail {
                    key, permissions, ..
                } = &mut self.view
                {
                    if key.id == app_id && key.scope == scope {
                        *permissions = match report {
                            Ok(r) => PermissionState::Ready(r),
                            Err(err) => PermissionState::Error(err),
                        };
                    }
                }
            }
            WorkerEvent::CatalogFailed(err) => {
                self.loading = false;
                self.status_message = format!("Load failed: {err}");
            }
            WorkerEvent::OpStarted { task_id } => {
                if let Some(item) = self.tasks.iter_mut().find(|t| t.task_id == task_id) {
                    item.status = TaskStatus::Running;
                    item.status_line = "Starting...".into();
                } else if let Some(bg) = self
                    .background_tasks
                    .iter_mut()
                    .find(|b| b.task_id == task_id)
                {
                    bg.active = true;
                    self.status_message = format!("Running {}: {}...", bg.op.short_label(), bg.title);
                }
                self.clamp_queue_scroll();
            }
            WorkerEvent::OpProgress {
                task_id,
                line,
                percent,
            } => {
                if let Some(item) = self.tasks.iter_mut().find(|t| t.task_id == task_id) {
                    item.status_line = line;
                    if let Some(pct) = percent {
                        item.percent = Some(pct);
                    }
                } else if self
                    .background_tasks
                    .iter()
                    .any(|b| b.task_id == task_id)
                {
                    self.status_message = line;
                }
            }
            WorkerEvent::OpFinished {
                task_id,
                ok,
                summary,
            } => {
                let mut finished_app_id: Option<String> = None;
                let mut finished_update_ref: Option<(String, InstallScope)> = None;
                if let Some(item) = self.tasks.iter_mut().find(|t| t.task_id == task_id) {
                    item.status = if ok {
                        TaskStatus::Succeeded
                    } else {
                        TaskStatus::Failed
                    };
                    item.status_line = summary.clone();
                    if ok {
                        item.percent = Some(100);
                        if let Some(app_id) = item.op.target_app_id() {
                            finished_app_id = Some(app_id.to_string());
                        }
                        if let LifecycleOp::UpdateRef { ref_id, scope, .. } = &item.op {
                            finished_update_ref = Some((ref_id.clone(), *scope));
                        }
                    }
                } else if let Some(pos) = self
                    .background_tasks
                    .iter()
                    .position(|b| b.task_id == task_id)
                {
                    let bg = self.background_tasks.remove(pos);
                    if ok {
                        if let Some(app_id) = bg.op.target_app_id() {
                            finished_app_id = Some(app_id.to_string());
                        }
                    }
                }
                if let Some(app_id) = finished_app_id {
                    self.detail_needs_perm_refresh = Some(app_id);
                }
                if let Some((done_ref, done_scope)) = finished_update_ref {
                    self.updates
                        .retain(|u| !(u.ref_id == done_ref && u.scope == done_scope));
                    let len = self.updates.len();
                    if len == 0 {
                        self.updates_state.select(None);
                    } else if let Some(sel) = self.updates_state.selected() {
                        self.updates_state.select(Some(sel.min(len - 1)));
                    }
                }
                let queue_idle = self.background_tasks.is_empty()
                    && !self
                        .tasks
                        .iter()
                        .any(|t| matches!(t.status, TaskStatus::Queued | TaskStatus::Running));
                if ok && queue_idle {
                    match self.view {
                        View::Updates => {
                            self.updates_loading = true;
                            self.pending_commands.push(WorkerCommand::CheckUpdates);
                        }
                        View::CleanUnused => {
                            self.unused_loading = true;
                            self.pending_commands.push(WorkerCommand::CheckUnused);
                        }
                        _ => {}
                    }
                }
                self.clamp_queue_scroll();
                self.status_message = summary;
            }
            WorkerEvent::OpCancelled { task_id, summary } => {
                self.cancelling_tasks.remove(&task_id);
                if let Some(pos) = self.tasks.iter().position(|t| t.task_id == task_id) {
                    if self.tasks[pos].status == TaskStatus::Queued {
                        self.tasks.remove(pos);
                    } else {
                        self.tasks[pos].status = TaskStatus::Cancelled;
                        self.tasks[pos].status_line = summary.clone();
                    }
                }
                self.clamp_queue_scroll();
                self.status_message = summary;
            }
            WorkerEvent::UpdatesLoaded(res) => {
                self.updates_loading = false;
                match res {
                    Ok(items) => {
                        self.updates = items;
                        self.updates_error = None;
                        self.updates_state
                            .select((!self.updates.is_empty()).then_some(0));
                        self.status_message =
                            format!("Updates checked: {} pending", self.updates.len());
                    }
                    Err(err) => {
                        self.updates_error = Some(err.clone());
                        self.status_message = format!("Updates check failed: {err}");
                    }
                }
            }
            WorkerEvent::UnusedLoaded(res) => {
                self.unused_loading = false;
                match res {
                    Ok(items) => {
                        self.unused = items;
                        self.unused_error = None;
                        self.unused_state
                            .select((!self.unused.is_empty()).then_some(0));
                        self.status_message =
                            format!("Unused checked: {} ref(s)", self.unused.len());
                    }
                    Err(err) => {
                        self.unused_error = Some(err.clone());
                        self.status_message = format!("Unused check failed: {err}");
                    }
                }
            }
            WorkerEvent::OverridesSaved {
                app_id,
                scope,
                result,
            } => {
                match result {
                    Ok(report) => {
                        if let View::Detail {
                            key, permissions, ..
                        } = &mut self.view
                        {
                            if key.id == app_id && key.scope == scope {
                                *permissions = PermissionState::Ready(report.clone());
                            }
                        }
                        if let Some(modal) = &mut self.overrides_modal {
                            if modal.key.id == app_id && modal.key.scope == scope {
                                modal.pending_saves = modal.pending_saves.saturating_sub(1);
                                if modal.pending_saves == 0 {
                                    modal.switches = build_override_switches(
                                        &report.sections,
                                        report.override_raw.as_deref(),
                                    );
                                    modal.saving = false;
                                }
                                modal.error = None;
                            }
                        }
                        self.status_message =
                            format!("Saved permission overrides for {app_id}");
                    }
                    Err(err) => {
                        if let Some(modal) = &mut self.overrides_modal {
                            if modal.key.id == app_id && modal.key.scope == scope {
                                modal.pending_saves = modal.pending_saves.saturating_sub(1);
                                modal.saving = modal.pending_saves > 0;
                                modal.error = Some(err.clone());
                            }
                        }
                        self.status_message = format!("Save overrides failed: {err}");
                    }
                }
            }
            WorkerEvent::PromoIconReady(path) => {
                self.promo_icon_path = Some(path);
            }
        }
    }

    /// Processes a terminal key event and optionally emits a command for the worker.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<WorkerCommand> {
        if key.kind == KeyEventKind::Release {
            return None;
        }

        if self.confirm_modal.is_some() {
            return self.handle_confirm_key(key);
        }

        if self.overrides_modal.is_some() {
            return self.handle_overrides_key(key);
        }

        if self.queue_modal_open {
            return self.handle_queue_modal_key(key);
        }

        let in_search = matches!(self.view, View::Browse) && self.search_focused;
        if !in_search && !self.view_menu_open {
            if matches!(key.code, KeyCode::Char('i') | KeyCode::Char('I')) {
                self.queue_modal_open = true;
                self.queue_scroll = 0;
                self.queue_cursor = 0;
                return None;
            }
            if matches!(key.code, KeyCode::Char('m') | KeyCode::Char('M')) {
                self.sidebar_open = !self.sidebar_open;
                if self.sidebar_open {
                    self.sidebar_cursor = SidebarSection::all_sections()
                        .iter()
                        .position(|s| s == &self.active_section)
                        .unwrap_or(0);
                }
                return None;
            }
        }

        if self.sidebar_open {
            return self.handle_sidebar_key(key);
        }

        match self.view.clone() {
            View::Detail {
                key: detail_key,
                scroll,
                permissions,
            } => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {
                    self.view = View::Browse;
                    None
                }
                KeyCode::Enter => self.open_detail_confirm_or_cancel(&detail_key),
                KeyCode::Char('o') | KeyCode::Char('O') => {
                    self.open_overrides_modal(&detail_key, &permissions);
                    None
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    if let View::Detail { scroll, .. } = &mut self.view {
                        *scroll = scroll.saturating_add(1);
                    }
                    None
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    if let View::Detail { scroll, .. } = &mut self.view {
                        *scroll = scroll.saturating_sub(1);
                    }
                    None
                }
                KeyCode::PageDown => {
                    if let View::Detail { scroll, .. } = &mut self.view {
                        *scroll = scroll.saturating_add(10);
                    }
                    None
                }
                KeyCode::PageUp => {
                    if let View::Detail { scroll, .. } = &mut self.view {
                        *scroll = scroll.saturating_sub(10);
                    }
                    None
                }
                KeyCode::Char('g') => {
                    let _ = scroll;
                    if let View::Detail { scroll, .. } = &mut self.view {
                        *scroll = 0;
                    }
                    None
                }
                _ => None,
            },
            View::Updates => self.handle_updates_key(key),
            View::CleanUnused => self.handle_clean_unused_key(key),
            View::Browse => {
                if self.view_menu_open {
                    self.handle_view_menu_key(key);
                    None
                } else if self.search_focused {
                    self.handle_search_key(key)
                } else {
                    self.handle_browse_key(key)
                }
            }
        }
    }

    fn handle_sidebar_key(&mut self, key: KeyEvent) -> Option<WorkerCommand> {
        let sections = SidebarSection::all_sections();
        let promo_idx = sections.len();
        let total = promo_idx + 1;
        match key.code {
            KeyCode::Esc => {
                self.sidebar_open = false;
                None
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.sidebar_cursor = (self.sidebar_cursor + 1) % total;
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.sidebar_cursor = if self.sidebar_cursor == 0 {
                    total - 1
                } else {
                    self.sidebar_cursor - 1
                };
                None
            }
            KeyCode::Enter => {
                if self.sidebar_cursor == promo_idx {
                    self.sidebar_open = false;
                    self.open_promo_url();
                    return None;
                }
                let Some(chosen) = sections.get(self.sidebar_cursor).cloned() else {
                    self.sidebar_open = false;
                    return None;
                };
                self.sidebar_open = false;
                self.active_section = chosen.clone();
                match chosen {
                    SidebarSection::Home => {
                        self.active_category = None;
                        self.filter_mode = FilterMode::All;
                        self.view = View::Browse;
                        self.refilter();
                        None
                    }
                    SidebarSection::Installed => {
                        self.active_category = None;
                        self.filter_mode = FilterMode::Installed;
                        self.view = View::Browse;
                        self.refilter();
                        None
                    }
                    SidebarSection::Category(cat) => {
                        self.active_category = Some(cat);
                        self.filter_mode = FilterMode::All;
                        self.view = View::Browse;
                        self.refilter();
                        None
                    }
                    SidebarSection::Updates => {
                        self.view = View::Updates;
                        self.updates_loading = true;
                        self.updates_error = None;
                        Some(WorkerCommand::CheckUpdates)
                    }
                    SidebarSection::CleanUnused => {
                        self.view = View::CleanUnused;
                        self.unused_loading = true;
                        self.unused_error = None;
                        Some(WorkerCommand::CheckUnused)
                    }
                }
            }
            _ => None,
        }
    }

    fn open_promo_url(&mut self) {
        #[cfg(not(test))]
        {
            use std::process::{Command, Stdio};
            match Command::new("xdg-open")
                .arg(AUR_STORE_REPO_URL)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(_) => {
                    self.status_message = format!("Opened {AUR_STORE_REPO_URL} in browser");
                }
                Err(err) => {
                    self.status_message = format!("Failed to open browser: {err}");
                }
            }
        }
        #[cfg(test)]
        {
            self.status_message = format!("Opened {AUR_STORE_REPO_URL} in browser");
        }
    }

    fn reset_to_home(&mut self) {
        self.active_section = SidebarSection::Home;
        self.active_category = None;
        self.filter_mode = FilterMode::All;
        self.view = View::Browse;
        self.refilter();
    }

    fn clamp_queue_scroll(&mut self) {
        let qlen = self.queued_tasks().len();
        self.queue_scroll = self.queue_scroll.min(qlen.saturating_sub(1));
        let total = self.queue_item_count();
        self.queue_cursor = self.queue_cursor.min(total.saturating_sub(1));
    }

    fn handle_updates_key(&mut self, key: KeyEvent) -> Option<WorkerCommand> {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.reset_to_home();
                None
            }
            KeyCode::Char('r') => {
                self.updates_loading = true;
                self.updates_error = None;
                Some(WorkerCommand::CheckUpdates)
            }
            KeyCode::Char('j') | KeyCode::Down => {
                move_list_cursor(&mut self.updates_state, self.updates.len(), 1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                move_list_cursor(&mut self.updates_state, self.updates.len(), -1);
                None
            }
            KeyCode::Enter => {
                if self.updates_loading {
                    self.status_message = "Wait for update check to finish...".into();
                } else if self.updates.is_empty() {
                    self.status_message = "System is up to date (0 pending updates).".into();
                } else {
                    self.confirm_modal = Some(ConfirmModal::UpdateAll {
                        count: self.updates.len(),
                    });
                }
                None
            }
            KeyCode::Char('u') => {
                if self.updates_loading {
                    self.status_message = "Wait for update check to finish...".into();
                    return None;
                }
                let idx = self.updates_state.selected()?;
                let upd = self.updates.get(idx)?.clone();
                self.enqueue_pending_update(&upd)
            }
            _ => None,
        }
    }

    fn handle_clean_unused_key(&mut self, key: KeyEvent) -> Option<WorkerCommand> {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.reset_to_home();
                None
            }
            KeyCode::Char('r') => {
                self.unused_loading = true;
                self.unused_error = None;
                Some(WorkerCommand::CheckUnused)
            }
            KeyCode::Char('j') | KeyCode::Down => {
                move_list_cursor(&mut self.unused_state, self.unused.len(), 1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                move_list_cursor(&mut self.unused_state, self.unused.len(), -1);
                None
            }
            KeyCode::Enter => {
                if self.unused_loading {
                    self.status_message = "Wait for unused scan to finish...".into();
                } else if self.unused.is_empty() {
                    self.status_message = "No unused runtimes or extensions found.".into();
                } else {
                    self.confirm_modal = Some(ConfirmModal::CleanUnused {
                        count: self.unused.len(),
                    });
                }
                None
            }
            _ => None,
        }
    }

    fn open_overrides_modal(&mut self, key: &AppKey, permissions: &PermissionState) {
        let Some(entry) = self.find_by_key(key).cloned() else {
            return;
        };
        let PermissionState::Ready(report) = permissions else {
            self.status_message = "Permissions are still loading...".into();
            return;
        };
        let switches = build_override_switches(&report.sections, report.override_raw.as_deref());
        self.overrides_modal = Some(OverridesModal {
            key: entry.key(),
            app_name: entry.name,
            is_installed: entry.installed.is_some(),
            switches,
            selected: 0,
            saving: false,
            pending_saves: 0,
            error: None,
        });
    }

    fn handle_overrides_key(&mut self, key: KeyEvent) -> Option<WorkerCommand> {
        let mut modal = self.overrides_modal.take()?;
        let len = modal.switches.len();
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('o') | KeyCode::Char('O') => None,
            KeyCode::Char('j') | KeyCode::Down => {
                if len > 0 {
                    modal.selected = (modal.selected + 1) % len;
                }
                self.overrides_modal = Some(modal);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if len > 0 {
                    modal.selected = if modal.selected == 0 {
                        len - 1
                    } else {
                        modal.selected - 1
                    };
                }
                self.overrides_modal = Some(modal);
                None
            }
            KeyCode::Char(' ')
            | KeyCode::Enter
            | KeyCode::Char('l')
            | KeyCode::Right
            | KeyCode::Char('h')
            | KeyCode::Left => {
                let Some(sw) = modal.switches.get_mut(modal.selected) else {
                    self.overrides_modal = Some(modal);
                    return None;
                };
                sw.state = if matches!(key.code, KeyCode::Char('h') | KeyCode::Left) {
                    sw.state.cycle_prev()
                } else {
                    sw.state.cycle_next()
                };
                let change = OverrideChange {
                    key: sw.key,
                    state: sw.state,
                };
                modal.saving = true;
                modal.pending_saves += 1;
                modal.error = None;
                let cmd = WorkerCommand::SaveOverrides {
                    app_id: modal.key.id.clone(),
                    scope: modal.key.scope,
                    is_installed: modal.is_installed,
                    changes: vec![change],
                };
                self.overrides_modal = Some(modal);
                Some(cmd)
            }
            _ => {
                self.overrides_modal = Some(modal);
                None
            }
        }
    }

    fn enqueue_pending_update(&mut self, upd: &PendingUpdate) -> Option<WorkerCommand> {
        let already_queued = self.tasks.iter().any(|t| {
            matches!(t.status, TaskStatus::Queued | TaskStatus::Running)
                && matches!(
                    &t.op,
                    LifecycleOp::UpdateRef { ref_id, scope, .. }
                        if ref_id == &upd.ref_id && *scope == upd.scope
                )
        });
        if already_queued {
            self.queue_modal_open = true;
            return None;
        }
        let icon_path = self
            .apps
            .iter()
            .find(|a| a.id == upd.id)
            .and_then(AppEntry::resolve_icon_path);
        Some(self.enqueue_op(
            LifecycleOp::UpdateRef {
                app_id: upd.id.clone(),
                ref_id: upd.ref_id.clone(),
                scope: upd.scope,
            },
            upd.name.clone(),
            icon_path,
        ))
    }

    fn handle_confirm_key(&mut self, key: KeyEvent) -> Option<WorkerCommand> {
        let mut modal = self.confirm_modal.take()?;
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => None,
            KeyCode::Left
            | KeyCode::Right
            | KeyCode::Char('h')
            | KeyCode::Char('l')
            | KeyCode::Tab => {
                if let ConfirmModal::Install {
                    available_scopes,
                    scope_idx,
                    ..
                } = &mut modal
                {
                    if available_scopes.len() > 1 {
                        *scope_idx = (*scope_idx + 1) % available_scopes.len();
                    }
                } else if let ConfirmModal::Uninstall { delete_data, .. } = &mut modal {
                    *delete_data = !*delete_data;
                }
                self.confirm_modal = Some(modal);
                None
            }
            KeyCode::Char(' ') => {
                if let ConfirmModal::Uninstall { delete_data, .. } = &mut modal {
                    *delete_data = !*delete_data;
                }
                self.confirm_modal = Some(modal);
                None
            }
            KeyCode::Enter => match modal {
                ConfirmModal::Install {
                    key,
                    app_name,
                    icon_path,
                    available_scopes,
                    scope_idx,
                } => {
                    let scope = available_scopes
                        .get(scope_idx)
                        .copied()
                        .unwrap_or(key.scope);
                    Some(self.enqueue_op(
                        LifecycleOp::Install {
                            app_id: key.id,
                            remote: key.remote,
                            scope,
                        },
                        app_name,
                        icon_path,
                    ))
                }
                ConfirmModal::Uninstall {
                    key,
                    app_name,
                    icon_path: _,
                    delete_data,
                } => Some(self.enqueue_background_op(
                    LifecycleOp::Uninstall {
                        app_id: key.id,
                        scope: key.scope,
                        delete_data,
                    },
                    app_name,
                )),
                ConfirmModal::UpdateAll { .. } => {
                    let updates = self.updates.clone();
                    let mut cmds = Vec::with_capacity(updates.len());
                    for upd in &updates {
                        if let Some(cmd) = self.enqueue_pending_update(upd) {
                            cmds.push(cmd);
                        }
                    }
                    let mut it = cmds.into_iter();
                    let first = it.next();
                    self.pending_commands.extend(it);
                    first
                }
                ConfirmModal::CleanUnused { .. } => Some(self.enqueue_background_op(
                    LifecycleOp::CleanUnused,
                    "Unused Flatpak Runtimes".into(),
                )),
            },
            _ => {
                self.confirm_modal = Some(modal);
                None
            }
        }
    }

    fn handle_queue_modal_key(&mut self, key: KeyEvent) -> Option<WorkerCommand> {
        let total = self.queue_item_count();
        let active_offset = usize::from(self.active_task().is_some());
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('i') | KeyCode::Char('I') => {
                self.queue_modal_open = false;
                None
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if self.queue_cursor + 1 < total {
                    self.queue_cursor += 1;
                    if self.queue_cursor >= active_offset + self.queue_scroll + 2 {
                        self.queue_scroll = (self.queue_cursor - active_offset).saturating_sub(1);
                    }
                }
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.queue_cursor = self.queue_cursor.saturating_sub(1);
                if self.queue_cursor >= active_offset {
                    let q_idx = self.queue_cursor - active_offset;
                    self.queue_scroll = self.queue_scroll.min(q_idx);
                } else {
                    self.queue_scroll = 0;
                }
                None
            }
            KeyCode::Char('g') => {
                self.queue_cursor = 0;
                self.queue_scroll = 0;
                None
            }
            KeyCode::Char('G') => {
                if total > 0 {
                    self.queue_cursor = total - 1;
                    self.queue_scroll = self.queued_tasks().len().saturating_sub(1);
                }
                None
            }
            KeyCode::Char('x') | KeyCode::Delete => {
                let id = self.queue_selected_task_id()?;
                self.cancel_task(id)
            }
            KeyCode::Char('c') => {
                self.tasks
                    .retain(|t| matches!(t.status, TaskStatus::Queued | TaskStatus::Running));
                self.queue_scroll = 0;
                self.queue_cursor = 0;
                None
            }
            _ => None,
        }
    }

    fn handle_view_menu_key(&mut self, key: KeyEvent) {
        let modes = self.available_view_modes();
        match key.code {
            KeyCode::Esc | KeyCode::Char('v') | KeyCode::Char('q') => {
                self.view_menu_open = false;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if !modes.is_empty() {
                    self.view_menu_selected = (self.view_menu_selected + 1) % modes.len();
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if !modes.is_empty() {
                    self.view_menu_selected = if self.view_menu_selected == 0 {
                        modes.len() - 1
                    } else {
                        self.view_menu_selected - 1
                    };
                }
            }
            KeyCode::Enter => {
                if let Some(&mode) = modes.get(self.view_menu_selected) {
                    self.view_mode = mode;
                    self.sync_grid_scroll();
                }
                self.view_menu_open = false;
            }
            _ => {}
        }
    }

    fn handle_search_key(&mut self, key: KeyEvent) -> Option<WorkerCommand> {
        match key.code {
            KeyCode::Esc | KeyCode::Enter => {
                self.search_focused = false;
            }
            KeyCode::Backspace => {
                self.query.pop();
                self.refilter();
            }
            KeyCode::Down => self.move_selection(1),
            KeyCode::Up => self.move_selection(-1),
            KeyCode::Char('f') if key.modifiers.contains(KeyModifiers::CONTROL) => {}
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.query.push(c);
                self.refilter();
            }
            _ => {}
        }
        None
    }

    fn handle_browse_key(&mut self, key: KeyEvent) -> Option<WorkerCommand> {
        match key.code {
            KeyCode::Char('/') => {
                self.search_focused = true;
                None
            }
            KeyCode::Char('f') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.search_focused = true;
                None
            }
            KeyCode::Esc => {
                if !self.query.is_empty() {
                    self.query.clear();
                    self.refilter();
                }
                None
            }
            KeyCode::Char('q') => {
                self.should_quit = true;
                None
            }
            KeyCode::Tab => {
                self.filter_mode = match self.filter_mode {
                    FilterMode::All => FilterMode::Installed,
                    FilterMode::Installed => FilterMode::All,
                };
                if self.active_category.is_none() {
                    self.active_section = match self.filter_mode {
                        FilterMode::All => SidebarSection::Home,
                        FilterMode::Installed => SidebarSection::Installed,
                    };
                }
                self.refilter();
                None
            }
            KeyCode::Char('v') => {
                let modes = self.available_view_modes();
                self.view_menu_selected = modes
                    .iter()
                    .position(|&m| m == self.view_mode)
                    .unwrap_or(0);
                self.view_menu_open = true;
                None
            }
            KeyCode::Char('l') | KeyCode::Right => {
                if self.view_mode != ViewMode::List {
                    self.move_selection(1);
                }
                None
            }
            KeyCode::Char('h') | KeyCode::Left => {
                if self.view_mode != ViewMode::List {
                    self.move_selection(-1);
                }
                None
            }
            KeyCode::Char('j') | KeyCode::Down => {
                let step = if self.view_mode == ViewMode::List {
                    1
                } else {
                    self.grid_cols as isize
                };
                self.move_selection(step);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                let step = if self.view_mode == ViewMode::List {
                    -1
                } else {
                    -(self.grid_cols as isize)
                };
                self.move_selection(step);
                None
            }
            KeyCode::PageDown => {
                let step = if self.view_mode == ViewMode::List {
                    self.page_size as isize
                } else {
                    (self.grid_cols * self.grid_rows) as isize
                };
                self.move_selection(step);
                None
            }
            KeyCode::PageUp => {
                let step = if self.view_mode == ViewMode::List {
                    self.page_size as isize
                } else {
                    (self.grid_cols * self.grid_rows) as isize
                };
                self.move_selection(-step);
                None
            }
            KeyCode::Char('g') => {
                if !self.filtered_indices.is_empty() {
                    self.list_state.select(Some(0));
                    self.sync_grid_scroll();
                }
                None
            }
            KeyCode::Char('G') => {
                if !self.filtered_indices.is_empty() {
                    self.list_state.select(Some(self.filtered_indices.len() - 1));
                    self.sync_grid_scroll();
                }
                None
            }
            KeyCode::Char('r') => {
                self.loading = true;
                self.status_message = "Refreshing catalog...".to_string();
                Some(WorkerCommand::LoadCatalog)
            }
            KeyCode::Enter => {
                let entry = self.selected_entry()?.clone();
                let key = entry.key();
                let is_installed = entry.installed.is_some();
                self.view = View::Detail {
                    key: key.clone(),
                    scroll: 0,
                    permissions: PermissionState::Loading,
                };
                Some(WorkerCommand::LoadPermissions {
                    app_id: key.id,
                    scope: key.scope,
                    is_installed,
                })
            }
            _ => None,
        }
    }

    fn refilter(&mut self) {
        self.filtered_indices = filter_apps_with_category(
            &self.apps,
            &self.query,
            self.filter_mode,
            self.active_category.as_deref(),
        );
        self.grid_scroll_row = 0;
        if self.filtered_indices.is_empty() {
            self.list_state.select(None);
        } else {
            self.list_state.select(Some(0));
        }
    }

    fn move_selection(&mut self, delta: isize) {
        let len = self.filtered_indices.len();
        if len == 0 {
            self.list_state.select(None);
            self.grid_scroll_row = 0;
            return;
        }
        let current = self.list_state.selected().unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, (len - 1) as isize) as usize;
        self.list_state.select(Some(next));
        self.sync_grid_scroll();
    }

    fn sync_grid_scroll(&mut self) {
        let Some(sel) = self.list_state.selected() else {
            self.grid_scroll_row = 0;
            return;
        };
        let cols = self.grid_cols.max(1);
        let rows = self.grid_rows.max(1);
        let sel_row = sel / cols;
        if sel_row < self.grid_scroll_row {
            self.grid_scroll_row = sel_row;
        } else if sel_row >= self.grid_scroll_row + rows {
            self.grid_scroll_row = sel_row + 1 - rows;
        }
    }
}

fn move_list_cursor(state: &mut ListState, len: usize, delta: isize) {
    if len == 0 {
        state.select(None);
        return;
    }
    let current = state.selected().unwrap_or(0) as isize;
    let next = (current + delta).clamp(0, (len - 1) as isize) as usize;
    state.select(Some(next));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use flatstore_core::model::{
        AppEntry, FilterMode, InstallScope, InstalledApp, PermissionReport, PermissionSection,
    };
    use flatstore_core::worker::{WorkerCommand, WorkerEvent};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl_key(ch: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
    }

    fn sample_apps() -> Vec<AppEntry> {
        vec![
            AppEntry {
                id: "app.zen_browser.zen".into(),
                name: "Zen".into(),
                summary: "Calm browser".into(),
                description: "Line 1\nLine 2".into(),
                developer: Some("Zen Team".into()),
                license: Some("MPL-2.0".into()),
                homepage: Some("https://zen-browser.app".into()),
                latest_version: Some("1.24.3b".into()),
                download_size: None,
                installed_size: None,
                runtime: Some("org.freedesktop.Platform/x86_64/25.08".into()),
                categories: vec!["Network".into()],
                icon_name: None,
                icons_dir: None,
                remote: "flathub".into(),
                scope: InstallScope::User,
                verified: false,
                monthly_downloads: None,
                installed: Some(InstalledApp {
                    id: "app.zen_browser.zen".into(),
                    name: "Zen".into(),
                    version: "1.24.3b".into(),
                    origin: "flathub".into(),
                    scope: InstallScope::User,
                    arch: "x86_64".into(),
                    branch: "stable".into(),
                    installed_size: None,
                }),
            },
            AppEntry {
                id: "org.gimp.GIMP".into(),
                name: "GIMP".into(),
                summary: "Image editor".into(),
                description: "Edit photos".into(),
                developer: None,
                license: None,
                homepage: None,
                latest_version: Some("3.0.0".into()),
                download_size: None,
                installed_size: None,
                runtime: None,
                categories: vec![],
                icon_name: None,
                icons_dir: None,
                remote: "flathub".into(),
                scope: InstallScope::System,
                verified: false,
                monthly_downloads: None,
                installed: None,
            },
            AppEntry {
                id: "org.quad.Tool".into(),
                name: "Quad".into(),
                summary: "Query tool".into(),
                description: "Desc".into(),
                developer: None,
                license: None,
                homepage: None,
                latest_version: None,
                download_size: None,
                installed_size: None,
                runtime: None,
                categories: vec![],
                icon_name: None,
                icons_dir: None,
                remote: "flathub".into(),
                scope: InstallScope::System,
                verified: false,
                monthly_downloads: None,
                installed: None,
            },
        ]
    }

    #[test]
    fn search_focus_typing_q_appends_char_and_enter_exits_focus() {
        let mut app = TuiApp::new();
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: sample_apps(),
            remotes: vec![],
            warnings: vec![],
        });

        assert!(!app.search_focused());
        app.handle_key(key(KeyCode::Char('/')));
        assert!(app.search_focused());

        app.handle_key(key(KeyCode::Char('q')));
        assert_eq!(app.query(), "q");
        assert!(!app.should_quit());

        let cmd = app.handle_key(key(KeyCode::Enter));
        assert!(cmd.is_none());
        assert!(!app.search_focused());
        assert!(matches!(app.view(), View::Browse));
        assert_eq!(app.query(), "q");

        // Second Enter opens Detail for selected filtered app ("Quad")
        let cmd = app.handle_key(key(KeyCode::Enter));
        assert_eq!(
            cmd,
            Some(WorkerCommand::LoadPermissions {
                app_id: "org.quad.Tool".into(),
                scope: InstallScope::System,
                is_installed: false,
            })
        );
        assert!(matches!(app.view(), View::Detail { .. }));

        // Esc in Detail returns to Browse
        app.handle_key(key(KeyCode::Esc));
        assert!(matches!(app.view(), View::Browse));

        // Esc in Browse (unfocused, non-empty query) clears query
        app.handle_key(key(KeyCode::Esc));
        assert_eq!(app.query(), "");

        // Ctrl+F also enters search focus
        app.handle_key(ctrl_key('f'));
        assert!(app.search_focused());
        app.handle_key(key(KeyCode::Esc));
        assert!(!app.search_focused());

        // q when unfocused in Browse quits
        app.handle_key(key(KeyCode::Char('q')));
        assert!(app.should_quit());
    }

    #[test]
    fn navigation_and_tab_filter_toggle() {
        let mut app = TuiApp::new();
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: sample_apps(),
            remotes: vec![],
            warnings: vec![],
        });

        assert_eq!(app.filter_mode(), FilterMode::All);
        assert_eq!(app.filtered_count(), 3);
        assert_eq!(app.selected_entry().unwrap().id, "org.gimp.GIMP");

        app.handle_key(key(KeyCode::Char('j')));
        assert_eq!(app.selected_entry().unwrap().id, "org.quad.Tool");

        app.handle_key(key(KeyCode::Char('G')));
        assert_eq!(app.selected_entry().unwrap().id, "app.zen_browser.zen");

        app.handle_key(key(KeyCode::Char('g')));
        assert_eq!(app.selected_entry().unwrap().id, "org.gimp.GIMP");

        app.handle_key(key(KeyCode::Tab));
        assert_eq!(app.filter_mode(), FilterMode::Installed);
        assert_eq!(app.filtered_count(), 1);
        assert_eq!(app.selected_entry().unwrap().id, "app.zen_browser.zen");
    }

    #[test]
    fn permissions_event_ignores_mismatched_scope() {
        let mut app = TuiApp::new();
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: sample_apps(),
            remotes: vec![],
            warnings: vec![],
        });
        app.handle_key(key(KeyCode::Tab)); // Installed -> Zen (User)
        let cmd = app.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            cmd,
            Some(WorkerCommand::LoadPermissions {
                scope: InstallScope::User,
                ..
            })
        ));

        // Mismatched System event must be ignored
        app.apply_worker_event(WorkerEvent::PermissionsLoaded {
            app_id: "app.zen_browser.zen".into(),
            scope: InstallScope::System,
            report: Ok(PermissionReport {
                sections: vec![PermissionSection {
                    name: "Context".into(),
                    entries: vec!["wrong=sys".into()],
                }],
                override_path: None,
                override_raw: None,
            }),
        });
        match app.view() {
            View::Detail { permissions, .. } => {
                assert!(matches!(permissions, PermissionState::Loading));
            }
            _ => panic!("expected detail view"),
        }

        // Matching User event updates detail permissions
        app.apply_worker_event(WorkerEvent::PermissionsLoaded {
            app_id: "app.zen_browser.zen".into(),
            scope: InstallScope::User,
            report: Ok(PermissionReport {
                sections: vec![PermissionSection {
                    name: "Context".into(),
                    entries: vec!["shared=network;".into()],
                }],
                override_path: None,
                override_raw: None,
            }),
        });
        match app.view() {
            View::Detail { permissions, .. } => {
                assert!(matches!(permissions, PermissionState::Ready(_)));
            }
            _ => panic!("expected detail view"),
        }
    }

    #[test]
    fn popularity_updated_reorders_browse_list_by_downloads() {
        let mut app = TuiApp::new();
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: sample_apps(),
            remotes: vec![],
            warnings: vec![],
        });
        assert_eq!(app.selected_entry().unwrap().id, "org.gimp.GIMP");

        let mut counts = std::collections::HashMap::new();
        counts.insert("org.quad.Tool".into(), 500_000);
        counts.insert("app.zen_browser.zen".into(), 50_000);
        app.apply_worker_event(WorkerEvent::PopularityUpdated(counts));

        let ordered_ids: Vec<&str> = app.filtered_apps().map(|a| a.id.as_str()).collect();
        assert_eq!(
            ordered_ids,
            vec!["org.quad.Tool", "app.zen_browser.zen", "org.gimp.GIMP"]
        );
    }

    #[test]
    fn view_modes_hide_icon_grid_when_non_kitty_and_default_to_it_on_kitty() {
        let non_kitty = TuiApp::new_with_kitty(false);
        assert_eq!(non_kitty.view_mode(), ViewMode::List);
        assert_eq!(
            non_kitty.available_view_modes(),
            vec![ViewMode::List, ViewMode::CardGrid]
        );

        let kitty = TuiApp::new_with_kitty(true);
        assert_eq!(kitty.view_mode(), ViewMode::IconGrid);
        assert_eq!(
            kitty.available_view_modes(),
            vec![ViewMode::IconGrid, ViewMode::CardGrid, ViewMode::List]
        );
    }

    #[test]
    fn view_menu_popup_opens_with_v_and_switches_mode() {
        let mut app = TuiApp::new_with_kitty(true);
        assert!(!app.view_menu_open());

        app.handle_key(key(KeyCode::Char('v')));
        assert!(app.view_menu_open());

        app.handle_key(key(KeyCode::Char('j'))); // -> CardGrid
        app.handle_key(key(KeyCode::Enter));
        assert!(!app.view_menu_open());
        assert_eq!(app.view_mode(), ViewMode::CardGrid);

        // Esc cancels without changing mode
        app.handle_key(key(KeyCode::Char('v')));
        app.handle_key(key(KeyCode::Char('j')));
        app.handle_key(key(KeyCode::Esc));
        assert!(!app.view_menu_open());
        assert_eq!(app.view_mode(), ViewMode::CardGrid);
    }

    #[test]
    fn grid_navigation_moves_four_ways_across_columns_and_rows() {
        let mut app = TuiApp::new_with_kitty(true);
        let mut apps = sample_apps();
        apps.extend(sample_apps());
        for (i, entry) in apps.iter_mut().enumerate() {
            entry.id = format!("org.app.N{i}");
            entry.name = format!("App {i}");
        }
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps,
            remotes: vec![],
            warnings: vec![],
        });
        app.set_grid_dims(3, 2);

        assert_eq!(app.selected_index(), Some(0));
        app.handle_key(key(KeyCode::Char('l')));
        assert_eq!(app.selected_index(), Some(1));
        app.handle_key(key(KeyCode::Right));
        assert_eq!(app.selected_index(), Some(2));
        app.handle_key(key(KeyCode::Char('j')));
        assert_eq!(app.selected_index(), Some(5));
        app.handle_key(key(KeyCode::Char('h')));
        assert_eq!(app.selected_index(), Some(4));
        app.handle_key(key(KeyCode::Char('k')));
        assert_eq!(app.selected_index(), Some(1));
        app.handle_key(key(KeyCode::Char('g')));
        assert_eq!(app.selected_index(), Some(0));
        app.handle_key(key(KeyCode::Char('G')));
        assert_eq!(app.selected_index(), Some(5));
    }

    #[test]
    fn enter_on_detail_confirms_and_enqueues_multi_app_queue() {
        let mut app = TuiApp::new_with_kitty(false);
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: sample_apps(),
            remotes: vec![flatstore_core::model::RemoteInfo {
                name: "flathub".into(),
                title: "Flathub".into(),
                scope: InstallScope::System,
            }],
            warnings: vec![],
        });

        // Open Detail for first item (org.gimp.GIMP, uninstalled)
        assert_eq!(app.selected_entry().unwrap().id, "org.gimp.GIMP");
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.view(), View::Detail { .. }));

        // Press Enter -> opens Install confirmation modal
        assert!(app.handle_key(key(KeyCode::Enter)).is_none());
        assert!(app.confirm_modal().is_some());

        // Confirm -> emits EnqueueOp and opens queue modal
        let cmd1 = app.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            cmd1,
            Some(WorkerCommand::EnqueueOp {
                task_id: 1,
                op: flatstore_core::model::LifecycleOp::Install {
                    scope: InstallScope::System,
                    ..
                }
            })
        ));
        assert!(app.confirm_modal().is_none());
        assert!(app.queue_modal_open());

        // Toggle queue closed, return to Browse, select second uninstalled app (Quad), queue #2 Install
        app.handle_key(key(KeyCode::Char('i')));
        assert!(!app.queue_modal_open());
        app.handle_key(key(KeyCode::Esc)); // back to Browse
        app.handle_key(key(KeyCode::Char('j'))); // Quad (uninstalled)
        assert_eq!(app.selected_entry().unwrap().id, "org.quad.Tool");
        app.handle_key(key(KeyCode::Enter)); // Detail
        app.handle_key(key(KeyCode::Enter)); // Install confirm modal
        let cmd2 = app.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            cmd2,
            Some(WorkerCommand::EnqueueOp {
                task_id: 2,
                op: flatstore_core::model::LifecycleOp::Install { .. }
            })
        ));
        assert!(app.queue_modal_open());

        // Simulate worker progress across both queued installs
        app.apply_worker_event(WorkerEvent::OpStarted { task_id: 1 });
        app.apply_worker_event(WorkerEvent::OpProgress {
            task_id: 1,
            line: "Downloading 48%".into(),
            percent: Some(48),
        });
        let active = app.active_task().unwrap();
        assert_eq!(active.task_id, 1);
        assert_eq!(active.percent, Some(48));
        assert_eq!(active.status, TaskStatus::Running);
        assert_eq!(app.queued_tasks().len(), 1);
        assert_eq!(app.queued_tasks()[0].task_id, 2);

        app.apply_worker_event(WorkerEvent::OpFinished {
            task_id: 1,
            ok: true,
            summary: "Installed".into(),
        });
        app.apply_worker_event(WorkerEvent::OpStarted { task_id: 2 });
        assert_eq!(app.active_task().unwrap().task_id, 2);
        assert!(app.queued_tasks().is_empty());
        app.apply_worker_event(WorkerEvent::OpFinished {
            task_id: 2,
            ok: true,
            summary: "Installed".into(),
        });
        app.handle_key(key(KeyCode::Char('i'))); // close queue modal

        // Uninstall runs silently in background WITHOUT opening Install & Task Queue modal
        app.handle_key(key(KeyCode::Esc));
        app.handle_key(key(KeyCode::Char('j'))); // Zen (installed)
        assert_eq!(app.selected_entry().unwrap().id, "app.zen_browser.zen");
        app.handle_key(key(KeyCode::Enter)); // Detail
        app.handle_key(key(KeyCode::Enter)); // Uninstall confirm modal
        app.handle_key(key(KeyCode::Char(' '))); // toggle --delete-data
        let cmd3 = app.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            cmd3,
            Some(WorkerCommand::EnqueueOp {
                task_id: 3,
                op: flatstore_core::model::LifecycleOp::Uninstall {
                    delete_data: true,
                    ..
                }
            })
        ));
        assert!(!app.queue_modal_open());
        assert!(app.is_uninstall_pending("app.zen_browser.zen"));
        assert!(app.queued_tasks().is_empty());
        assert_ne!(app.active_task().unwrap().task_id, 3);
        app.apply_worker_event(WorkerEvent::OpFinished {
            task_id: 3,
            ok: true,
            summary: "Uninstalled".into(),
        });
        assert!(!app.is_uninstall_pending("app.zen_browser.zen"));
    }

    #[test]
    fn global_i_toggles_queue_from_browse_and_detail_but_ignores_search() {
        let mut app = TuiApp::new_with_kitty(false);
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: sample_apps(),
            remotes: vec![],
            warnings: vec![],
        });

        // Search focused captures 'i'
        app.handle_key(key(KeyCode::Char('/')));
        app.handle_key(key(KeyCode::Char('i')));
        assert!(!app.queue_modal_open());
        assert_eq!(app.query(), "i");
        app.handle_key(key(KeyCode::Enter));
        app.handle_key(key(KeyCode::Char('i')));
        assert!(app.queue_modal_open());
        app.handle_key(key(KeyCode::Char('I')));
        assert!(!app.queue_modal_open());

        // Clear query and open Detail, then toggle with 'I'
        app.handle_key(key(KeyCode::Char('/')));
        app.handle_key(key(KeyCode::Backspace));
        app.handle_key(key(KeyCode::Enter));
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.view(), View::Detail { .. }));
        app.handle_key(key(KeyCode::Char('I')));
        assert!(app.queue_modal_open());
        app.handle_key(key(KeyCode::Esc));
        assert!(!app.queue_modal_open());
        assert!(matches!(app.view(), View::Detail { .. }));
    }

    #[test]
    fn post_install_syncs_detail_scope_and_reloads_permissions() {
        let mut app = TuiApp::new_with_kitty(false);
        let initial_apps = sample_apps();
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: initial_apps,
            remotes: vec![
                flatstore_core::model::RemoteInfo {
                    name: "flathub".into(),
                    title: "Flathub".into(),
                    scope: InstallScope::System,
                },
                flatstore_core::model::RemoteInfo {
                    name: "flathub".into(),
                    title: "Flathub User".into(),
                    scope: InstallScope::User,
                },
            ],
            warnings: vec![],
        });

        // Select org.gimp.GIMP (System), open Detail, open Confirm, switch scope -> User
        assert_eq!(app.selected_entry().unwrap().id, "org.gimp.GIMP");
        app.handle_key(key(KeyCode::Enter));
        app.handle_key(key(KeyCode::Enter));
        app.handle_key(key(KeyCode::Right)); // switch scope System -> User
        let cmd = app.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            cmd,
            Some(WorkerCommand::EnqueueOp {
                op: flatstore_core::model::LifecycleOp::Install {
                    scope: InstallScope::User,
                    ..
                },
                ..
            })
        ));
        app.handle_key(key(KeyCode::Esc)); // close queue modal, still in Detail

        app.apply_worker_event(WorkerEvent::OpStarted { task_id: 1 });
        app.apply_worker_event(WorkerEvent::OpFinished {
            task_id: 1,
            ok: true,
            summary: "Done".into(),
        });

        let mut updated_apps = sample_apps();
        updated_apps[1].scope = InstallScope::User;
        updated_apps[1].installed = Some(InstalledApp {
            id: "org.gimp.GIMP".into(),
            name: "GIMP".into(),
            version: "3.0.2".into(),
            origin: "flathub".into(),
            scope: InstallScope::User,
            arch: "x86_64".into(),
            branch: "stable".into(),
            installed_size: None,
        });
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: updated_apps,
            remotes: vec![],
            warnings: vec![],
        });

        match app.view() {
            View::Detail { key, .. } => {
                assert_eq!(key.id, "org.gimp.GIMP");
                assert_eq!(key.scope, InstallScope::User);
            }
            other => panic!("expected Detail, got {other:?}"),
        }
        let followups = app.drain_worker_commands();
        assert!(matches!(
            followups.as_slice(),
            [WorkerCommand::LoadPermissions {
                scope: InstallScope::User,
                is_installed: true,
                ..
            }]
        ));
    }

    #[test]
    fn global_m_toggles_sidebar_everywhere_and_navigates_sections() {
        let mut app = TuiApp::new_with_kitty(false);
        let mut apps = sample_apps();
        apps[0].categories = vec!["Network".into()];
        apps[1].categories = vec!["Graphics".into()];
        apps[2].categories = vec!["Development".into()];
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps,
            remotes: vec![],
            warnings: vec![],
        });

        // Search focused ignores 'm'
        app.handle_key(key(KeyCode::Char('/')));
        app.handle_key(key(KeyCode::Char('m')));
        assert!(!app.sidebar_open());
        app.handle_key(key(KeyCode::Backspace));
        app.handle_key(key(KeyCode::Enter));

        // Toggle open/close with m/M
        app.handle_key(key(KeyCode::Char('m')));
        assert!(app.sidebar_open());
        app.handle_key(key(KeyCode::Char('M')));
        assert!(!app.sidebar_open());

        // From Detail screen, press M -> select Updates -> CheckUpdates emitted & sidebar closes
        app.handle_key(key(KeyCode::Enter)); // Detail
        assert!(matches!(app.view(), View::Detail { .. }));
        app.handle_key(key(KeyCode::Char('M')));
        assert!(app.sidebar_open());
        app.handle_key(key(KeyCode::Char('j'))); // Installed
        app.handle_key(key(KeyCode::Char('j'))); // Updates
        let cmd = app.handle_key(key(KeyCode::Enter));
        assert_eq!(cmd, Some(WorkerCommand::CheckUpdates));
        assert!(!app.sidebar_open());
        assert!(matches!(app.view(), View::Updates));

        // Receive updates and confirm Update All -> queues individual UpdateRef cards
        app.apply_worker_event(WorkerEvent::UpdatesLoaded(Ok(vec![
            flatstore_core::model::PendingUpdate {
                id: "app.zen_browser.zen".into(),
                ref_id: "app/app.zen_browser.zen/x86_64/stable".into(),
                name: "Zen".into(),
                version: "1.25".into(),
                origin: "flathub".into(),
                scope: InstallScope::User,
            },
            flatstore_core::model::PendingUpdate {
                id: "org.gimp.GIMP".into(),
                ref_id: "app/org.gimp.GIMP/x86_64/stable".into(),
                name: "GIMP".into(),
                version: "3.0.1".into(),
                origin: "flathub".into(),
                scope: InstallScope::System,
            },
        ])));
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            app.confirm_modal(),
            Some(ConfirmModal::UpdateAll { count: 2 })
        ));
        let op_cmd = app.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            op_cmd,
            Some(WorkerCommand::EnqueueOp {
                op: LifecycleOp::UpdateRef { .. },
                ..
            })
        ));
        let extra = app.drain_worker_commands();
        assert_eq!(extra.len(), 1);
        assert!(matches!(
            extra[0],
            WorkerCommand::EnqueueOp {
                op: LifecycleOp::UpdateRef { .. },
                ..
            }
        ));
        assert!(app.queue_modal_open());
        assert_eq!(app.queued_tasks().len(), 2);
        app.handle_key(key(KeyCode::Esc)); // close queue modal

        // Switch via Sidebar -> Clean Unused
        app.handle_key(key(KeyCode::Char('m')));
        app.handle_key(key(KeyCode::Char('j'))); // Clean Unused
        let cmd_unused = app.handle_key(key(KeyCode::Enter));
        assert_eq!(cmd_unused, Some(WorkerCommand::CheckUnused));
        assert!(matches!(app.view(), View::CleanUnused));
        app.apply_worker_event(WorkerEvent::UnusedLoaded(Ok(vec![
            flatstore_core::model::UnusedRef {
                ref_id: "org.freedesktop.Platform/24.08".into(),
                name: "org.freedesktop.Platform".into(),
                scope: InstallScope::System,
            },
        ])));
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            app.confirm_modal(),
            Some(ConfirmModal::CleanUnused { count: 1 })
        ));
        app.handle_key(key(KeyCode::Esc));

        // Switch via Sidebar -> Category ("Graphics" = GIMP)
        app.handle_key(key(KeyCode::Char('m')));
        // Moves down from CleanUnused(3) -> Categories list: AudioVideo(4), Development(5), Education(6), Game(7), Graphics(8)
        for _ in 0..5 {
            app.handle_key(key(KeyCode::Char('j')));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.view(), View::Browse));
        let visible: Vec<&str> = app.filtered_apps().map(|a| a.id.as_str()).collect();
        assert_eq!(visible, vec!["org.gimp.GIMP"]);
    }

    #[test]
    fn o_on_detail_opens_overrides_modal_and_cycles_three_states() {
        let mut app = TuiApp::new_with_kitty(false);
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: sample_apps(),
            remotes: vec![],
            warnings: vec![],
        });
        // Open Zen (installed) -> Detail
        app.handle_key(key(KeyCode::Char('j')));
        app.handle_key(key(KeyCode::Char('j')));
        app.handle_key(key(KeyCode::Enter));
        app.apply_worker_event(WorkerEvent::PermissionsLoaded {
            app_id: "app.zen_browser.zen".into(),
            scope: InstallScope::User,
            report: Ok(PermissionReport {
                sections: vec![PermissionSection {
                    name: "Context".into(),
                    entries: vec!["shared=network;".into(), "filesystems=home:ro;".into()],
                }],
                override_path: None,
                override_raw: None,
            }),
        });

        app.handle_key(key(KeyCode::Char('o')));
        let modal = app.overrides_modal().expect("overrides modal open");
        assert_eq!(modal.switches.len(), 13);
        assert_eq!(modal.switches[0].key, "network");
        assert!(modal.switches[0].base_allowed);
        assert_eq!(modal.switches[0].state, flatstore_core::model::OverrideState::Default);

        // Space cycles Default -> Allow and emits SaveOverrides
        let cmd1 = app.handle_key(key(KeyCode::Char(' ')));
        assert!(matches!(
            cmd1,
            Some(WorkerCommand::SaveOverrides {
                scope: InstallScope::User,
                is_installed: true,
                ..
            })
        ));
        assert_eq!(
            app.overrides_modal().unwrap().switches[0].state,
            flatstore_core::model::OverrideState::Allow
        );

        // Save completes and reloads report cleanly while preserving cursor
        app.apply_worker_event(WorkerEvent::OverridesSaved {
            app_id: "app.zen_browser.zen".into(),
            scope: InstallScope::User,
            result: Ok(PermissionReport {
                sections: vec![PermissionSection {
                    name: "Context".into(),
                    entries: vec!["shared=network;".into()],
                }],
                override_path: None,
                override_raw: Some("[Context]\nshared=network;\n".into()),
            }),
        });
        assert!(!app.overrides_modal().unwrap().saving);

        // Next cycle Allow -> Deny
        let cmd2 = app.handle_key(key(KeyCode::Char('l')));
        assert!(matches!(cmd2, Some(WorkerCommand::SaveOverrides { .. })));
        assert_eq!(
            app.overrides_modal().unwrap().switches[0].state,
            flatstore_core::model::OverrideState::Deny
        );

        // Esc closes cleanly
        app.handle_key(key(KeyCode::Esc));
        assert!(app.overrides_modal().is_none());
    }

    #[test]
    fn esc_from_updates_resets_category_and_filter_to_home() {
        let mut app = TuiApp::new_with_kitty(false);
        let mut apps = sample_apps();
        apps[0].categories = vec!["Network".into()];
        apps[1].categories = vec!["Graphics".into()];
        apps[2].categories = vec!["Development".into()];
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps,
            remotes: vec![],
            warnings: vec![],
        });

        // Pick Category Graphics -> 1 app visible
        app.handle_key(key(KeyCode::Char('m')));
        for _ in 0..8 {
            app.handle_key(key(KeyCode::Char('j')));
        }
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.filtered_count(), 1);

        // Move to Updates, then press Esc -> returns to Home with all 3 apps!
        app.handle_key(key(KeyCode::Char('m')));
        // Wrap or go up back to Updates (index 2)
        for _ in 0..6 {
            app.handle_key(key(KeyCode::Char('k')));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.view(), View::Updates));
        app.handle_key(key(KeyCode::Esc));
        assert!(matches!(app.view(), View::Browse));
        assert_eq!(app.active_section(), &SidebarSection::Home);
        assert_eq!(app.active_category(), None);
        assert_eq!(app.filtered_count(), 3);
    }

    #[test]
    fn rapid_override_toggles_keep_latest_state_across_stale_reply() {
        let mut app = TuiApp::new_with_kitty(false);
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: sample_apps(),
            remotes: vec![],
            warnings: vec![],
        });
        app.handle_key(key(KeyCode::Enter));
        app.apply_worker_event(WorkerEvent::PermissionsLoaded {
            app_id: "org.gimp.GIMP".into(),
            scope: InstallScope::System,
            report: Ok(PermissionReport {
                sections: vec![],
                override_path: None,
                override_raw: None,
            }),
        });
        app.handle_key(key(KeyCode::Char('o')));
        app.handle_key(key(KeyCode::Char(' '))); // #1 -> Allow (pending_saves = 1)
        app.handle_key(key(KeyCode::Char(' '))); // #2 -> Deny (pending_saves = 2)

        // Reply #1 arrives while #2 is still in flight -> must NOT reset to Allow
        app.apply_worker_event(WorkerEvent::OverridesSaved {
            app_id: "org.gimp.GIMP".into(),
            scope: InstallScope::System,
            result: Ok(PermissionReport {
                sections: vec![],
                override_path: None,
                override_raw: Some("[Context]\nshared=network;\n".into()),
            }),
        });
        let modal = app.overrides_modal().unwrap();
        assert!(modal.saving);
        assert_eq!(modal.switches[0].state, flatstore_core::model::OverrideState::Deny);

        // Reply #2 settles -> saving clears cleanly
        app.apply_worker_event(WorkerEvent::OverridesSaved {
            app_id: "org.gimp.GIMP".into(),
            scope: InstallScope::System,
            result: Ok(PermissionReport {
                sections: vec![],
                override_path: None,
                override_raw: Some("[Context]\nshared=!network;\n".into()),
            }),
        });
        assert!(!app.overrides_modal().unwrap().saving);
    }

    #[test]
    fn per_app_installing_state_blocks_duplicate_enqueue_without_blocking_other_apps() {
        let mut app = TuiApp::new_with_kitty(false);
        let apps = sample_apps();
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: apps.clone(),
            remotes: vec![],
            warnings: vec![],
        });

        // Queue Install for org.gimp.GIMP (index 0)
        app.handle_key(key(KeyCode::Enter)); // Detail GIMP
        app.handle_key(key(KeyCode::Enter)); // Confirm
        let cmd = app.handle_key(key(KeyCode::Enter)); // Enqueue
        assert!(matches!(cmd, Some(WorkerCommand::EnqueueOp { task_id: 1, .. })));
        app.handle_key(key(KeyCode::Char('i'))); // Close queue modal quickly
        assert!(!app.queue_modal_open());

        // Still on GIMP Detail: state is Queued -> pressing Enter cancels task #1 (no duplicate enqueue!)
        assert_eq!(
            app.app_lifecycle_state(app.find_by_key(&apps[1].key()).unwrap()),
            AppLifecycleState::Queued
        );
        let cancel_q = app.handle_key(key(KeyCode::Enter));
        assert_eq!(cancel_q, Some(WorkerCommand::CancelOp { task_id: 1 }));
        assert_eq!(
            app.app_lifecycle_state(app.find_by_key(&apps[1].key()).unwrap()),
            AppLifecycleState::Cancelling
        );
        app.apply_worker_event(WorkerEvent::OpCancelled {
            task_id: 1,
            summary: "Install (sys) cancelled".into(),
        });
        assert_eq!(
            app.app_lifecycle_state(app.find_by_key(&apps[1].key()).unwrap()),
            AppLifecycleState::NotInstalled
        );

        // Re-install GIMP as task #2 and start it -> state becomes Installing
        app.handle_key(key(KeyCode::Enter)); // Confirm
        let cmd_re = app.handle_key(key(KeyCode::Enter)); // Enqueue #2
        assert!(matches!(cmd_re, Some(WorkerCommand::EnqueueOp { task_id: 2, .. })));
        app.handle_key(key(KeyCode::Char('i'))); // Close queue modal
        app.apply_worker_event(WorkerEvent::OpStarted { task_id: 2 });
        assert_eq!(
            app.app_lifecycle_state(app.find_by_key(&apps[1].key()).unwrap()),
            AppLifecycleState::Installing
        );

        // Exit to Browse, open Quad (another uninstalled app) -> still NotInstalled and CAN be installed!
        app.handle_key(key(KeyCode::Esc));
        app.handle_key(key(KeyCode::Char('j')));
        assert_eq!(app.selected_entry().unwrap().id, "org.quad.Tool");
        assert_eq!(
            app.app_lifecycle_state(app.selected_entry().unwrap()),
            AppLifecycleState::NotInstalled
        );
        app.handle_key(key(KeyCode::Enter)); // Detail Quad
        app.handle_key(key(KeyCode::Enter)); // Confirm Quad
        assert!(app.confirm_modal().is_some());
        let cmd3 = app.handle_key(key(KeyCode::Enter)); // Enqueue #3 (Quad)
        assert!(matches!(cmd3, Some(WorkerCommand::EnqueueOp { task_id: 3, .. })));

        // Inside Install & Task Queue modal: navigate j/k and press x on Quad (#3) to cancel it!
        assert_eq!(app.queue_selected_task_id(), Some(2));
        app.handle_key(key(KeyCode::Char('j')));
        assert_eq!(app.queue_selected_task_id(), Some(3));
        let cancel_x = app.handle_key(key(KeyCode::Char('x')));
        assert_eq!(cancel_x, Some(WorkerCommand::CancelOp { task_id: 3 }));
        app.apply_worker_event(WorkerEvent::OpCancelled {
            task_id: 3,
            summary: "Install (sys) cancelled".into(),
        });
        assert!(app.queued_tasks().is_empty());
        app.handle_key(key(KeyCode::Char('i'))); // Close queue modal

        // Re-open GIMP Detail -> STILL Installing (#2), and pressing Enter sends CancelOp(2)!
        app.handle_key(key(KeyCode::Esc));
        app.handle_key(key(KeyCode::Char('k')));
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(
            app.handle_key(key(KeyCode::Enter)),
            Some(WorkerCommand::CancelOp { task_id: 2 })
        );
    }

    #[test]
    fn sidebar_promo_box_can_be_selected_and_opens_github_url() {
        let mut app = TuiApp::new_with_kitty(false);
        app.handle_key(key(KeyCode::Char('m')));
        assert!(app.sidebar_open());
        assert!(!app.is_promo_selected());

        // Press k / Up from index 0 wraps straight to the AUR-Store promo box
        app.handle_key(key(KeyCode::Char('k')));
        assert!(app.is_promo_selected());

        // Pressing Enter opens AUR-Store GitHub URL and preserves active_section
        let cmd = app.handle_key(key(KeyCode::Enter));
        assert!(cmd.is_none());
        assert!(!app.sidebar_open());
        assert_eq!(app.active_section(), &SidebarSection::Home);
        assert!(app.status_message().contains(AUR_STORE_REPO_URL));
    }
}
