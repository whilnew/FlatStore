use std::collections::HashMap;
use std::path::PathBuf;

use flatstore_core::model::{AppEntry, FilterMode, OverrideGroup, OverrideState};
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Gauge, List, ListItem, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{
    AppLifecycleState, ConfirmModal, OverridesModal, PermissionState, SidebarSection,
    TaskQueueItem, TaskStatus, TuiApp, View, ViewMode, AUR_STORE_PROMO_TEXT, AUR_STORE_REPO_URL,
};
use crate::kitty::{placeholder_symbol, IconPlacement};

/// Metadata produced during frame rendering for post-draw Kitty icon placement.
#[derive(Clone, Debug, Default)]
pub struct RenderFrameInfo {
    pub should_render_icons: bool,
    pub icon_placements: Vec<IconPlacement>,
}

#[cfg(test)]
pub fn render(frame: &mut Frame<'_>, app: &mut TuiApp) -> RenderFrameInfo {
    render_with_placeholders(frame, app, None)
}

pub fn render_with_placeholders(
    frame: &mut Frame<'_>,
    app: &mut TuiApp,
    placeholder_ids: Option<&HashMap<PathBuf, u8>>,
) -> RenderFrameInfo {
    let area = frame.area();
    let overlay_open = app.queue_modal_open()
        || app.confirm_modal().is_some()
        || app.overrides_modal().is_some()
        || app.view_menu_open();
    let bg_placeholders = if overlay_open { None } else { placeholder_ids };

    let narrow_sidebar_drawer = app.sidebar_open() && area.width < 60;
    let mut sidebar_frame_info = RenderFrameInfo::default();
    let content_area = if app.sidebar_open() && !narrow_sidebar_drawer {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(26), Constraint::Min(30)])
            .split(area);
        render_sidebar(
            frame,
            cols[0],
            app,
            bg_placeholders,
            !overlay_open,
            &mut sidebar_frame_info,
        );
        cols[1]
    } else {
        area
    };

    let mut frame_info = match app.view().clone() {
        View::Browse => render_browse(frame, content_area, app, bg_placeholders),
        View::Detail {
            key,
            scroll,
            permissions,
        } => {
            if let Some(entry) = app.find_by_key(&key).cloned() {
                render_detail(
                    frame,
                    content_area,
                    &entry,
                    &DetailRenderContext {
                        scroll,
                        permissions: &permissions,
                        kitty_supported: app.kitty_supported() && !overlay_open,
                        lifecycle_state: app.app_lifecycle_state(&entry),
                        placeholder_ids: bg_placeholders,
                    },
                )
            } else {
                render_browse(frame, content_area, app, bg_placeholders)
            }
        }
        View::Updates => {
            render_updates(frame, content_area, app);
            RenderFrameInfo::default()
        }
        View::CleanUnused => {
            render_clean_unused(frame, content_area, app);
            RenderFrameInfo::default()
        }
    };

    if narrow_sidebar_drawer {
        let drawer_w = 24u16.min(area.width.saturating_sub(2));
        let drawer_rect = Rect::new(area.x, area.y, drawer_w, area.height);
        frame.render_widget(Clear, drawer_rect);
        if drawer_w > 0 {
            frame_info.icon_placements.retain(|p| p.area.x >= drawer_rect.x + drawer_rect.width);
        }
        render_sidebar(
            frame,
            drawer_rect,
            app,
            bg_placeholders,
            !overlay_open,
            &mut sidebar_frame_info,
        );
    }

    if sidebar_frame_info.should_render_icons {
        frame_info.should_render_icons = true;
    }
    frame_info
        .icon_placements
        .extend(sidebar_frame_info.icon_placements);

    if app.queue_modal_open() {
        frame_info.should_render_icons = false;
        frame_info.icon_placements.clear();
        render_queue_modal(frame, area, app, placeholder_ids, &mut frame_info);
    }

    if let Some(modal) = app.confirm_modal() {
        frame_info.should_render_icons = false;
        frame_info.icon_placements.clear();
        render_confirm_modal(frame, area, modal);
    }

    if let Some(modal) = app.overrides_modal() {
        frame_info.should_render_icons = false;
        frame_info.icon_placements.clear();
        render_overrides_modal(frame, area, modal);
    }

    frame_info
}

fn render_browse(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &mut TuiApp,
    placeholder_ids: Option<&HashMap<PathBuf, u8>>,
) -> RenderFrameInfo {
    let mut frame_info = RenderFrameInfo::default();
    let has_warnings = app.env_warning().is_some() || !app.warnings().is_empty();
    let footer_height = if has_warnings { 3 } else { 2 };
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(5),
            Constraint::Length(footer_height),
        ])
        .split(area);

    let top = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(28), Constraint::Length(34)])
        .split(outer[0]);

    let search_border = if app.search_focused() {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let cursor = if app.search_focused() { "_" } else { "" };
    let search_text = if app.query().is_empty() && !app.search_focused() {
        Span::styled(
            "Press / or Ctrl+F to search...",
            Style::default().fg(Color::DarkGray),
        )
    } else {
        Span::raw(format!("{}{}", app.query(), cursor))
    };
    let search_widget = Paragraph::new(Line::from(search_text)).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(search_border)
            .title(" Search "),
    );
    frame.render_widget(search_widget, top[0]);

    let all_style = if app.filter_mode() == FilterMode::All {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let inst_style = if app.filter_mode() == FilterMode::Installed {
        Style::default()
            .fg(Color::Green)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let tabs = Paragraph::new(Line::from(vec![
        Span::styled(format!(" All ({}) ", app.total_count()), all_style),
        Span::raw("│"),
        Span::styled(format!(" Installed ({}) ", app.installed_count()), inst_style),
    ]))
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::DarkGray))
            .title(" Filter (Tab) "),
    );
    frame.render_widget(tabs, top[1]);

    let cat_badge = app
        .active_category()
        .map(|c| format!(" [{c}]"))
        .unwrap_or_default();
    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(format!(
            " Flat Store{cat_badge} — {} ({}) ",
            app.view_mode().label_for(app.graphics()),
            app.filtered_count()
        ));

    let inner = list_block.inner(outer[1]);
    app.set_page_size(inner.height as usize);

    if app.is_loading() && app.total_count() == 0 {
        let loading = Paragraph::new("Loading AppStream & Flatpak catalog...")
            .style(Style::default().fg(Color::Yellow))
            .block(list_block);
        frame.render_widget(loading, outer[1]);
    } else if app.filtered_count() == 0 {
        let empty = Paragraph::new("No matching applications.")
            .style(Style::default().fg(Color::DarkGray))
            .block(list_block);
        frame.render_widget(empty, outer[1]);
    } else {
        match app.view_mode() {
            ViewMode::List => {
                let row_width = inner.width.saturating_sub(2) as usize;
                let items: Vec<ListItem<'_>> = app
                    .filtered_apps()
                    .map(|entry| format_list_item(entry, row_width))
                    .collect();

                let list = List::new(items)
                    .block(list_block)
                    .highlight_style(
                        Style::default()
                            .bg(Color::DarkGray)
                            .fg(Color::White)
                            .add_modifier(Modifier::BOLD),
                    )
                    .highlight_symbol("> ");
                frame.render_stateful_widget(list, outer[1], app.list_state_mut());
            }
            ViewMode::CardGrid => {
                frame.render_widget(list_block, outer[1]);
                render_grid(frame, inner, app, false, placeholder_ids, &mut frame_info);
            }
            ViewMode::IconGrid => {
                frame.render_widget(list_block, outer[1]);
                let modal_active = app.view_menu_open()
                    || app.queue_modal_open()
                    || app.confirm_modal().is_some()
                    || app.overrides_modal().is_some();
                if !modal_active {
                    frame_info.should_render_icons = true;
                }
                render_grid(frame, inner, app, true, placeholder_ids, &mut frame_info);
            }
        }
    }

    let status_text = if let Some(q_badge) = app.queue_status_badge() {
        format!("{}   |   {q_badge}", app.status_message())
    } else {
        app.status_message().to_string()
    };
    let mut footer_lines = vec![Line::from(Span::styled(
        status_text,
        Style::default().fg(Color::Cyan),
    ))];
    if let Some(env_warn) = app.env_warning() {
        footer_lines.push(Line::from(Span::styled(
            format!("Warning: {env_warn}"),
            Style::default().fg(Color::Yellow),
        )));
    } else if let Some(first_warn) = app.warnings().first() {
        let extra = app.warnings().len().saturating_sub(1);
        let suffix = if extra > 0 {
            format!(" (+{extra} more)")
        } else {
            String::new()
        };
        footer_lines.push(Line::from(Span::styled(
            format!("Warning: {first_warn}{suffix}"),
            Style::default().fg(Color::Yellow),
        )));
    }
    let nav_hint = if app.view_mode() == ViewMode::List {
        "j/k: Move"
    } else {
        "h/j/k/l: Grid"
    };
    footer_lines.push(Line::from(Span::styled(
        format!("m: Menu  /: Search  v: View  i: Queue  Tab: Filter  {nav_hint}  Enter: Details  r: Refresh  q: Quit"),
        Style::default().fg(Color::DarkGray),
    )));
    let footer = Paragraph::new(footer_lines);
    frame.render_widget(footer, outer[2]);

    // Show centered view_menu relative to full outer `area` passed in (`content_area` here is fine too)
    if app.view_menu_open() {
        frame_info.should_render_icons = false;
        frame_info.icon_placements.clear();
        render_view_menu(frame, area, app);
    }

    frame_info
}

fn wrapped_word_line_count(text: &str, width: u16) -> u16 {
    let w = width.max(1) as usize;
    let mut lines = 1usize;
    let mut col = 0usize;
    for word in text.split_whitespace() {
        let len = word.chars().count();
        if col == 0 {
            if len > w {
                lines += (len - 1) / w;
                col = ((len - 1) % w) + 1;
            } else {
                col = len;
            }
        } else if col + 1 + len <= w {
            col += 1 + len;
        } else {
            lines += 1;
            if len > w {
                lines += (len - 1) / w;
                col = ((len - 1) % w) + 1;
            } else {
                col = len;
            }
        }
    }
    lines as u16
}

fn render_sidebar(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &TuiApp,
    placeholder_ids: Option<&HashMap<PathBuf, u8>>,
    allow_kitty_icons: bool,
    frame_info: &mut RenderFrameInfo,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(" Menu (m) ");
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width < 8 || inner.height < 4 {
        return;
    }

    let promo_inner_w = inner.width.saturating_sub(2);
    let promo_para = Paragraph::new(AUR_STORE_PROMO_TEXT)
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: true });
    let promo_text_rows = wrapped_word_line_count(AUR_STORE_PROMO_TEXT, promo_inner_w);
    let url_para = Paragraph::new(AUR_STORE_REPO_URL)
        .alignment(Alignment::Center)
        .style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::UNDERLINED),
        )
        .wrap(Wrap { trim: false });
    let url_rows = (AUR_STORE_REPO_URL.chars().count() as u16)
        .div_ceil(promo_inner_w.max(1))
        .max(1);

    let promo_box_height = if app.kitty_supported() {
        // Borders (2) + Kitty icon (3) + spacer (1) + promo text
        2 + 3 + 1 + promo_text_rows
    } else {
        // Borders (2) + promo text + spacer (1) + GitHub URL (no top padding)
        2 + promo_text_rows + 1 + url_rows
    };

    let (menu_area, promo_area) = if promo_inner_w >= 8 && inner.height >= promo_box_height + 5 {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(4), Constraint::Length(promo_box_height)])
            .split(inner);
        (chunks[0], Some(chunks[1]))
    } else {
        (inner, None)
    };

    let sections = SidebarSection::all_sections();
    let mut lines: Vec<Line<'_>> = Vec::with_capacity(sections.len() + 3);
    let mut categories_header_added = false;
    let mut cursor_line_idx = 0u16;

    for (idx, sec) in sections.iter().enumerate() {
        if matches!(sec, SidebarSection::Category(_)) && !categories_header_added {
            categories_header_added = true;
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                " Categories",
                Style::default()
                    .fg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD),
            )));
        }

        if idx == app.sidebar_cursor() {
            cursor_line_idx = lines.len() as u16;
        }

        let is_cursor = idx == app.sidebar_cursor();
        let is_active = sec == app.active_section();
        let marker = if is_cursor {
            ">"
        } else if is_active {
            "●"
        } else {
            " "
        };
        let indent = if matches!(sec, SidebarSection::Category(_)) {
            "  "
        } else {
            " "
        };
        let style = if is_cursor {
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else if is_active {
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        lines.push(Line::from(Span::styled(
            format!("{marker}{indent}{}", sec.label()),
            style,
        )));
    }

    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        " Enter: Open  Esc/m: Close",
        Style::default().fg(Color::DarkGray),
    )));

    let visible_h = menu_area.height.max(1);
    let scroll_y = if app.is_promo_selected() {
        (lines.len() as u16).saturating_sub(visible_h)
    } else {
        cursor_line_idx.saturating_sub(visible_h.saturating_sub(2))
    };
    let sidebar_widget = Paragraph::new(lines).scroll((scroll_y, 0));
    frame.render_widget(sidebar_widget, menu_area);

    if let Some(promo_rect) = promo_area {
        let is_selected = app.is_promo_selected();
        let border_color = if is_selected {
            Color::Green
        } else {
            Color::Yellow
        };
        let title = if is_selected {
            " > AUR-Store "
        } else {
            " AUR-Store "
        };
        let promo_block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(border_color))
            .title(title);
        let promo_inner = promo_block.inner(promo_rect);
        frame.render_widget(promo_block, promo_rect);

        if promo_inner.width == 0 || promo_inner.height == 0 {
            return;
        }

        if app.kitty_supported() {
            let icon_w = 6.min(promo_inner.width);
            let icon_h = 3.min(promo_inner.height);
            let icon_x = promo_inner.x + promo_inner.width.saturating_sub(icon_w) / 2;
            let icon_rect = Rect::new(icon_x, promo_inner.y, icon_w, icon_h);
            if allow_kitty_icons {
                if let Some(path) = app.promo_icon_path() {
                    if let Some(ids) = placeholder_ids {
                        if let Some(&id) = ids.get(path) {
                            render_placeholder_cells(frame.buffer_mut(), icon_rect, id);
                        }
                    }
                    frame_info.should_render_icons = true;
                    frame_info.icon_placements.push(IconPlacement {
                        path: Some(path.clone()),
                        area: icon_rect,
                    });
                }
            }

            let text_y = promo_inner.y + 4;
            if text_y < promo_inner.y + promo_inner.height {
                let text_rect = Rect::new(
                    promo_inner.x,
                    text_y,
                    promo_inner.width,
                    (promo_inner.y + promo_inner.height - text_y).min(promo_text_rows),
                );
                frame.render_widget(promo_para, text_rect);
            }
        } else {
            let text_h = promo_text_rows.min(promo_inner.height);
            let text_rect = Rect::new(promo_inner.x, promo_inner.y, promo_inner.width, text_h);
            frame.render_widget(promo_para, text_rect);

            let url_y = promo_inner.y + text_h + 1;
            if url_y < promo_inner.y + promo_inner.height {
                let url_rect = Rect::new(
                    promo_inner.x,
                    url_y,
                    promo_inner.width,
                    promo_inner.y + promo_inner.height - url_y,
                );
                frame.render_widget(url_para, url_rect);
            }
        }
    }
}

struct ActionHeaderSpec<'a> {
    pane_title: &'a str,
    summary_line: String,
    sub_line: &'a str,
    btn_label: &'a str,
    btn_enabled: bool,
    btn_color: Color,
}

fn render_action_header(frame: &mut Frame<'_>, area: Rect, spec: ActionHeaderSpec<'_>) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(spec.pane_title);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let btn_w = (spec.btn_label.len() as u16 + 4).min(inner.width / 2);
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(10),
            Constraint::Length(btn_w),
            Constraint::Length(1),
        ])
        .split(inner);

    let info_para = Paragraph::new(vec![
        Line::from(Span::styled(
            spec.summary_line,
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            spec.sub_line,
            Style::default().fg(Color::DarkGray),
        )),
    ]);
    frame.render_widget(info_para, cols[0]);

    let color = if spec.btn_enabled {
        spec.btn_color
    } else {
        Color::DarkGray
    };
    let btn_area = Rect::new(
        cols[1].x,
        cols[1].y,
        cols[1].width,
        3.min(cols[1].height),
    );
    let btn = Paragraph::new(Line::from(Span::styled(
        spec.btn_label,
        Style::default().fg(color).add_modifier(Modifier::BOLD),
    )))
    .alignment(Alignment::Center)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(color)),
    );
    frame.render_widget(btn, btn_area);
}

fn render_updates(frame: &mut Frame<'_>, area: Rect, app: &mut TuiApp) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(5),
            Constraint::Min(5),
            Constraint::Length(2),
        ])
        .split(area);

    let summary = if app.updates_loading() {
        "Checking for Flatpak updates...".to_string()
    } else if let Some(err) = app.updates_error() {
        format!("Update check failed: {err}")
    } else {
        format!("{} update(s) available", app.updates().len())
    };
    render_action_header(
        frame,
        chunks[0],
        ActionHeaderSpec {
            pane_title: " Updates Available ",
            summary_line: summary,
            sub_line: "Run flatpak update across installed apps and runtimes",
            btn_label: "Update All (Enter)",
            btn_enabled: !app.updates().is_empty(),
            btn_color: Color::Green,
        },
    );

    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(" Pending Updates ");
    if app.updates().is_empty() {
        let (msg, color) = if app.updates_loading() {
            ("Checking configured remotes...", Color::DarkGray)
        } else if app.updates_error().is_some() {
            ("Unable to load updates (press r to retry).", Color::Red)
        } else {
            ("All installed Flatpaks are up to date.", Color::DarkGray)
        };
        let p = Paragraph::new(Line::from(Span::styled(msg, Style::default().fg(color))))
            .block(list_block);
        frame.render_widget(p, chunks[1]);
    } else {
        let items: Vec<ListItem<'_>> = app
            .updates()
            .iter()
            .map(|u| {
                ListItem::new(Line::from(vec![
                    Span::styled(
                        format!("{:<24} ", truncate_chars(&u.name, 24)),
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("{:<12} ", u.version),
                        Style::default().fg(Color::Green),
                    ),
                    Span::styled(
                        format!("{} ({}, {})", u.id, u.origin, u.scope.short_label()),
                        Style::default().fg(Color::DarkGray),
                    ),
                ]))
            })
            .collect();
        let list = List::new(items).block(list_block).highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        );
        frame.render_stateful_widget(list, chunks[1], app.updates_state_mut());
    }

    let status_text = if let Some(q_badge) = app.queue_status_badge() {
        format!("{}   |   {q_badge}", app.status_message())
    } else {
        app.status_message().to_string()
    };
    let footer = Paragraph::new(vec![
        Line::from(Span::styled(status_text, Style::default().fg(Color::Cyan))),
        Line::from(Span::styled(
            "m: Menu  i: Queue  r: Refresh  u: Queue Selected  Enter: Queue All  Esc/q: Home",
            Style::default().fg(Color::DarkGray),
        )),
    ]);
    frame.render_widget(footer, chunks[2]);
}

fn render_clean_unused(frame: &mut Frame<'_>, area: Rect, app: &mut TuiApp) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(5),
            Constraint::Min(5),
            Constraint::Length(2),
        ])
        .split(area);

    let summary = if app.unused_loading() {
        "Scanning for unused runtimes & extensions...".to_string()
    } else if let Some(err) = app.unused_error() {
        format!("Scan failed: {err}")
    } else {
        format!("{} unused runtime/extension ref(s)", app.unused().len())
    };
    render_action_header(
        frame,
        chunks[0],
        ActionHeaderSpec {
            pane_title: " Unused Runtimes & Extensions ",
            summary_line: summary,
            sub_line: "Run flatpak uninstall --unused safely",
            btn_label: "Clean Unused (Enter)",
            btn_enabled: !app.unused().is_empty(),
            btn_color: Color::Yellow,
        },
    );

    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(" Unused Refs ");
    if app.unused().is_empty() {
        let (msg, color) = if app.unused_loading() {
            ("Scanning system & user installations...", Color::DarkGray)
        } else if app.unused_error().is_some() {
            ("Unable to scan unused refs (press r to retry).", Color::Red)
        } else {
            ("No unused runtimes or extensions detected.", Color::DarkGray)
        };
        let p = Paragraph::new(Line::from(Span::styled(msg, Style::default().fg(color))))
            .block(list_block);
        frame.render_widget(p, chunks[1]);
    } else {
        let items: Vec<ListItem<'_>> = app
            .unused()
            .iter()
            .map(|u| {
                ListItem::new(Line::from(vec![
                    Span::styled(
                        format!("{:<42} ", truncate_chars(&u.ref_id, 42)),
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("({})", u.scope.short_label()),
                        Style::default().fg(Color::DarkGray),
                    ),
                ]))
            })
            .collect();
        let list = List::new(items).block(list_block).highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        );
        frame.render_stateful_widget(list, chunks[1], app.unused_state_mut());
    }

    let status_text = if let Some(q_badge) = app.queue_status_badge() {
        format!("{}   |   {q_badge}", app.status_message())
    } else {
        app.status_message().to_string()
    };
    let footer = Paragraph::new(vec![
        Line::from(Span::styled(status_text, Style::default().fg(Color::Cyan))),
        Line::from(Span::styled(
            "m: Menu  i: Queue  r: Refresh  Enter: Clean Unused  Esc/q: Home",
            Style::default().fg(Color::DarkGray),
        )),
    ]);
    frame.render_widget(footer, chunks[2]);
}

fn render_grid(
    frame: &mut Frame<'_>,
    inner: Rect,
    app: &mut TuiApp,
    is_icon_grid: bool,
    placeholder_ids: Option<&HashMap<PathBuf, u8>>,
    frame_info: &mut RenderFrameInfo,
) {
    let target_w: u16 = if is_icon_grid { 22 } else { 34 };
    let tile_h: u16 = if is_icon_grid { 7 } else { 6 };
    let cols = (inner.width / target_w).max(1) as usize;
    let rows = (inner.height / tile_h).max(1) as usize;
    app.set_grid_dims(cols, rows);

    let row_rects = Layout::default()
        .direction(Direction::Vertical)
        .constraints(vec![Constraint::Ratio(1, rows as u32); rows])
        .split(inner);
    let col_constraints = vec![Constraint::Ratio(1, cols as u32); cols];

    let scroll_row = app.grid_scroll_row();
    let selected_idx = app.selected_index();
    let start_idx = scroll_row * cols;
    let max_visible = rows * cols;
    let visible: Vec<(usize, AppEntry)> = app
        .filtered_apps()
        .enumerate()
        .skip(start_idx)
        .take(max_visible)
        .map(|(i, e)| (i, e.clone()))
        .collect();

    for (pos, (abs_idx, entry)) in visible.into_iter().enumerate() {
        let r = pos / cols;
        let c = pos % cols;
        let col_rects = Layout::default()
            .direction(Direction::Horizontal)
            .constraints(col_constraints.clone())
            .split(row_rects[r]);
        let tile_rect = col_rects[c];
        if tile_rect.height < 4 || tile_rect.width < 8 {
            continue;
        }

        let is_selected = selected_idx == Some(abs_idx);
        let border_style = if is_selected {
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else if entry.installed.is_some() {
            Style::default().fg(Color::Green)
        } else {
            Style::default().fg(Color::DarkGray)
        };

        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(border_style);
        let tile_inner = block.inner(tile_rect);
        frame.render_widget(block, tile_rect);

        if is_icon_grid {
            render_icon_tile_body(
                frame,
                tile_inner,
                &entry,
                is_selected,
                placeholder_ids,
                frame_info,
            );
        } else {
            render_card_tile_body(frame, tile_inner, &entry, is_selected);
        }
    }
}

fn render_icon_tile_body(
    frame: &mut Frame<'_>,
    area: Rect,
    entry: &AppEntry,
    is_selected: bool,
    placeholder_ids: Option<&HashMap<PathBuf, u8>>,
    frame_info: &mut RenderFrameInfo,
) {
    let icon_rows = 3u16.min(area.height.saturating_sub(2)).max(1);
    let icon_cols = 6u16.min(area.width).max(1);
    let icon_x = area.x + area.width.saturating_sub(icon_cols) / 2;
    let icon_rect = Rect::new(icon_x, area.y, icon_cols, icon_rows);

    let icon_path = if frame_info.should_render_icons {
        entry.resolve_icon_path()
    } else {
        None
    };

    let placeholder_id = icon_path
        .as_ref()
        .and_then(|p| placeholder_ids.and_then(|map| map.get(p).copied()));

    if let Some(id) = placeholder_id {
        render_placeholder_cells(frame.buffer_mut(), icon_rect, id);
    } else if icon_path.is_none() {
        let placeholder = Paragraph::new("[no icon]")
            .alignment(Alignment::Center)
            .style(Style::default().fg(Color::DarkGray));
        frame.render_widget(
            placeholder,
            Rect::new(area.x, area.y + icon_rows / 2, area.width, 1),
        );
    }
    if frame_info.should_render_icons {
        frame_info.icon_placements.push(IconPlacement {
            path: icon_path,
            area: icon_rect,
        });
    }

    let text_y = area.y + icon_rows;
    if text_y >= area.y + area.height {
        return;
    }
    let text_area = Rect::new(area.x, text_y, area.width, area.y + area.height - text_y);
    let mark = if entry.installed.is_some() { "✓ " } else { "" };
    let name_max = area.width.saturating_sub(mark.chars().count() as u16) as usize;
    let title = format!("{mark}{}", truncate_chars(&entry.name, name_max.max(1)));
    let title_style = if is_selected {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().add_modifier(Modifier::BOLD)
    };

    let meta = tile_meta_line(entry, area.width as usize);
    let widget = Paragraph::new(vec![
        Line::from(Span::styled(title, title_style)),
        Line::from(Span::styled(meta, Style::default().fg(Color::DarkGray))),
    ])
    .alignment(Alignment::Center);
    frame.render_widget(widget, text_area);
}

fn render_card_tile_body(frame: &mut Frame<'_>, area: Rect, entry: &AppEntry, is_selected: bool) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(area);

    let mark = if entry.installed.is_some() { "[✓] " } else { "" };
    let name_max = area.width.saturating_sub(mark.chars().count() as u16) as usize;
    let title_style = if is_selected {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().add_modifier(Modifier::BOLD)
    };
    let title = Paragraph::new(Line::from(vec![
        Span::styled(mark, Style::default().fg(Color::Green)),
        Span::styled(truncate_chars(&entry.name, name_max.max(1)), title_style),
    ]));
    frame.render_widget(title, rows[0]);

    let summary = if entry.summary.is_empty() {
        entry.id.as_str()
    } else {
        entry.summary.as_str()
    };
    let summary_widget = Paragraph::new(Span::styled(
        summary,
        Style::default().fg(Color::Gray),
    ))
    .wrap(Wrap { trim: true });
    frame.render_widget(summary_widget, rows[1]);

    let meta = tile_meta_line(entry, area.width as usize);
    let meta_widget = Paragraph::new(Span::styled(meta, Style::default().fg(Color::DarkGray)));
    frame.render_widget(meta_widget, rows[2]);
}

fn tile_meta_line(entry: &AppEntry, max_width: usize) -> String {
    let dl = entry.monthly_downloads.map(format_downloads);
    let mut parts = Vec::new();
    if let Some(d) = dl {
        parts.push(d);
    } else {
        parts.push(format!("{}·{}", entry.remote, entry.scope.short_label()));
    }
    if entry.verified {
        parts.push("Verified".to_string());
    }
    truncate_chars(&parts.join(" · "), max_width.max(1))
}

fn centered_rect(area: Rect, max_w: u16, max_h: u16) -> Rect {
    let w = max_w.min(area.width.saturating_sub(4)).max(10.min(area.width));
    let h = max_h.min(area.height.saturating_sub(2)).max(6.min(area.height));
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect::new(x, y, w, h)
}

fn render_view_menu(frame: &mut Frame<'_>, area: Rect, app: &TuiApp) {
    let modes = app.available_view_modes();
    let popup_rect = centered_rect(area, 56, modes.len() as u16 + 4);

    frame.render_widget(Clear, popup_rect);
    let lines: Vec<Line<'_>> = modes
        .iter()
        .enumerate()
        .map(|(idx, mode)| {
            let active_dot = if *mode == app.view_mode() { "●" } else { " " };
            let cursor = if idx == app.view_menu_selected() {
                ">"
            } else {
                " "
            };
            let style = if idx == app.view_menu_selected() {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            Line::from(vec![
                Span::styled(format!("{cursor} {active_dot} "), style),
                Span::styled(mode.label_for(app.graphics()), style),
                Span::styled(
                    format!(" — {}", mode.description_for(app.graphics())),
                    Style::default().fg(Color::DarkGray),
                ),
            ])
        })
        .collect();

    let modal = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan))
            .title(" Display Mode (j/k, Enter, Esc) "),
    );
    frame.render_widget(modal, popup_rect);
}

fn render_confirm_modal(frame: &mut Frame<'_>, area: Rect, modal: &ConfirmModal) {
    let popup = centered_rect(area, 64, 11);
    frame.render_widget(Clear, popup);

    let (title, lines, accent) = match modal {
        ConfirmModal::Install {
            key,
            app_name,
            available_scopes,
            scope_idx,
            ..
        } => {
            let scopes_line = if available_scopes.len() > 1 {
                let tags: Vec<String> = available_scopes
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let lbl = s.short_label();
                        if i == *scope_idx {
                            format!("[{lbl}]")
                        } else {
                            format!(" {lbl} ")
                        }
                    })
                    .collect();
                format!("Scope (←/→ or Tab): {}", tags.join("  "))
            } else {
                let lbl = available_scopes
                    .first()
                    .copied()
                    .unwrap_or(key.scope)
                    .short_label();
                format!("Scope: [{lbl}] (configured on remote '{}')", key.remote)
            };
            (
                " Confirm Install ",
                vec![
                    Line::from(Span::styled(
                        format!("Install {app_name}?"),
                        Style::default().add_modifier(Modifier::BOLD),
                    )),
                    Line::from(Span::styled(
                        format!("ID: {}   Remote: {}", key.id, key.remote),
                        Style::default().fg(Color::DarkGray),
                    )),
                    Line::default(),
                    Line::from(Span::styled(scopes_line, Style::default().fg(Color::Cyan))),
                    Line::default(),
                    Line::from(Span::styled(
                        "Enter: Add to Install Queue   Esc/q: Cancel",
                        Style::default().fg(Color::Green),
                    )),
                ],
                Color::Green,
            )
        }
        ConfirmModal::Uninstall {
            key,
            app_name,
            delete_data,
            ..
        } => {
            let checkbox = if *delete_data { "[x]" } else { "[ ]" };
            (
                " Confirm Uninstall ",
                vec![
                    Line::from(Span::styled(
                        format!("Uninstall {app_name}?"),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    )),
                    Line::from(Span::styled(
                        format!("ID: {}   Scope: {}", key.id, key.scope.short_label()),
                        Style::default().fg(Color::DarkGray),
                    )),
                    Line::default(),
                    Line::from(Span::styled(
                        format!("{checkbox} Delete app user data (--delete-data) [Space]"),
                        Style::default().fg(if *delete_data { Color::Red } else { Color::White }),
                    )),
                    Line::default(),
                    Line::from(Span::styled(
                        "Enter: Uninstall (background)   Esc/q: Cancel",
                        Style::default().fg(Color::Yellow),
                    )),
                ],
                Color::Yellow,
            )
        }
        ConfirmModal::UpdateAll { count } => (
            " Confirm Update All ",
            vec![
                Line::from(Span::styled(
                    format!("Add all {count} pending Flatpak update(s) to Queue?"),
                    Style::default().add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(
                    "Each app/runtime runs sequentially inside the Task Queue",
                    Style::default().fg(Color::DarkGray),
                )),
                Line::default(),
                Line::from(Span::styled(
                    "Enter: Queue All Updates   Esc/q: Cancel",
                    Style::default().fg(Color::Green),
                )),
            ],
            Color::Green,
        ),
        ConfirmModal::CleanUnused { count } => (
            " Confirm Clean Unused ",
            vec![
                Line::from(Span::styled(
                    format!("Remove {count} unused runtime/extension ref(s)?"),
                    Style::default().add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(
                    "Runs: flatpak uninstall -y --noninteractive --unused",
                    Style::default().fg(Color::DarkGray),
                )),
                Line::default(),
                Line::from(Span::styled(
                    "Enter: Clean Unused (background)   Esc/q: Cancel",
                    Style::default().fg(Color::Yellow),
                )),
            ],
            Color::Yellow,
        ),
    };

    let widget = Paragraph::new(lines).wrap(Wrap { trim: false }).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(accent))
            .title(title),
    );
    frame.render_widget(widget, popup);
}

fn render_queue_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &TuiApp,
    placeholder_ids: Option<&HashMap<PathBuf, u8>>,
    frame_info: &mut RenderFrameInfo,
) {
    let target_w = ((area.width as u32 * 78) / 100).max(52) as u16;
    let target_h = ((area.height as u32 * 80) / 100).max(18) as u16;
    let popup = centered_rect(area, target_w, target_h);
    frame.render_widget(Clear, popup);

    let outer_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(" Install & Task Queue ");
    let inner = outer_block.inner(popup);
    frame.render_widget(outer_block, popup);

    if inner.height < 6 || inner.width < 16 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(7),
            Constraint::Min(5),
            Constraint::Length(1),
        ])
        .split(inner);

    // 1. Installing (Active / Latest task)
    let selected_id = app.queue_selected_task_id();
    let installing_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(" Installing ");
    let installing_inner = installing_block.inner(chunks[0]);
    frame.render_widget(installing_block, chunks[0]);
    if let Some(active) = app.active_task() {
        render_queue_card(
            frame,
            installing_inner,
            active,
            selected_id == Some(active.task_id),
            app.kitty_supported(),
            placeholder_ids,
            frame_info,
        );
    } else {
        let idle = Paragraph::new(Line::from(Span::styled(
            "Idle — press Enter on any app Detail to Install.",
            Style::default().fg(Color::DarkGray),
        )));
        frame.render_widget(idle, installing_inner);
    }

    // 2. Queue (Vertical stack of full-width cards)
    let queued = app.queued_tasks();
    let queue_title = format!(" Queue ({}) ", queued.len());
    let queue_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(queue_title);
    let queue_inner = queue_block.inner(chunks[1]);
    frame.render_widget(queue_block, chunks[1]);

    if queued.is_empty() {
        let empty = Paragraph::new(Line::from(Span::styled(
            "(Queue is empty)",
            Style::default().fg(Color::DarkGray),
        )));
        frame.render_widget(empty, queue_inner);
    } else {
        let card_h = 5u16;
        let max_cards = (queue_inner.height / card_h).max(1) as usize;
        let start = app.queue_scroll().min(queued.len().saturating_sub(1));
        for (slot, item) in queued.iter().skip(start).take(max_cards).enumerate() {
            let y = queue_inner.y + (slot as u16) * card_h;
            let h = card_h.min(queue_inner.y + queue_inner.height - y);
            let card_rect = Rect::new(queue_inner.x, y, queue_inner.width, h);
            render_queue_card(
                frame,
                card_rect,
                item,
                selected_id == Some(item.task_id),
                app.kitty_supported(),
                placeholder_ids,
                frame_info,
            );
        }
    }

    // 3. Footer hint
    let hint = Paragraph::new(Line::from(Span::styled(
        "j/k/g/G: Select   x: Cancel Task   c: Clear Finished   i/Esc: Close",
        Style::default().fg(Color::DarkGray),
    )));
    frame.render_widget(hint, chunks[2]);
}

fn render_queue_card(
    frame: &mut Frame<'_>,
    area: Rect,
    item: &TaskQueueItem,
    is_selected: bool,
    kitty_supported: bool,
    placeholder_ids: Option<&HashMap<PathBuf, u8>>,
    frame_info: &mut RenderFrameInfo,
) {
    if area.width < 12 || area.height < 3 {
        return;
    }

    let (status_color, state_tag, tag_color) = match item.status {
        TaskStatus::Running => (Color::Yellow, "Running", Color::Yellow),
        TaskStatus::Queued => (Color::DarkGray, "Queued", Color::Cyan),
        TaskStatus::Succeeded => (Color::Green, "Done", Color::Green),
        TaskStatus::Failed => (Color::Red, "Failed", Color::Red),
        TaskStatus::Cancelled => (Color::DarkGray, "Cancelled", Color::Red),
    };
    let border_style = if is_selected {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(status_color)
    };

    let card_block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style);
    let inner = card_block.inner(area);
    frame.render_widget(card_block, area);

    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let maybe_icon = if kitty_supported {
        item.icon_path.as_ref()
    } else {
        None
    };

    let text_area = if let Some(path) = maybe_icon {
        if inner.width >= 20 && inner.height >= 3 {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Length(8), Constraint::Min(10)])
                .split(inner);
            let icon_rect = Rect::new(cols[0].x + 1, cols[0].y, 6, 3);
            if let Some(ids) = placeholder_ids {
                if let Some(&id) = ids.get(path) {
                    render_placeholder_cells(frame.buffer_mut(), icon_rect, id);
                }
            }
            frame_info.should_render_icons = true;
            frame_info.icon_placements.push(IconPlacement {
                path: Some(path.clone()),
                area: icon_rect,
            });
            cols[1]
        } else {
            inner
        }
    } else {
        inner
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
        ])
        .split(text_area);

    // Top row: App title + action tag + status badge
    let top_line = Line::from(vec![
        Span::styled(
            item.title.clone(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(" · {} ", item.action_label),
            Style::default().fg(Color::DarkGray),
        ),
        Span::styled(
            format!("[{state_tag}]"),
            Style::default().fg(tag_color).add_modifier(Modifier::BOLD),
        ),
    ]);
    frame.render_widget(Paragraph::new(top_line), rows[0]);

    // Middle status line (or if height < 3, progress bar fills remaining row)
    if rows.len() >= 3 && inner.height >= 3 {
        let status_trimmed = truncate_chars(&item.status_line, rows[1].width as usize);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                status_trimmed,
                Style::default().fg(Color::Gray),
            ))),
            rows[1],
        );
    }

    let bar_row = *rows.last().unwrap();
    let ratio = match item.status {
        TaskStatus::Succeeded => 1.0,
        _ => f64::from(item.percent.unwrap_or(0).min(100)) / 100.0,
    };
    let bar_label = match (item.status, item.percent) {
        (TaskStatus::Queued, _) => "Queued".to_string(),
        (TaskStatus::Succeeded, _) => "100%".to_string(),
        (TaskStatus::Cancelled, _) => "Cancelled".to_string(),
        (TaskStatus::Failed, Some(p)) => format!("Failed ({p}%)"),
        (TaskStatus::Failed, None) => "Failed".to_string(),
        (TaskStatus::Running, Some(p)) => format!("{p}%"),
        (TaskStatus::Running, None) => "...".to_string(),
    };
    let gauge = Gauge::default()
        .gauge_style(
            Style::default()
                .fg(status_color)
                .bg(Color::DarkGray),
        )
        .ratio(ratio)
        .label(bar_label);
    frame.render_widget(gauge, bar_row);
}

fn render_overrides_modal(frame: &mut Frame<'_>, area: Rect, modal: &OverridesModal) {
    let popup = centered_rect(area, 72, 24);
    frame.render_widget(Clear, popup);

    let title = format!(
        " Permissions & Overrides — {} ({}) ",
        modal.app_name,
        modal.key.scope.short_label()
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(title);
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    if inner.height < 4 || inner.width < 20 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(2)])
        .split(inner);

    let mut lines: Vec<Line<'_>> = Vec::new();
    let mut last_group: Option<OverrideGroup> = None;
    let mut selected_line_idx = 0u16;

    for (idx, sw) in modal.switches.iter().enumerate() {
        if last_group != Some(sw.group) {
            if last_group.is_some() {
                lines.push(Line::default());
            }
            last_group = Some(sw.group);
            lines.push(Line::from(Span::styled(
                sw.group.title(),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            )));
        }

        if idx == modal.selected {
            selected_line_idx = lines.len() as u16;
        }

        let is_selected = idx == modal.selected;
        let cursor = if is_selected { ">" } else { " " };
        let (state_label, state_color) = match sw.state {
            OverrideState::Default => ("Default", Color::DarkGray),
            OverrideState::Allow => ("Allow", Color::Green),
            OverrideState::Deny => ("Deny", Color::Red),
        };
        let row_style = if is_selected {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        let base_tag = if sw.base_allowed {
            "app default: on"
        } else {
            "app default: off"
        };

        lines.push(Line::from(vec![
            Span::styled(format!("{cursor} {:<18} ", sw.label), row_style),
            Span::styled(
                format!("[{state_label}]"),
                Style::default()
                    .fg(state_color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("   ({base_tag})"),
                Style::default().fg(Color::DarkGray),
            ),
        ]));
    }

    let visible_rows = chunks[0].height.max(1);
    let scroll_y = selected_line_idx.saturating_sub(visible_rows.saturating_sub(2));
    let body = Paragraph::new(lines).scroll((scroll_y, 0));
    frame.render_widget(body, chunks[0]);

    let status_line = if let Some(err) = &modal.error {
        Span::styled(format!("Save error: {err}"), Style::default().fg(Color::Red))
    } else if modal.saving {
        Span::styled("Saving override...", Style::default().fg(Color::Yellow))
    } else {
        Span::styled(
            "Saves atomically to ~/.local/share/flatpak/overrides/<AppID>",
            Style::default().fg(Color::DarkGray),
        )
    };
    let footer = Paragraph::new(vec![
        Line::from(status_line),
        Line::from(Span::styled(
            "j/k: Move   Space/Enter/l/h: Cycle Default/Allow/Deny   o/Esc: Close",
            Style::default().fg(Color::DarkGray),
        )),
    ]);
    frame.render_widget(footer, chunks[1]);
}

fn format_list_item(entry: &AppEntry, row_width: usize) -> ListItem<'static> {
    let installed_mark = if entry.installed.is_some() {
        Span::styled("[✓] ", Style::default().fg(Color::Green))
    } else {
        Span::styled("[ ] ", Style::default().fg(Color::DarkGray))
    };

    let version_part = entry
        .installed
        .as_ref()
        .map(|i| i.version.as_str())
        .or(entry.latest_version.as_deref())
        .filter(|v| !v.is_empty())
        .map(|v| {
            if v.starts_with('v') || v.starts_with('V') {
                format!(" {v}")
            } else {
                format!(" v{v}")
            }
        })
        .unwrap_or_default();
    let dl_part = entry
        .monthly_downloads
        .map(|n| format!(" · {}", format_downloads(n)))
        .unwrap_or_default();
    let verified_part = if entry.verified { " · Verified" } else { "" };
    let right_tag = format!(
        " {} · {}{}{}{}",
        entry.remote,
        entry.scope.short_label(),
        version_part,
        dl_part,
        verified_part
    );

    let name_str = entry.name.as_str();
    let prefix_len = 4 + name_str.chars().count() + right_tag.chars().count() + 4;
    let max_summary = row_width.saturating_sub(prefix_len);
    let summary_text = if max_summary > 4 && !entry.summary.is_empty() {
        let truncated = truncate_chars(&entry.summary, max_summary);
        format!(" — {truncated}")
    } else {
        String::new()
    };

    ListItem::new(Line::from(vec![
        installed_mark,
        Span::styled(
            name_str.to_string(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled(summary_text, Style::default().fg(Color::Gray)),
        Span::styled(right_tag, Style::default().fg(Color::DarkGray)),
    ]))
}

fn render_placeholder_cells(buf: &mut ratatui::buffer::Buffer, area: Rect, id: u8) {
    for r in 0..area.height as usize {
        for c in 0..area.width as usize {
            if let Some(sym) = placeholder_symbol(r, c) {
                let x = area.x + c as u16;
                let y = area.y + r as u16;
                buf[(x, y)].set_symbol(&sym).set_fg(Color::Indexed(id));
            }
        }
    }
}

struct DetailRenderContext<'a> {
    scroll: u16,
    permissions: &'a PermissionState,
    kitty_supported: bool,
    lifecycle_state: AppLifecycleState,
    placeholder_ids: Option<&'a HashMap<PathBuf, u8>>,
}

fn render_detail(
    frame: &mut Frame<'_>,
    area: Rect,
    entry: &AppEntry,
    ctx: &DetailRenderContext<'_>,
) -> RenderFrameInfo {
    let scroll = ctx.scroll;
    let permissions = ctx.permissions;
    let kitty_supported = ctx.kitty_supported;
    let placeholder_ids = ctx.placeholder_ids;
    let mut frame_info = RenderFrameInfo::default();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(5),
            Constraint::Min(6),
        ])
        .split(area);

    let top_bar = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(23.min(chunks[0].width)),
            Constraint::Min(0),
        ])
        .split(chunks[0]);

    let back_btn = Paragraph::new(Line::from(Span::styled(
        "Esc/q: Back to list",
        Style::default().add_modifier(Modifier::BOLD),
    )))
    .alignment(Alignment::Center)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::DarkGray)),
    );
    frame.render_widget(back_btn, top_bar[0]);

    let scroll_hints = Paragraph::new(vec![
        Line::default(),
        Line::from(Span::styled(
            "o: Overrides   m: Menu   i: Queue   j/k/PgUp/PgDn: Scroll   g: Top ",
            Style::default().fg(Color::DarkGray),
        )),
    ])
    .alignment(Alignment::Right);
    frame.render_widget(scroll_hints, top_bar[1]);

    let badge = match ctx.lifecycle_state {
        AppLifecycleState::Installed => {
            let ver = entry
                .installed
                .as_ref()
                .map(|i| i.version.as_str())
                .unwrap_or("");
            Span::styled(
                format!(" [Installed {ver}] "),
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            )
        }
        AppLifecycleState::Installing => Span::styled(
            " [Installing...] ",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        AppLifecycleState::Queued => Span::styled(
            " [Queued] ",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        AppLifecycleState::Cancelling => Span::styled(
            " [Cancelling...] ",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        AppLifecycleState::Uninstalling => Span::styled(
            " [Uninstalling...] ",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        AppLifecycleState::NotInstalled => {
            Span::styled(" [Not installed] ", Style::default().fg(Color::DarkGray))
        }
    };

    let header_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(" Application Details ");
    let header_inner = header_block.inner(chunks[1]);
    frame.render_widget(header_block, chunks[1]);

    let (action_label, action_color) = match ctx.lifecycle_state {
        AppLifecycleState::NotInstalled => ("Install (Enter)", Color::Green),
        AppLifecycleState::Installing | AppLifecycleState::Queued => ("Cancel (Enter)", Color::Red),
        AppLifecycleState::Cancelling => ("Cancelling...", Color::DarkGray),
        AppLifecycleState::Uninstalling => ("Uninstalling...", Color::DarkGray),
        AppLifecycleState::Installed => ("Uninstall (Enter)", Color::Yellow),
    };
    let action_btn_width = (action_label.len() as u16 + 4).min(header_inner.width / 2);

    let header_cols_outer = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(10),
            Constraint::Length(action_btn_width),
            Constraint::Length(1),
        ])
        .split(header_inner);

    let icon_path = if kitty_supported {
        entry.resolve_icon_path()
    } else {
        None
    };

    let text_area = if let Some(path) = icon_path {
        if header_cols_outer[0].width >= 20 && header_cols_outer[0].height >= 3 {
            let icon_and_text = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Length(8), Constraint::Min(10)])
                .split(header_cols_outer[0]);
            let icon_rect = Rect::new(
                icon_and_text[0].x + 1,
                icon_and_text[0].y,
                6.min(icon_and_text[0].width),
                3.min(icon_and_text[0].height),
            );
            frame_info.should_render_icons = true;
            frame_info.icon_placements.push(IconPlacement {
                path: Some(path.clone()),
                area: icon_rect,
            });
            if let Some(id) = placeholder_ids.and_then(|m| m.get(&path).copied()) {
                render_placeholder_cells(frame.buffer_mut(), icon_rect, id);
            }
            icon_and_text[1]
        } else {
            header_cols_outer[0]
        }
    } else {
        header_cols_outer[0]
    };

    let header_text = Paragraph::new(vec![
        Line::from(vec![
            Span::styled(
                entry.name.as_str(),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            badge,
        ]),
        Line::from(vec![
            Span::raw(format!("ID: {}   ", entry.id)),
            Span::styled(
                format!("Remote: {} ({})", entry.remote, entry.scope.short_label()),
                Style::default().fg(Color::Gray),
            ),
        ]),
        Line::from(Span::styled(
            entry.summary.as_str(),
            Style::default().fg(Color::Gray),
        )),
    ]);
    frame.render_widget(header_text, text_area);

    let action_btn = Paragraph::new(Line::from(Span::styled(
        action_label,
        Style::default()
            .fg(action_color)
            .add_modifier(Modifier::BOLD),
    )))
    .alignment(Alignment::Center)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(action_color)),
    );
    frame.render_widget(action_btn, header_cols_outer[1]);

    let mut body_lines: Vec<Line<'_>> = Vec::new();
    push_meta_line(&mut body_lines, "Developer", entry.developer.as_deref());
    push_meta_line(
        &mut body_lines,
        "Verified",
        Some(if entry.verified { "Yes" } else { "No" }),
    );
    let installs_label = entry
        .monthly_downloads
        .map(|n| format!("{}/mo", format_thousands(n)));
    push_meta_line(&mut body_lines, "Installs", installs_label.as_deref());
    push_meta_line(&mut body_lines, "License", entry.license.as_deref());
    push_meta_line(&mut body_lines, "Latest", entry.latest_version.as_deref());
    push_meta_line(&mut body_lines, "Size", entry.size_display().as_deref());
    push_meta_line(&mut body_lines, "Runtime", entry.runtime.as_deref());
    push_meta_line(&mut body_lines, "Homepage", entry.homepage.as_deref());
    if !entry.categories.is_empty() {
        let joined = entry.categories.join(", ");
        push_meta_line(&mut body_lines, "Categories", Some(joined.as_str()));
    }

    body_lines.push(Line::default());
    body_lines.push(Line::from(Span::styled(
        "Description",
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    )));
    if entry.description.is_empty() {
        body_lines.push(Line::from(Span::styled(
            "(No description available)",
            Style::default().fg(Color::DarkGray),
        )));
    } else {
        for line in entry.description.lines() {
            body_lines.push(Line::from(line.to_string()));
        }
    }

    body_lines.push(Line::default());
    body_lines.push(Line::from(Span::styled(
        "Permissions (o: Edit Overrides)",
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    )));

    match permissions {
        PermissionState::Loading => {
            body_lines.push(Line::from(Span::styled(
                "Loading permissions...",
                Style::default().fg(Color::Yellow),
            )));
        }
        PermissionState::Error(err) => {
            body_lines.push(Line::from(Span::styled(
                format!("Failed to inspect permissions: {err}"),
                Style::default().fg(Color::Red),
            )));
        }
        PermissionState::Ready(report) => {
            if entry.installed.is_none() {
                body_lines.push(Line::from(Span::styled(
                    "App is not installed — runtime permissions are unavailable until installed.",
                    Style::default().fg(Color::DarkGray),
                )));
            } else if report.sections.is_empty() {
                body_lines.push(Line::from(Span::styled(
                    "(No runtime permissions reported)",
                    Style::default().fg(Color::DarkGray),
                )));
            }
            for section in &report.sections {
                body_lines.push(Line::from(Span::styled(
                    format!("[{}]", section.name),
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                )));
                for item in &section.entries {
                    body_lines.push(Line::from(format!("  {item}")));
                }
            }
            body_lines.push(Line::default());
            if let (Some(path), Some(raw)) = (&report.override_path, &report.override_raw) {
                body_lines.push(Line::from(Span::styled(
                    format!("Local override: {}", path.display()),
                    Style::default().fg(Color::Green),
                )));
                for line in raw.lines() {
                    body_lines.push(Line::from(format!("  {line}")));
                }
            } else {
                body_lines.push(Line::from(Span::styled(
                    "Local override: none",
                    Style::default().fg(Color::DarkGray),
                )));
            }
        }
    }

    let body = Paragraph::new(body_lines)
        .wrap(Wrap { trim: false })
        .scroll((scroll, 0))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::DarkGray))
                .title(" Application Information "),
        );
    frame.render_widget(body, chunks[2]);

    frame_info
}

fn push_meta_line<'a>(lines: &mut Vec<Line<'a>>, label: &'static str, value: Option<&str>) {
    if let Some(val) = value.filter(|v| !v.is_empty()) {
        lines.push(Line::from(vec![
            Span::styled(
                format!("{label:<11}: "),
                Style::default().fg(Color::DarkGray),
            ),
            Span::raw(val.to_string()),
        ]));
    }
}

fn format_downloads(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M/mo", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k/mo", n as f64 / 1_000.0)
    } else {
        format!("{n}/mo")
    }
}

fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let collected: String = chars.by_ref().take(max_chars.saturating_sub(1)).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::TuiApp;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use flatstore_core::model::{AppEntry, InstallScope, InstalledApp, PermissionReport};
    use flatstore_core::worker::WorkerEvent;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn buffer_text(terminal: &Terminal<TestBackend>) -> String {
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn ui_renders_loading_browse_and_detail_on_test_backend() {
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        let mut app = TuiApp::new();
        app.apply_worker_event(WorkerEvent::LoadingStarted);

        terminal.draw(|f| {
            render(f, &mut app);
        })
        .unwrap();
        let loading_txt = buffer_text(&terminal);
        assert!(loading_txt.contains("Flat Store"));
        assert!(loading_txt.contains("Loading"));

        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: vec![AppEntry {
                id: "app.zen_browser.zen".into(),
                name: "Zen Browser".into(),
                summary: "Calm web browser".into(),
                description: "Full description".into(),
                developer: Some("Zen Team".into()),
                license: Some("MPL-2.0".into()),
                homepage: Some("https://zen-browser.app".into()),
                latest_version: Some("1.24.3b".into()),
                download_size: Some("110.2 MB".into()),
                installed_size: Some("441.9 MB".into()),
                runtime: None,
                categories: vec!["Network".into()],
                icon_name: None,
                icons_dir: None,
                remote: "flathub".into(),
                scope: InstallScope::User,
                verified: false,
                monthly_downloads: None,
                installed: Some(InstalledApp {
                    id: "app.zen_browser.zen".into(),
                    name: "Zen Browser".into(),
                    version: "1.24.3b".into(),
                    origin: "flathub".into(),
                    scope: InstallScope::User,
                    arch: "x86_64".into(),
                    branch: "stable".into(),
                    installed_size: Some("441.9 MB".into()),
                }),
            }],
            remotes: vec![],
            warnings: vec![],
        });

        terminal.draw(|f| {
            render(f, &mut app);
        })
        .unwrap();
        let browse_txt = buffer_text(&terminal);
        assert!(browse_txt.contains("Zen Browser"));
        assert!(browse_txt.contains("flathub"));
        assert!(browse_txt.contains("user"));

        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        terminal.draw(|f| {
            render(f, &mut app);
        })
        .unwrap();
        let detail_txt = buffer_text(&terminal);
        assert!(detail_txt.contains("app.zen_browser.zen"));
        assert!(detail_txt.contains("Full description"));
        assert!(detail_txt.contains("Size"));
        assert!(detail_txt.contains("441.9 MB installed (110.2 MB download)"));
    }

    #[test]
    fn ui_displays_worker_warnings_when_present() {
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        let mut app = TuiApp::new();
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: vec![],
            remotes: vec![],
            warnings: vec!["corrupt /tmp/bad.xml.gz".into()],
        });

        terminal.draw(|f| {
            render(f, &mut app);
        })
        .unwrap();
        let txt = buffer_text(&terminal);
        assert!(txt.contains("corrupt /tmp/bad.xml.gz"), "buffer:\n{txt}");
    }

    #[test]
    fn ui_renders_verified_and_monthly_downloads() {
        assert_eq!(format_downloads(850), "850/mo");
        assert_eq!(format_downloads(232_238), "232.2k/mo");
        assert_eq!(format_downloads(1_500_000), "1.5M/mo");

        let mut terminal = Terminal::new(TestBackend::new(110, 30)).unwrap();
        let mut app = TuiApp::new();
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: vec![AppEntry {
                id: "org.vinegarhq.Sober".into(),
                name: "Sober".into(),
                summary: "Roblox launcher".into(),
                description: "Fast launcher".into(),
                developer: Some("VinegarHQ".into()),
                license: None,
                homepage: None,
                latest_version: Some("1.0".into()),
                download_size: None,
                installed_size: None,
                runtime: None,
                categories: vec![],
                icon_name: None,
                icons_dir: None,
                remote: "flathub".into(),
                scope: InstallScope::System,
                verified: true,
                monthly_downloads: Some(232_238),
                installed: None,
            }],
            remotes: vec![],
            warnings: vec![],
        });

        terminal.draw(|f| {
            render(f, &mut app);
        })
        .unwrap();
        let browse_txt = buffer_text(&terminal);
        assert!(browse_txt.contains("232.2k/mo"), "browse:\n{browse_txt}");

        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        terminal.draw(|f| {
            render(f, &mut app);
        })
        .unwrap();
        let detail_txt = buffer_text(&terminal);
        assert!(detail_txt.contains("Verified"), "detail:\n{detail_txt}");
        assert!(detail_txt.contains("232,238") || detail_txt.contains("232.2k/mo"), "detail:\n{detail_txt}");
    }

    #[test]
    fn ui_renders_card_grid_and_icon_grid_with_placements() {
        let tmp = tempfile::tempdir().unwrap();
        let icons_dir = tmp.path().join("icons");
        std::fs::create_dir_all(icons_dir.join("64x64")).unwrap();
        let sober_png = icons_dir.join("64x64/org.vinegarhq.Sober.png");
        std::fs::write(&sober_png, b"\x89PNG\r\n\x1a\n").unwrap();

        let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
        let mut app = TuiApp::new_with_kitty(true);
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: vec![
                AppEntry {
                    id: "org.vinegarhq.Sober".into(),
                    name: "Sober".into(),
                    summary: "Play Roblox".into(),
                    description: String::new(),
                    developer: None,
                    license: None,
                    homepage: None,
                    latest_version: Some("1.8".into()),
                    download_size: None,
                    installed_size: None,
                    runtime: None,
                    categories: vec![],
                    icon_name: Some("org.vinegarhq.Sober.png".into()),
                    icons_dir: Some(icons_dir),
                    remote: "flathub".into(),
                    scope: InstallScope::System,
                    verified: true,
                    monthly_downloads: Some(232_238),
                    installed: None,
                },
                AppEntry {
                    id: "org.mozilla.firefox".into(),
                    name: "Firefox".into(),
                    summary: "Web browser".into(),
                    description: String::new(),
                    developer: None,
                    license: None,
                    homepage: None,
                    latest_version: Some("161".into()),
                    download_size: None,
                    installed_size: None,
                    runtime: None,
                    categories: vec![],
                    icon_name: None,
                    icons_dir: None,
                    remote: "flathub".into(),
                    scope: InstallScope::System,
                    verified: false,
                    monthly_downloads: Some(214_000),
                    installed: None,
                },
            ],
            remotes: vec![],
            warnings: vec![],
        });

        let mut info = RenderFrameInfo::default();
        terminal.draw(|f| info = render(f, &mut app)).unwrap();
        let icon_txt = buffer_text(&terminal);
        assert!(info.should_render_icons);
        assert_eq!(info.icon_placements.len(), 2);
        assert_eq!(info.icon_placements[0].path.as_deref(), Some(sober_png.as_path()));
        assert!(info.icon_placements[1].path.is_none());
        assert!(icon_txt.contains("Sober"), "icon_txt:\n{icon_txt}");
        assert!(icon_txt.contains("Firefox"), "icon_txt:\n{icon_txt}");
        assert!(icon_txt.contains("[no icon]"), "icon_txt:\n{icon_txt}");

        // Switch to CardGrid
        app.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        terminal.draw(|f| info = render(f, &mut app)).unwrap();
        let card_txt = buffer_text(&terminal);
        assert!(!info.should_render_icons);
        assert!(info.icon_placements.is_empty());
        assert!(card_txt.contains("Sober"));
        assert!(card_txt.contains("Firefox"));
    }

    #[test]
    fn ui_view_menu_hides_icon_grid_when_not_kitty() {
        let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();

        let mut non_kitty = TuiApp::new_with_kitty(false);
        non_kitty.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
        terminal.draw(|f| {
            let _ = render(f, &mut non_kitty);
        }).unwrap();
        let txt_plain = buffer_text(&terminal);
        assert!(txt_plain.contains("Display Mode"));
        assert!(txt_plain.contains("List"));
        assert!(txt_plain.contains("Card Grid"));
        assert!(!txt_plain.contains("Icon Grid"));

        let mut kitty = TuiApp::new_with_kitty(true);
        kitty.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
        let mut info = RenderFrameInfo::default();
        terminal.draw(|f| info = render(f, &mut kitty)).unwrap();
        let txt_kitty = buffer_text(&terminal);
        assert!(txt_kitty.contains("Icon Grid (Kitty)"));
        assert!(!info.should_render_icons);
    }

    #[test]
    fn ui_renders_unicode_placeholders_when_id_map_provided() {
        let tmp = tempfile::tempdir().unwrap();
        let icons_dir = tmp.path().join("icons");
        std::fs::create_dir_all(icons_dir.join("64x64")).unwrap();
        let sober_png = icons_dir.join("64x64/org.vinegarhq.Sober.png");
        std::fs::write(&sober_png, b"\x89PNG\r\n\x1a\n").unwrap();

        let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
        let mut app = TuiApp::new_with_kitty(true);
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: vec![AppEntry {
                id: "org.vinegarhq.Sober".into(),
                name: "Sober".into(),
                summary: "Play Roblox".into(),
                description: String::new(),
                developer: None,
                license: None,
                homepage: None,
                latest_version: Some("1.8".into()),
                download_size: None,
                installed_size: None,
                runtime: None,
                categories: vec![],
                icon_name: Some("org.vinegarhq.Sober.png".into()),
                icons_dir: Some(icons_dir),
                remote: "flathub".into(),
                scope: InstallScope::System,
                verified: true,
                monthly_downloads: Some(232_238),
                installed: None,
            }],
            remotes: vec![],
            warnings: vec![],
        });

        let mut id_map = HashMap::new();
        id_map.insert(sober_png, 7u8);
        terminal
            .draw(|f| {
                let _ = render_with_placeholders(f, &mut app, Some(&id_map));
            })
            .unwrap();
        let txt = buffer_text(&terminal);
        assert!(txt.contains('\u{10EEEE}'), "buffer:\n{txt}");
        assert!(!txt.contains("[no icon]"));
    }

    #[test]
    fn ui_detail_places_icon_on_left_only_when_kitty_supported() {
        let tmp = tempfile::tempdir().unwrap();
        let icons_dir = tmp.path().join("icons");
        std::fs::create_dir_all(icons_dir.join("64x64")).unwrap();
        let discord_png = icons_dir.join("64x64/com.discordapp.Discord.png");
        std::fs::write(&discord_png, b"\x89PNG\r\n\x1a\n").unwrap();

        let make_app = |kitty: bool| {
            let mut app = TuiApp::new_with_kitty(kitty);
            app.apply_worker_event(WorkerEvent::CatalogLoaded {
                apps: vec![AppEntry {
                    id: "com.discordapp.Discord".into(),
                    name: "Discord".into(),
                    summary: "Talk, play, hang out".into(),
                    description: "Voice & chat".into(),
                    developer: Some("Discord Inc.".into()),
                    license: None,
                    homepage: None,
                    latest_version: Some("1.0.171".into()),
                    download_size: None,
                    installed_size: None,
                    runtime: None,
                    categories: vec![],
                    icon_name: Some("com.discordapp.Discord.png".into()),
                    icons_dir: Some(icons_dir.clone()),
                    remote: "flathub".into(),
                    scope: InstallScope::System,
                    verified: true,
                    monthly_downloads: Some(162_643),
                    installed: None,
                }],
                remotes: vec![],
                warnings: vec![],
            });
            app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            app
        };

        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();

        // Non-Kitty: must NOT emit icon placements and title sits flush left
        let mut non_kitty = make_app(false);
        let mut info_plain = RenderFrameInfo::default();
        terminal
            .draw(|f| info_plain = render_with_placeholders(f, &mut non_kitty, None))
            .unwrap();
        assert!(!info_plain.should_render_icons);
        assert!(info_plain.icon_placements.is_empty());
        let plain_buf = buffer_text(&terminal);
        let plain_top: String = plain_buf.lines().take(3).collect::<Vec<_>>().join("\n");
        assert!(plain_top.contains("Esc/q: Back to list"), "top bar:\n{plain_top}");
        assert!(plain_top.contains("j/k/PgUp/PgDn: Scroll"), "top bar:\n{plain_top}");
        let plain_title_line = plain_buf.lines().nth(4).unwrap().to_string();
        assert!(
            plain_title_line.starts_with("│Discord"),
            "expected flush-left title on non-Kitty: {plain_title_line:?}"
        );
        assert!(plain_buf.contains("Install (Enter)"));

        // Kitty: places 6x3 icon on the left side of header pane and shifts title right
        let mut kitty = make_app(true);
        let mut id_map = HashMap::new();
        id_map.insert(discord_png.clone(), 5u8);
        let mut info_kitty = RenderFrameInfo::default();
        terminal
            .draw(|f| info_kitty = render_with_placeholders(f, &mut kitty, Some(&id_map)))
            .unwrap();
        assert!(info_kitty.should_render_icons);
        assert_eq!(info_kitty.icon_placements.len(), 1);
        let placement = &info_kitty.icon_placements[0];
        assert_eq!(placement.path.as_deref(), Some(discord_png.as_path()));
        assert_eq!(placement.area.width, 6);
        assert_eq!(placement.area.height, 3);
        assert!(placement.area.x < 10, "expected left side: {:?}", placement.area);
        assert!(
            placement.area.y >= 3 && placement.area.y < 8,
            "expected below top nav bar inside header pane: {:?}",
            placement.area
        );

        let txt = buffer_text(&terminal);
        assert!(txt.contains('\u{10EEEE}'), "detail buffer:\n{txt}");
        assert!(txt.contains("Install (Enter)"), "detail buffer:\n{txt}");
        assert!(txt.contains("Application Information"), "detail buffer:\n{txt}");
        let kitty_line = txt.lines().nth(4).unwrap();
        let discord_col = kitty_line.find("Discord").expect("Discord title missing");
        assert!(
            discord_col > placement.area.x as usize + placement.area.width as usize,
            "expected Discord shifted right of icon in {kitty_line:?}"
        );
        // Action button must sit on the right side of the compact header pane (rows 3..8)
        let header_band: String = txt.lines().skip(3).take(5).collect::<Vec<_>>().join("\n");
        assert!(header_band.contains("Install (Enter)"), "header:\n{header_band}");
        let btn_line = txt.lines().nth(5).unwrap();
        let btn_col = btn_line.find("Install (Enter)").expect("Install button on middle row of header");
        assert!(btn_col > 60, "expected Install button on right side in {btn_line:?}");
    }

    #[test]
    fn ui_card_grid_fills_width_and_height_evenly_with_fewer_cols() {
        let mut terminal = Terminal::new(TestBackend::new(174, 36)).unwrap();
        let mut app = TuiApp::new_with_kitty(false);
        let apps: Vec<AppEntry> = (0..30)
            .map(|i| AppEntry {
                id: format!("org.app.N{i:02}"),
                name: format!("Application Number {i:02}"),
                summary: "A rich description that wraps nicely inside a spacious card tile".into(),
                description: String::new(),
                developer: None,
                license: None,
                homepage: None,
                latest_version: Some("1.0".into()),
                download_size: None,
                installed_size: None,
                runtime: None,
                categories: vec![],
                icon_name: None,
                icons_dir: None,
                remote: "flathub".into(),
                scope: InstallScope::System,
                verified: true,
                monthly_downloads: Some(50_000 - i as u64 * 100),
                installed: None,
            })
            .collect();
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps,
            remotes: vec![],
            warnings: vec![],
        });
        // Switch from List -> CardGrid
        app.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        terminal
            .draw(|f| {
                let _ = render(f, &mut app);
            })
            .unwrap();
        let txt = buffer_text(&terminal);
        let lines: Vec<&str> = txt.lines().collect();

        // Fewer than 7 cards per row on 174 cols (should be 5)
        let first_card_row = lines[4];
        let card_borders = first_card_row.matches('┌').count();
        assert!(card_borders <= 5, "expected <= 5 cards per row, got {card_borders}:\n{first_card_row}");

        // Rightmost card border reaches right edge (within 1 col of outer box edge)
        let right_edge = first_card_row.rfind('┐').unwrap();
        assert!(right_edge >= 171, "expected flush right edge, got {right_edge}:\n{first_card_row}");

        // Bottom row inside outer box (line index 32 for 36-high terminal with 2-line footer + outer bottom border at 33)
        // must contain a card's bottom border '┘' (no wasted empty strip)
        let last_inner_line = lines[32];
        assert!(
            last_inner_line.contains('┘'),
            "expected cards to fill bottom of outer box without wasted gap, line 32:\n{last_inner_line}"
        );
    }

    #[test]
    fn ui_queue_modal_renders_left_icon_on_kitty_and_flush_left_without_kitty() {
        let tmp = tempfile::tempdir().unwrap();
        let icons = tmp.path().join("icons");
        std::fs::create_dir_all(icons.join("64x64")).unwrap();
        let gimp_png = icons.join("64x64/org.gimp.GIMP.png");
        std::fs::write(&gimp_png, b"fake-png").unwrap();

        let make_apps = || {
            vec![AppEntry {
                id: "org.gimp.GIMP".into(),
                name: "GIMP".into(),
                summary: "Image Editor".into(),
                description: String::new(),
                developer: None,
                license: None,
                homepage: None,
                latest_version: Some("3.0".into()),
                download_size: None,
                installed_size: None,
                runtime: None,
                categories: vec![],
                icon_name: Some("org.gimp.GIMP.png".into()),
                icons_dir: Some(icons.clone()),
                remote: "flathub".into(),
                scope: InstallScope::System,
                verified: true,
                monthly_downloads: Some(80_000),
                installed: None,
            }]
        };

        // 1. Kitty supported: Installing card shows GIMP icon on left, and UpdateAll card sits flush left
        let mut terminal = Terminal::new(TestBackend::new(110, 32)).unwrap();
        let mut kitty_app = TuiApp::new_with_kitty(true);
        kitty_app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: make_apps(),
            remotes: vec![],
            warnings: vec![],
        });
        kitty_app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)); // Detail
        kitty_app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)); // Confirm
        kitty_app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)); // Enqueue #1 + open queue
        kitty_app.enqueue_test_update_all(); // Enqueue #2 (UpdateAll -> no icon)
        kitty_app.apply_worker_event(WorkerEvent::OpStarted { task_id: 1 });
        kitty_app.apply_worker_event(WorkerEvent::OpProgress {
            task_id: 1,
            line: "Downloading 60%".into(),
            percent: Some(60),
        });

        let mut info = RenderFrameInfo::default();
        terminal
            .draw(|f| {
                info = render(f, &mut kitty_app);
            })
            .unwrap();
        assert!(info.should_render_icons);
        assert_eq!(info.icon_placements.len(), 1);
        assert_eq!(
            info.icon_placements[0].path.as_deref(),
            Some(gimp_png.as_path())
        );
        let txt = buffer_text(&terminal);
        assert!(txt.contains("Install & Task Queue"), "modal:\n{txt}");
        assert!(txt.contains("Installing"), "modal:\n{txt}");
        assert!(txt.contains("Queue"), "modal:\n{txt}");
        assert!(txt.contains("60%"), "modal:\n{txt}");

        // 2. Non-Kitty: 0 icon placements, both GIMP and Update All shift flush left inside their cards
        let mut plain_app = TuiApp::new_with_kitty(false);
        plain_app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: make_apps(),
            remotes: vec![],
            warnings: vec![],
        });
        plain_app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        plain_app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        plain_app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        plain_app.apply_worker_event(WorkerEvent::OpStarted { task_id: 1 });
        plain_app.apply_worker_event(WorkerEvent::OpProgress {
            task_id: 1,
            line: "Installing 75%".into(),
            percent: Some(75),
        });

        let mut plain_info = RenderFrameInfo::default();
        terminal
            .draw(|f| {
                plain_info = render(f, &mut plain_app);
            })
            .unwrap();
        assert!(!plain_info.should_render_icons);
        assert!(plain_info.icon_placements.is_empty());
        let plain_txt = buffer_text(&terminal);
        let gimp_line = plain_txt
            .lines()
            .find(|l| l.contains("GIMP") && l.contains("Install"))
            .expect("GIMP line missing");
        let card_left = gimp_line.find('│').unwrap();
        let name_col = gimp_line.find("GIMP").unwrap();
        assert!(
            name_col <= card_left + 4,
            "expected GIMP pushed flush-left without icon gap in {gimp_line:?}"
        );
    }

    #[test]
    fn ui_renders_sidebar_and_updates_screen_with_action_button() {
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        let mut app = TuiApp::new_with_kitty(false);
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: vec![AppEntry {
                id: "com.discordapp.Discord".into(),
                name: "Discord".into(),
                summary: "Chat".into(),
                description: String::new(),
                developer: None,
                license: None,
                homepage: None,
                latest_version: Some("0.0.79".into()),
                download_size: None,
                installed_size: None,
                runtime: None,
                categories: vec!["Network".into()],
                icon_name: None,
                icons_dir: None,
                remote: "flathub".into(),
                scope: InstallScope::System,
                verified: true,
                monthly_downloads: Some(150_000),
                installed: None,
            }],
            remotes: vec![],
            warnings: vec![],
        });

        app.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));
        terminal.draw(|f| { let _ = render(f, &mut app); }).unwrap();
        let with_sidebar = buffer_text(&terminal);
        assert!(with_sidebar.contains("Menu (m)"), "sidebar:\n{with_sidebar}");
        assert!(with_sidebar.contains("Home"), "sidebar:\n{with_sidebar}");
        assert!(with_sidebar.contains("Updates"), "sidebar:\n{with_sidebar}");
        assert!(with_sidebar.contains("Clean Unused"), "sidebar:\n{with_sidebar}");
        assert!(with_sidebar.contains("Game"), "sidebar:\n{with_sidebar}");

        // Navigate to Updates and render Update All (Enter) button
        app.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)); // Installed
        app.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)); // Updates
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.apply_worker_event(WorkerEvent::UpdatesLoaded(Ok(vec![
            flatstore_core::model::PendingUpdate {
                id: "com.discordapp.Discord".into(),
                ref_id: "app/com.discordapp.Discord/x86_64/stable".into(),
                name: "Discord".into(),
                version: "0.0.80".into(),
                origin: "flathub".into(),
                scope: InstallScope::System,
            },
        ])));
        terminal.draw(|f| { let _ = render(f, &mut app); }).unwrap();
        let updates_txt = buffer_text(&terminal);
        assert!(updates_txt.contains("Updates Available"), "updates:\n{updates_txt}");
        assert!(updates_txt.contains("Update All (Enter)"), "updates:\n{updates_txt}");
        assert!(updates_txt.contains("Discord"), "updates:\n{updates_txt}");
    }

    #[test]
    fn ui_renders_overrides_modal_on_detail_screen() {
        let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
        let mut app = TuiApp::new_with_kitty(false);
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: vec![AppEntry {
                id: "app.zen_browser.zen".into(),
                name: "Zen".into(),
                summary: "Browser".into(),
                description: String::new(),
                developer: None,
                license: None,
                homepage: None,
                latest_version: Some("1.24".into()),
                download_size: None,
                installed_size: None,
                runtime: None,
                categories: vec![],
                icon_name: None,
                icons_dir: None,
                remote: "flathub".into(),
                scope: InstallScope::System,
                verified: true,
                monthly_downloads: None,
                installed: None,
            }],
            remotes: vec![],
            warnings: vec![],
        });
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.apply_worker_event(WorkerEvent::PermissionsLoaded {
            app_id: "app.zen_browser.zen".into(),
            scope: InstallScope::System,
            report: Ok(PermissionReport {
                sections: vec![],
                override_path: None,
                override_raw: Some("[Context]\nfilesystems=xdg-download;\n".into()),
            }),
        });
        app.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE));

        terminal.draw(|f| { let _ = render(f, &mut app); }).unwrap();
        let txt = buffer_text(&terminal);
        assert!(txt.contains("Permissions & Overrides"), "modal:\n{txt}");
        assert!(txt.contains("Network & IPC"), "modal:\n{txt}");
        assert!(txt.contains("Downloads"), "modal:\n{txt}");
        assert!(txt.contains("[Allow]"), "modal:\n{txt}");
        assert!(txt.contains("[Default]"), "modal:\n{txt}");
    }

    #[test]
    fn ui_tmux_modal_suppresses_background_unicode_placeholders() {
        let tmp = tempfile::tempdir().unwrap();
        let icons = tmp.path().join("icons");
        std::fs::create_dir_all(icons.join("64x64")).unwrap();
        let png = icons.join("64x64/org.gimp.GIMP.png");
        std::fs::write(&png, b"fake").unwrap();

        let mut terminal = Terminal::new(TestBackend::new(110, 32)).unwrap();
        let mut app = TuiApp::new_with_kitty(true);
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: vec![AppEntry {
                id: "org.gimp.GIMP".into(),
                name: "GIMP".into(),
                summary: "Image Editor".into(),
                description: String::new(),
                developer: None,
                license: None,
                homepage: None,
                latest_version: Some("3.0".into()),
                download_size: None,
                installed_size: None,
                runtime: None,
                categories: vec![],
                icon_name: Some("org.gimp.GIMP.png".into()),
                icons_dir: Some(icons),
                remote: "flathub".into(),
                scope: InstallScope::System,
                verified: true,
                monthly_downloads: Some(100),
                installed: None,
            }],
            remotes: vec![],
            warnings: vec![],
        });
        let mut ids = HashMap::new();
        ids.insert(png, 11u8);

        // Open ConfirmModal over IconGrid -> ZERO U+10EEEE placeholders may leak around modal
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let mut info = RenderFrameInfo::default();
        terminal
            .draw(|f| {
                info = render_with_placeholders(f, &mut app, Some(&ids));
            })
            .unwrap();
        assert!(!info.should_render_icons);
        assert!(info.icon_placements.is_empty());
        let txt = buffer_text(&terminal);
        assert!(
            !txt.contains('\u{10EEEE}'),
            "background placeholders must be suppressed under ConfirmModal:\n{txt}"
        );
    }

    #[test]
    fn ui_detail_shows_disabled_installing_button_when_app_is_installing() {
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        let mut app = TuiApp::new_with_kitty(false);
        app.apply_worker_event(WorkerEvent::CatalogLoaded {
            apps: vec![AppEntry {
                id: "com.google.Chrome".into(),
                name: "Google Chrome".into(),
                summary: "Browser".into(),
                description: String::new(),
                developer: None,
                license: None,
                homepage: None,
                latest_version: Some("158.0".into()),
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
            }],
            remotes: vec![],
            warnings: vec![],
        });

        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.apply_worker_event(WorkerEvent::OpStarted { task_id: 1 });
        app.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));

        terminal.draw(|f| { let _ = render(f, &mut app); }).unwrap();
        let txt = buffer_text(&terminal);
        assert!(txt.contains("[Installing...]"), "detail:\n{txt}");
        assert!(txt.contains("Cancel (Enter)"), "detail:\n{txt}");
        assert!(!txt.contains("Install (Enter)"), "detail must disable Install button:\n{txt}");
    }

    #[test]
    fn ui_sidebar_promo_box_adapts_to_kitty_and_selection_colors() {
        // 1) Non-Kitty: no icon, snug top border directly above invite text, shows GitHub URL, Yellow -> Green on select
        let mut terminal = Terminal::new(TestBackend::new(100, 32)).unwrap();
        let mut app = TuiApp::new_with_kitty(false);
        app.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));

        let mut info = RenderFrameInfo::default();
        terminal.draw(|f| { info = render(f, &mut app); }).unwrap();
        assert!(!info.should_render_icons);
        assert!(info.icon_placements.is_empty());

        let txt = buffer_text(&terminal);
        assert!(txt.contains("AUR-Store"), "promo title:\n{txt}");
        assert!(txt.contains("Enjoy this store?"), "promo text:\n{txt}");
        assert!(
            txt.contains("https://github.com/") && txt.contains("FarNickel/AUR-Store"),
            "github url:\n{txt}"
        );

        // Verify top border of AUR-Store box is immediately above "Enjoy this store?" (no wasted rows)
        let lines: Vec<&str> = txt.lines().collect();
        let box_top_idx = lines.iter().position(|l| l.contains("AUR-Store") && l.contains('┌')).unwrap();
        assert!(
            lines[box_top_idx + 1].contains("Enjoy this store?"),
            "non-kitty box should have snug top border:\n{}\n{}",
            lines[box_top_idx],
            lines[box_top_idx + 1]
        );
        let top_x = lines[box_top_idx].chars().position(|c| c == '┌').unwrap() as u16;
        assert_eq!(
            terminal.backend().buffer()[(top_x, box_top_idx as u16)].fg,
            Color::Yellow
        );

        // Select promo box with 'k' -> border turns Green
        app.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
        assert!(app.is_promo_selected());
        terminal.draw(|f| { let _ = render(f, &mut app); }).unwrap();
        assert_eq!(
            terminal.backend().buffer()[(top_x, box_top_idx as u16)].fg,
            Color::Green
        );

        // 2) Kitty: taller box with icon placement above invite text, and omits GitHub URL
        let tmp = tempfile::tempdir().unwrap();
        let icon_png = tmp.path().join("aur-store.png");
        std::fs::write(&icon_png, b"\x89PNG\r\n\x1a\n").unwrap();

        let mut kitty_app = TuiApp::new_with_kitty(true);
        kitty_app.set_promo_icon_path(Some(icon_png.clone()));
        kitty_app.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));

        let mut kitty_info = RenderFrameInfo::default();
        terminal.draw(|f| { kitty_info = render(f, &mut kitty_app); }).unwrap();
        assert!(kitty_info.should_render_icons);
        assert!(
            kitty_info.icon_placements.iter().any(|p| p.path.as_ref() == Some(&icon_png)),
            "expected AUR-Store icon placement: {:?}",
            kitty_info.icon_placements
        );
        let kitty_txt = buffer_text(&terminal);
        assert!(kitty_txt.contains("Enjoy this store?"), "kitty promo text:\n{kitty_txt}");
        assert!(
            !kitty_txt.contains("TheFarNickel/AUR-Store"),
            "kitty promo box should omit GitHub URL:\n{kitty_txt}"
        );
    }
}
