use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;

use flate2::read::GzDecoder;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use crate::model::{AppEntry, InstallScope};
use crate::CoreError;

const APPSTREAM_BUF_CAPACITY: usize = 64 * 1024;

/// Root directory containing `<remote>/<arch>/active/appstream.xml(.gz)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppStreamRoot {
    pub base_dir: PathBuf,
    pub scope: InstallScope,
}

/// Discovered AppStream catalog file for a single `(remote, scope)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppStreamSource {
    pub path: PathBuf,
    pub remote: String,
    pub scope: InstallScope,
    pub is_gzip: bool,
}

/// Returns the default system and user Flatpak AppStream cache roots.
pub fn default_roots() -> Vec<AppStreamRoot> {
    let mut roots = Vec::new();
    let system_dir = std::env::var_os("FLATPAK_SYSTEM_DIR")
        .map(|p| PathBuf::from(p).join("appstream"))
        .unwrap_or_else(|| PathBuf::from("/var/lib/flatpak/appstream"));
    roots.push(AppStreamRoot {
        base_dir: system_dir,
        scope: InstallScope::System,
    });

    let user_data = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    if let Some(dir) = user_data {
        roots.push(AppStreamRoot {
            base_dir: dir.join("flatpak/appstream"),
            scope: InstallScope::User,
        });
    }
    roots
}

/// Discovers AppStream files under each root for `arch`, preferring uncompressed `appstream.xml`.
pub fn discover_appstream_files(roots: &[AppStreamRoot], arch: &str) -> Vec<AppStreamSource> {
    let mut sources = Vec::new();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(&root.base_dir) else {
            continue;
        };
        let mut remote_dirs: Vec<_> = entries.filter_map(Result::ok).collect();
        remote_dirs.sort_by_key(|e| e.file_name());

        for entry in remote_dirs {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let remote = entry.file_name().to_string_lossy().into_owned();
            let active_dir = entry.path().join(arch).join("active");
            let xml_path = active_dir.join("appstream.xml");
            if xml_path.is_file() {
                sources.push(AppStreamSource {
                    path: xml_path,
                    remote,
                    scope: root.scope,
                    is_gzip: false,
                });
                continue;
            }
            let gz_path = active_dir.join("appstream.xml.gz");
            if gz_path.is_file() {
                sources.push(AppStreamSource {
                    path: gz_path,
                    remote,
                    scope: root.scope,
                    is_gzip: true,
                });
            }
        }
    }
    sources
}

/// Loads and parses all discovered AppStream files, returning parsed entries and non-fatal warnings.
pub fn load_appstream_catalog(roots: &[AppStreamRoot], arch: &str) -> (Vec<AppEntry>, Vec<String>) {
    let sources = discover_appstream_files(roots, arch);
    let mut all_apps = Vec::new();
    let mut warnings = Vec::new();

    for source in sources {
        let file = match File::open(&source.path) {
            Ok(f) => f,
            Err(err) => {
                warnings.push(format!("{}: {err}", source.path.display()));
                continue;
            }
        };
        let parsed = if source.is_gzip {
            let decoder = GzDecoder::new(BufReader::with_capacity(APPSTREAM_BUF_CAPACITY, file));
            parse_appstream_reader(
                BufReader::with_capacity(APPSTREAM_BUF_CAPACITY, decoder),
                &source.remote,
                source.scope,
            )
        } else {
            parse_appstream_reader(
                BufReader::with_capacity(APPSTREAM_BUF_CAPACITY, file),
                &source.remote,
                source.scope,
            )
        };
        match parsed {
            Ok(mut apps) => {
                let icons_dir = source.path.parent().map(|p| p.join("icons"));
                if let Some(dir) = icons_dir {
                    for app in &mut apps {
                        app.icons_dir = Some(dir.clone());
                    }
                }
                all_apps.extend(apps);
            }
            Err(err) => warnings.push(format!("{}: {err}", source.path.display())),
        }
    }

    (all_apps, warnings)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LangKind {
    Default,
    English,
    Other,
}

#[derive(Default)]
struct ComponentBuilder {
    active: bool,
    id: String,
    bundle_app_id: Option<String>,
    name: Option<String>,
    name_is_default: bool,
    summary: Option<String>,
    summary_is_default: bool,
    description: Option<String>,
    description_is_default: bool,
    developer: Option<String>,
    license: Option<String>,
    homepage: Option<String>,
    latest_version: Option<String>,
    latest_timestamp: Option<i64>,
    runtime: Option<String>,
    categories: Vec<String>,
    icon_name: Option<String>,
    icon_score: u8,
    verified: bool,
}

impl ComponentBuilder {
    fn into_app_entry(self, remote: &str, scope: InstallScope) -> Option<AppEntry> {
        let id = self
            .bundle_app_id
            .filter(|s| !s.is_empty())
            .unwrap_or(self.id);
        if !self.active || id.is_empty() {
            return None;
        }
        let name = self
            .name
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.clone());
        Some(AppEntry {
            id,
            name,
            summary: self.summary.unwrap_or_default(),
            description: self.description.unwrap_or_default(),
            developer: self.developer.filter(|s| !s.is_empty()),
            license: self.license.filter(|s| !s.is_empty()),
            homepage: self.homepage.filter(|s| !s.is_empty()),
            latest_version: self.latest_version.filter(|s| !s.is_empty()),
            download_size: None,
            installed_size: None,
            runtime: self.runtime.filter(|s| !s.is_empty()),
            categories: self.categories,
            icon_name: self.icon_name.filter(|s| !s.is_empty()),
            icons_dir: None,
            remote: remote.to_string(),
            scope,
            verified: self.verified,
            monthly_downloads: None,
            installed: None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveField {
    Id,
    Name(LangKind),
    Summary(LangKind),
    Description(LangKind),
    DeveloperName(LangKind),
    License,
    Homepage,
    Category,
    Bundle,
    Icon(u8),
    VerifiedCustom,
}

/// Streams AppStream XML from `reader`, filtering to application components and deduplicating by ID.
pub fn parse_appstream_reader<R: BufRead>(
    reader: R,
    remote: &str,
    scope: InstallScope,
) -> Result<Vec<AppEntry>, CoreError> {
    let mut xml = Reader::from_reader(reader);
    xml.config_mut().trim_text(false);

    let mut buf = Vec::with_capacity(4096);
    let mut apps: Vec<AppEntry> = Vec::new();
    let mut seen_ids: HashMap<String, usize> = HashMap::new();

    let mut comp = ComponentBuilder::default();
    let mut depth: usize = 0;
    let mut active_field: Option<(ActiveField, usize)> = None;
    let mut text_buf = String::new();
    let mut desc_buf = String::new();
    let mut in_developer = false;
    let mut in_categories = false;
    let mut in_releases = false;
    let mut in_custom = false;

    loop {
        match xml.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let tag = e.local_name();
                let tag_bytes = tag.as_ref();
                if depth == 2 && tag_bytes == b"component" {
                    comp = ComponentBuilder::default();
                    comp.active = is_app_component(e);
                } else if comp.active {
                    match (depth, tag_bytes) {
                        (3, b"id") => {
                            text_buf.clear();
                            active_field = Some((ActiveField::Id, depth));
                        }
                        (3, b"name") => {
                            let lang = parse_xml_lang(e);
                            if should_capture_lang(lang, comp.name_is_default, comp.name.is_some()) {
                                text_buf.clear();
                                active_field = Some((ActiveField::Name(lang), depth));
                            }
                        }
                        (3, b"summary") => {
                            let lang = parse_xml_lang(e);
                            if should_capture_lang(
                                lang,
                                comp.summary_is_default,
                                comp.summary.is_some(),
                            ) {
                                text_buf.clear();
                                active_field = Some((ActiveField::Summary(lang), depth));
                            }
                        }
                        (3, b"description") => {
                            let lang = parse_xml_lang(e);
                            if should_capture_lang(
                                lang,
                                comp.description_is_default,
                                comp.description.is_some(),
                            ) {
                                desc_buf.clear();
                                active_field = Some((ActiveField::Description(lang), depth));
                            }
                        }
                        (3, b"developer_name") => {
                            let lang = parse_xml_lang(e);
                            if should_capture_lang(lang, false, comp.developer.is_some()) {
                                text_buf.clear();
                                active_field = Some((ActiveField::DeveloperName(lang), depth));
                            }
                        }
                        (3, b"developer") => {
                            in_developer = true;
                        }
                        (4, b"name") if in_developer => {
                            let lang = parse_xml_lang(e);
                            if should_capture_lang(lang, false, comp.developer.is_some()) {
                                text_buf.clear();
                                active_field = Some((ActiveField::DeveloperName(lang), depth));
                            }
                        }
                        (3, b"project_license") => {
                            text_buf.clear();
                            active_field = Some((ActiveField::License, depth));
                        }
                        (3, b"url") if attr_eq(e, b"type", b"homepage") => {
                            text_buf.clear();
                            active_field = Some((ActiveField::Homepage, depth));
                        }
                        (3, b"categories") => {
                            in_categories = true;
                        }
                        (4, b"category") if in_categories => {
                            text_buf.clear();
                            active_field = Some((ActiveField::Category, depth));
                        }
                        (3, b"releases") => {
                            in_releases = true;
                        }
                        (4, b"release") if in_releases => {
                            record_release(&mut comp, e);
                        }
                        (3, b"custom") => {
                            in_custom = true;
                        }
                        (4, b"value")
                            if in_custom
                                && attr_eq(e, b"key", b"flathub::verification::verified") =>
                        {
                            text_buf.clear();
                            active_field = Some((ActiveField::VerifiedCustom, depth));
                        }
                        (3, b"bundle") if attr_eq(e, b"type", b"flatpak") => {
                            if let Some(rt) = attr_string(e, b"runtime") {
                                comp.runtime = Some(rt);
                            }
                            text_buf.clear();
                            active_field = Some((ActiveField::Bundle, depth));
                        }
                        (3, b"icon") if attr_eq(e, b"type", b"cached") => {
                            let score = icon_priority(e);
                            if score >= comp.icon_score {
                                text_buf.clear();
                                active_field = Some((ActiveField::Icon(score), depth));
                            }
                        }
                        _ if matches!(active_field, Some((ActiveField::Description(_), _))) => {
                            if tag_bytes == b"p" {
                                ensure_paragraph_break(&mut desc_buf);
                            } else if tag_bytes == b"li" {
                                if !desc_buf.is_empty() && !desc_buf.ends_with('\n') {
                                    desc_buf.push('\n');
                                }
                                desc_buf.push_str("- ");
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if comp.active {
                    let tag = e.local_name();
                    match (depth + 1, tag.as_ref()) {
                        (4, b"release") if in_releases => record_release(&mut comp, e),
                        (3, b"bundle") if attr_eq(e, b"type", b"flatpak") => {
                            if let Some(rt) = attr_string(e, b"runtime") {
                                comp.runtime = Some(rt);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Text(ref e)) => {
                if let Some((field, _)) = active_field {
                    let decoded = e.unescape()?;
                    if matches!(field, ActiveField::Description(_)) {
                        push_collapsed_whitespace(&mut desc_buf, decoded.as_ref());
                    } else {
                        text_buf.push_str(decoded.as_ref());
                    }
                }
            }
            Ok(Event::CData(ref e)) => {
                if let Some((field, _)) = active_field {
                    let text = std::str::from_utf8(e.as_ref()).unwrap_or_default();
                    if matches!(field, ActiveField::Description(_)) {
                        push_collapsed_whitespace(&mut desc_buf, text);
                    } else {
                        text_buf.push_str(text);
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let tag = e.local_name();
                let tag_bytes = tag.as_ref();

                if let Some((field, field_depth)) = active_field {
                    if depth == field_depth {
                        finish_field(&mut comp, field, &text_buf, &desc_buf);
                        active_field = None;
                    } else if matches!(field, ActiveField::Description(_))
                        && (tag_bytes == b"p" || tag_bytes == b"li" || tag_bytes == b"ul")
                    {
                        let trimmed_len = desc_buf.trim_end_matches(' ').len();
                        desc_buf.truncate(trimmed_len);
                        if !desc_buf.is_empty() && !desc_buf.ends_with('\n') {
                            desc_buf.push('\n');
                        }
                    }
                }

                if depth == 3 {
                    match tag_bytes {
                        b"developer" => in_developer = false,
                        b"categories" => in_categories = false,
                        b"releases" => in_releases = false,
                        b"custom" => in_custom = false,
                        _ => {}
                    }
                } else if depth == 2 && tag_bytes == b"component" {
                    let built = std::mem::take(&mut comp);
                    if let Some(entry) = built.into_app_entry(remote, scope) {
                        if let Some(&idx) = seen_ids.get(&entry.id) {
                            apps[idx] = entry;
                        } else {
                            let idx = apps.len();
                            seen_ids.insert(entry.id.clone(), idx);
                            apps.push(entry);
                        }
                    }
                    in_developer = false;
                    in_categories = false;
                    in_releases = false;
                    in_custom = false;
                    active_field = None;
                }

                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(CoreError::Xml(err)),
            _ => {}
        }
        buf.clear();
    }

    Ok(apps)
}

fn finish_field(comp: &mut ComponentBuilder, field: ActiveField, text_buf: &str, desc_buf: &str) {
    let trimmed = text_buf.trim();
    match field {
        ActiveField::Id => comp.id = trimmed.to_string(),
        ActiveField::Name(lang) => {
            if !trimmed.is_empty() {
                comp.name = Some(trimmed.to_string());
                if lang == LangKind::Default {
                    comp.name_is_default = true;
                }
            }
        }
        ActiveField::Summary(lang) => {
            if !trimmed.is_empty() {
                comp.summary = Some(trimmed.to_string());
                if lang == LangKind::Default {
                    comp.summary_is_default = true;
                }
            }
        }
        ActiveField::Description(lang) => {
            let cleaned = desc_buf
                .lines()
                .map(str::trim_end)
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string();
            if !cleaned.is_empty() {
                comp.description = Some(cleaned);
                if lang == LangKind::Default {
                    comp.description_is_default = true;
                }
            }
        }
        ActiveField::DeveloperName(_) => {
            if !trimmed.is_empty() {
                comp.developer = Some(trimmed.to_string());
            }
        }
        ActiveField::License => {
            if !trimmed.is_empty() {
                comp.license = Some(trimmed.to_string());
            }
        }
        ActiveField::Homepage => {
            if !trimmed.is_empty() {
                comp.homepage = Some(trimmed.to_string());
            }
        }
        ActiveField::Category => {
            if !trimmed.is_empty() && !comp.categories.iter().any(|c| c == trimmed) {
                comp.categories.push(trimmed.to_string());
            }
        }
        ActiveField::Bundle => {
            if let Some(rest) = trimmed.strip_prefix("app/") {
                if let Some(app_id) = rest.split('/').next().filter(|s| !s.is_empty()) {
                    comp.bundle_app_id = Some(app_id.to_string());
                }
            }
        }
        ActiveField::Icon(score) => {
            if !trimmed.is_empty() {
                comp.icon_name = Some(trimmed.to_string());
                comp.icon_score = score;
            }
        }
        ActiveField::VerifiedCustom => {
            comp.verified = trimmed.eq_ignore_ascii_case("true");
        }
    }
}

fn is_app_component(e: &BytesStart<'_>) -> bool {
    let Some(ty) = attr_string(e, b"type") else {
        return false;
    };
    matches!(
        ty.as_str(),
        "desktop-application" | "desktop" | "console-application"
    )
}

fn parse_xml_lang(e: &BytesStart<'_>) -> LangKind {
    for attr in e.attributes().flatten() {
        let key = attr.key.as_ref();
        if key == b"xml:lang" || key == b"lang" {
            let val = attr.unescape_value().unwrap_or_default();
            if val == "en" || val.starts_with("en_") || val.starts_with("en-") {
                return LangKind::English;
            }
            return LangKind::Other;
        }
    }
    LangKind::Default
}

fn should_capture_lang(lang: LangKind, has_default: bool, has_any: bool) -> bool {
    match lang {
        LangKind::Default => !has_default,
        LangKind::English => !has_default && !has_any,
        LangKind::Other => false,
    }
}

fn attr_eq(e: &BytesStart<'_>, name: &[u8], expected: &[u8]) -> bool {
    e.attributes()
        .flatten()
        .any(|a| a.key.as_ref() == name && a.value.as_ref() == expected)
}

fn attr_string(e: &BytesStart<'_>, name: &[u8]) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.as_ref() == name)
        .and_then(|a| a.unescape_value().ok())
        .map(|s| s.into_owned())
}

fn icon_priority(e: &BytesStart<'_>) -> u8 {
    match attr_string(e, b"width").as_deref() {
        Some("128") => 3,
        Some("64") => 2,
        _ => 1,
    }
}

fn record_release(comp: &mut ComponentBuilder, e: &BytesStart<'_>) {
    let Some(version) = attr_string(e, b"version") else {
        return;
    };
    let ts = attr_string(e, b"timestamp").and_then(|s| s.parse::<i64>().ok());
    let replace = match (comp.latest_timestamp, ts) {
        (None, _) if comp.latest_version.is_none() => true,
        (Some(prev), Some(curr)) => curr > prev,
        (None, Some(_)) => true,
        _ => false,
    };
    if replace {
        comp.latest_version = Some(version);
        comp.latest_timestamp = ts;
    }
}

fn ensure_paragraph_break(buf: &mut String) {
    if buf.is_empty() {
        return;
    }
    while buf.ends_with(' ') {
        buf.pop();
    }
    if !buf.ends_with("\n\n") {
        if !buf.ends_with('\n') {
            buf.push('\n');
        }
        buf.push('\n');
    }
}

fn push_collapsed_whitespace(buf: &mut String, text: &str) {
    let mut prev_space = buf.is_empty() || buf.ends_with([' ', '\n']);
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                buf.push(' ');
                prev_space = true;
            }
        } else {
            buf.push(ch);
            prev_space = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::GzEncoder, Compression};
    use std::io::{BufReader, Write};

    #[test]
    fn filters_non_app_components_and_preserves_default_lang() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<components version="0.8" origin="flatpak">
  <component type="runtime">
    <id>org.gnome.Platform</id>
    <name>GNOME Platform</name>
  </component>
  <component type="addon">
    <id>org.freedesktop.Platform.ffmpeg</id>
    <name>FFmpeg extension</name>
  </component>
  <component type="desktop-application">
    <id>ai.jan.Jan</id>
    <name>Jan</name>
    <name xml:lang="pl">Jan PL</name>
    <summary>Offline AI</summary>
    <summary xml:lang="pl">PL</summary>
    <project_license>Apache-2.0</project_license>
    <description>
      <p>Line 1</p>
      <ul>
        <li>Item A</li>
        <li>Item B</li>
      </ul>
    </description>
    <description xml:lang="pl"><p>PL</p></description>
    <developer><name>Menlo Research</name></developer>
    <icon type="cached" width="64" height="64">ai.jan.Jan.png</icon>
    <url type="homepage">https://jan.ai/</url>
    <categories><category>Utility</category></categories>
    <releases>
      <release timestamp="100" version="0.8.7"/>
      <release timestamp="200" version="0.8.8"/>
    </releases>
    <bundle type="flatpak" runtime="org.gnome.Platform/x86_64/51">app/ai.jan.Jan/x86_64/stable</bundle>
  </component>
</components>"#;

        let apps = parse_appstream_reader(BufReader::new(xml.as_bytes()), "flathub", InstallScope::System)
            .expect("should parse");
        assert_eq!(apps.len(), 1);
        let app = &apps[0];
        assert_eq!(app.id, "ai.jan.Jan");
        assert_eq!(app.name, "Jan");
        assert_eq!(app.summary, "Offline AI");
        assert!(app.description.contains("Line 1"));
        assert!(app.description.contains("- Item A"));
        assert!(app.description.contains("- Item B"));
        assert!(!app.description.contains("PL"));
        assert_eq!(app.developer.as_deref(), Some("Menlo Research"));
        assert_eq!(app.license.as_deref(), Some("Apache-2.0"));
        assert_eq!(app.homepage.as_deref(), Some("https://jan.ai/"));
        assert_eq!(app.latest_version.as_deref(), Some("0.8.8"));
        assert_eq!(app.runtime.as_deref(), Some("org.gnome.Platform/x86_64/51"));
        assert_eq!(app.icon_name.as_deref(), Some("ai.jan.Jan.png"));
        assert_eq!(app.categories, vec!["Utility".to_string()]);
    }

    #[test]
    fn falls_back_to_en_when_untagged_missing() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<components version="0.8">
  <component type="desktop-application">
    <id>org.example.App</id>
    <name xml:lang="pl">Aplikacja</name>
    <name xml:lang="en">Example App</name>
    <summary xml:lang="pl">Opis PL</summary>
    <summary xml:lang="en">English Summary</summary>
  </component>
</components>"#;

        let apps = parse_appstream_reader(BufReader::new(xml.as_bytes()), "flathub", InstallScope::System)
            .expect("should parse");
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Example App");
        assert_eq!(apps[0].summary, "English Summary");
    }

    #[test]
    fn discovers_xml_before_gz_and_falls_back_to_gz() {
        let tmp = tempfile::tempdir().unwrap();
        let flathub_active = tmp.path().join("flathub/x86_64/active");
        std::fs::create_dir_all(&flathub_active).unwrap();
        std::fs::write(
            flathub_active.join("appstream.xml"),
            r#"<components><component type="desktop-application"><id>org.one.App</id><name>One</name></component></components>"#,
        )
        .unwrap();
        std::fs::write(flathub_active.join("appstream.xml.gz"), b"ignored").unwrap();

        let fedora_active = tmp.path().join("fedora/x86_64/active");
        std::fs::create_dir_all(&fedora_active).unwrap();
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(
            br#"<components><component type="console-application"><id>org.two.Cli</id><name>Two</name></component></components>"#,
        )
        .unwrap();
        std::fs::write(fedora_active.join("appstream.xml.gz"), enc.finish().unwrap()).unwrap();

        let roots = vec![AppStreamRoot {
            base_dir: tmp.path().to_path_buf(),
            scope: InstallScope::System,
        }];
        let sources = discover_appstream_files(&roots, "x86_64");
        assert_eq!(sources.len(), 2);
        let flathub_src = sources.iter().find(|s| s.remote == "flathub").unwrap();
        let fedora_src = sources.iter().find(|s| s.remote == "fedora").unwrap();
        assert!(!flathub_src.is_gzip);
        assert!(fedora_src.is_gzip);

        let (apps, warnings) = load_appstream_catalog(&roots, "x86_64");
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
        assert_eq!(apps.len(), 2);
        assert!(apps.iter().any(|a| a.id == "org.one.App" && a.remote == "flathub"));
        assert!(apps.iter().any(|a| a.id == "org.two.Cli" && a.remote == "fedora"));
        let one = apps.iter().find(|a| a.id == "org.one.App").unwrap();
        assert_eq!(one.icons_dir.as_deref(), Some(flathub_active.join("icons").as_path()));
    }

    #[test]
    fn handles_malformed_xml_and_missing_dirs_with_warnings_no_panic() {
        let tmp = tempfile::tempdir().unwrap();
        let broken_active = tmp.path().join("broken/x86_64/active");
        std::fs::create_dir_all(&broken_active).unwrap();
        std::fs::write(broken_active.join("appstream.xml.gz"), b"not-a-valid-gzip").unwrap();

        let roots = vec![
            AppStreamRoot {
                base_dir: tmp.path().join("does-not-exist"),
                scope: InstallScope::User,
            },
            AppStreamRoot {
                base_dir: tmp.path().to_path_buf(),
                scope: InstallScope::System,
            },
        ];

        let (apps, warnings) = load_appstream_catalog(&roots, "x86_64");
        assert!(apps.is_empty());
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn deduplicates_duplicate_ids_within_same_remote_and_scope() {
        let xml = r#"<components>
  <component type="desktop-application"><id>org.dup.App</id><name>First</name></component>
  <component type="desktop-application"><id>org.dup.App</id><name>Second</name><summary>Better</summary></component>
</components>"#;
        let apps = parse_appstream_reader(BufReader::new(xml.as_bytes()), "flathub", InstallScope::System)
            .expect("should parse");
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Second");
        assert_eq!(apps[0].summary, "Better");
    }

    #[test]
    fn uses_flatpak_bundle_id_when_appstream_id_has_legacy_desktop_suffix() {
        let xml = r#"<components>
  <component type="desktop-application">
    <id>com.github.wwmm.easyeffects.desktop</id>
    <name>Easy Effects</name>
    <bundle type="flatpak" runtime="org.freedesktop.Platform/x86_64/25.08">app/com.github.wwmm.easyeffects/x86_64/stable</bundle>
  </component>
  <component type="desktop-application">
    <id>com.bitwarden.desktop</id>
    <name>Bitwarden</name>
    <bundle type="flatpak" runtime="org.freedesktop.Platform/x86_64/25.08">app/com.bitwarden.desktop/x86_64/stable</bundle>
  </component>
</components>"#;
        let apps = parse_appstream_reader(BufReader::new(xml.as_bytes()), "flathub", InstallScope::System)
            .expect("should parse");
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].id, "com.github.wwmm.easyeffects");
        assert_eq!(
            apps[0].runtime.as_deref(),
            Some("org.freedesktop.Platform/x86_64/25.08")
        );
        assert_eq!(apps[1].id, "com.bitwarden.desktop");
    }

    #[test]
    fn parses_flathub_verified_custom_tag() {
        let xml = r#"<components>
  <component type="desktop-application">
    <id>org.verified.App</id>
    <name>Verified App</name>
    <custom>
      <value key="flathub::verification::verified">true</value>
    </custom>
  </component>
  <component type="desktop-application">
    <id>org.unverified.App</id>
    <name>Unverified App</name>
    <custom>
      <value key="flathub::verification::verified">false</value>
    </custom>
  </component>
</components>"#;
        let apps = parse_appstream_reader(BufReader::new(xml.as_bytes()), "flathub", InstallScope::System)
            .expect("should parse");
        assert_eq!(apps.len(), 2);
        assert!(apps[0].verified);
        assert!(!apps[1].verified);
    }
}
