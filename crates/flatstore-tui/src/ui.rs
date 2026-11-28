use flatstore_core::model::{AppEntry, FilterMode};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{PermissionState, TuiApp, View};

pub fn render(frame: &mut Frame<'_>, app: &mut TuiApp) {
    let area = frame.area();
    match app.view().clone() {
        View::Browse => render_browse(frame, area, app),
        View::Detail {
            key,
            scroll,
            permissions,
        } => {
            if let Some(entry) = app.find_by_key(&key).cloned() {
                render_detail(frame, area, &entry, scroll, &permissions);
            } else {
                render_browse(frame, area, app);
            }
        }
    }
}

fn render_browse(frame: &mut Frame<'_>, area: Rect, app: &mut TuiApp) {
    let footer_height = if app.warnings().is_empty() { 2 } else { 3 };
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

    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(format!(" Flat Store ({}) ", app.filtered_count()));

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

    let mut footer_lines = vec![Line::from(Span::styled(
        app.status_message(),
        Style::default().fg(Color::Cyan),
    ))];
    if let Some(first_warn) = app.warnings().first() {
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
    footer_lines.push(Line::from(Span::styled(
        "/: Search  Esc: Clear  Tab: Filter  j/k: Move  Enter: Details  r: Refresh  q: Quit",
        Style::default().fg(Color::DarkGray),
    )));
    let footer = Paragraph::new(footer_lines);
    frame.render_widget(footer, outer[2]);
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

fn render_detail(
    frame: &mut Frame<'_>,
    area: Rect,
    entry: &AppEntry,
    scroll: u16,
    permissions: &PermissionState,
) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(5),
            Constraint::Min(6),
            Constraint::Length(1),
        ])
        .split(area);

    let badge = if let Some(inst) = &entry.installed {
        Span::styled(
            format!(" [Installed {}] ", inst.version),
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(" [Not installed] ", Style::default().fg(Color::DarkGray))
    };

    let header = Paragraph::new(vec![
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
    ])
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan))
            .title(" Application Details "),
    );
    frame.render_widget(header, chunks[0]);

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
        "Permissions (Read-only in Phase 1)",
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
                .border_style(Style::default().fg(Color::DarkGray)),
        );
    frame.render_widget(body, chunks[1]);

    let footer = Paragraph::new(Span::styled(
        "Esc/q: Back to list   j/k/PgUp/PgDn: Scroll   g: Top",
        Style::default().fg(Color::DarkGray),
    ));
    frame.render_widget(footer, chunks[2]);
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
    use flatstore_core::model::{AppEntry, InstallScope, InstalledApp};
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

        terminal.draw(|f| render(f, &mut app)).unwrap();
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
                }),
            }],
            remotes: vec![],
            warnings: vec![],
        });

        terminal.draw(|f| render(f, &mut app)).unwrap();
        let browse_txt = buffer_text(&terminal);
        assert!(browse_txt.contains("Zen Browser"));
        assert!(browse_txt.contains("flathub"));
        assert!(browse_txt.contains("user"));

        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        terminal.draw(|f| render(f, &mut app)).unwrap();
        let detail_txt = buffer_text(&terminal);
        assert!(detail_txt.contains("app.zen_browser.zen"));
        assert!(detail_txt.contains("Full description"));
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

        terminal.draw(|f| render(f, &mut app)).unwrap();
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

        terminal.draw(|f| render(f, &mut app)).unwrap();
        let browse_txt = buffer_text(&terminal);
        assert!(browse_txt.contains("232.2k/mo"), "browse:\n{browse_txt}");

        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        terminal.draw(|f| render(f, &mut app)).unwrap();
        let detail_txt = buffer_text(&terminal);
        assert!(detail_txt.contains("Verified"), "detail:\n{detail_txt}");
        assert!(detail_txt.contains("232,238") || detail_txt.contains("232.2k/mo"), "detail:\n{detail_txt}");
    }
}
