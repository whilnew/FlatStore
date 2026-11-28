use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use flatstore_core::model::{AppEntry, AppKey, FilterMode, PermissionReport};
use flatstore_core::popularity::apply_popularity;
use flatstore_core::search::filter_apps;
use flatstore_core::worker::{WorkerCommand, WorkerEvent};
use ratatui::widgets::ListState;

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
    pub fn label(self) -> &'static str {
        match self {
            Self::List => "List",
            Self::CardGrid => "Card Grid",
            Self::IconGrid => "Icon Grid (Kitty)",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::List => "Single-row per app with full summary",
            Self::CardGrid => "Periodic-table style text tiles",
            Self::IconGrid => "Tiles with Kitty PNG icon on top, name below",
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
}

/// Pure, testable TUI state machine.
pub struct TuiApp {
    apps: Vec<AppEntry>,
    filtered_indices: Vec<usize>,
    list_state: ListState,
    filter_mode: FilterMode,
    query: String,
    search_focused: bool,
    view: View,
    kitty_supported: bool,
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
        let default_mode = if kitty_supported {
            ViewMode::IconGrid
        } else {
            ViewMode::List
        };
        Self {
            apps: Vec::new(),
            filtered_indices: Vec::new(),
            list_state: ListState::default(),
            filter_mode: FilterMode::All,
            query: String::new(),
            search_focused: false,
            view: View::Browse,
            kitty_supported,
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

    pub fn kitty_supported(&self) -> bool {
        self.kitty_supported
    }

    pub fn available_view_modes(&self) -> Vec<ViewMode> {
        if self.kitty_supported {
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
                self.warnings = warnings;
                self.refilter();

                if let View::Detail { key, .. } = &self.view {
                    if self.find_by_key(key).is_none() {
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
                    remotes.len(),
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
            WorkerEvent::UpdatesLoaded(_)
            | WorkerEvent::UnusedLoaded(_)
            | WorkerEvent::OpStarted { .. }
            | WorkerEvent::OpProgress { .. }
            | WorkerEvent::OpFinished { .. }
            | WorkerEvent::OverridesSaved { .. } => {}
        }
    }

    /// Processes a terminal key event and optionally emits a command for the worker.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<WorkerCommand> {
        if key.kind == KeyEventKind::Release {
            return None;
        }

        match &mut self.view {
            View::Detail { scroll, .. } => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {
                    self.view = View::Browse;
                    None
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    *scroll = scroll.saturating_add(1);
                    None
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    *scroll = scroll.saturating_sub(1);
                    None
                }
                KeyCode::PageDown => {
                    *scroll = scroll.saturating_add(10);
                    None
                }
                KeyCode::PageUp => {
                    *scroll = scroll.saturating_sub(10);
                    None
                }
                KeyCode::Char('g') => {
                    *scroll = 0;
                    None
                }
                _ => None,
            },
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
        self.filtered_indices = filter_apps(&self.apps, &self.query, self.filter_mode);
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
}
