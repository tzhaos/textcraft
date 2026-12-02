//! Pure-Rust self-contained Markdown → Styled HTML exporter (`v1.9`).
//!
//! Produces a single zero-CDN HTML5 document with embedded CSS matching TextCraft's
//! Antigravity / GitHub / Academic presets, GitHub Alerts, GFM tables, footnotes,
//! optional sticky Table of Contents, and crisp `@media print` pagination.

use std::fmt::Write as _;
use std::path::Path;

use craft_atomic::atomic_write;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd, html};

/// Visual theme preset for standalone HTML export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HtmlExportTheme {
    /// Clean editorial Antigravity aesthetic with Deep Indigo accents.
    #[default]
    Antigravity,
    /// Classic GitHub technical documentation styling.
    GitHub,
    /// Serif-inspired scholarly / academic paper typography.
    Academic,
}

impl HtmlExportTheme {
    /// Stable UI label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Antigravity => "Antigravity",
            Self::GitHub => "GitHub",
            Self::Academic => "Academic",
        }
    }
}

/// Configuration for [`render_markdown_to_standalone_html`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlExportOptions {
    /// HTML `<title>` and optional print header title.
    pub title: String,
    /// Visual CSS theme preset.
    pub theme: HtmlExportTheme,
    /// Include an automatic Table of Contents navigation block generated from headings.
    pub include_toc: bool,
    /// Include a clean top document header & footer metadata bar.
    pub include_header_footer: bool,
    /// Soft-wrap long lines inside fenced code blocks.
    pub wrap_code: bool,
}

impl Default for HtmlExportOptions {
    fn default() -> Self {
        Self {
            title: "TextCraft Document".to_owned(),
            theme: HtmlExportTheme::Antigravity,
            include_toc: true,
            include_header_footer: true,
            wrap_code: false,
        }
    }
}

fn slugify_heading(text: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in text.trim().chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                slug.push(lc);
            }
            last_dash = false;
        } else if (ch.is_whitespace() || ch == '-' || ch == '_') && !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let trimmed = slug.trim_end_matches('-');
    if trimmed.is_empty() { "section".to_owned() } else { trimmed.to_owned() }
}

fn collect_headings(markdown: &str) -> Vec<(u8, String, String)> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES);
    let parser = Parser::new_ext(markdown, opts);
    let mut headings = Vec::new();
    let mut cur_level: Option<u8> = None;
    let mut cur_text = String::new();
    for ev in parser {
        match ev {
            Event::Start(Tag::Heading { level, .. }) => {
                cur_level = Some(match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                });
                cur_text.clear();
            }
            Event::Text(t) | Event::Code(t) if cur_level.is_some() => cur_text.push_str(&t),
            Event::End(TagEnd::Heading(_)) => {
                if let Some(lvl) = cur_level.take() {
                    let trimmed = cur_text.trim().to_owned();
                    if !trimmed.is_empty() {
                        let slug = slugify_heading(&trimmed);
                        headings.push((lvl, trimmed, slug));
                    }
                }
            }
            _ => {}
        }
    }
    headings
}

fn theme_css(theme: HtmlExportTheme, wrap_code: bool) -> String {
    let (font_stack, max_w, accent, bg, card_bg) = match theme {
        HtmlExportTheme::Antigravity => {
            (r#""Segoe UI", "Microsoft YaHei", -apple-system, BlinkMacSystemFont, sans-serif"#, "780px", "#2B458F", "#FFFFFF", "#F7F8FB")
        }
        HtmlExportTheme::GitHub => (
            r#"-apple-system, BlinkMacSystemFont, "Segoe UI", "Microsoft YaHei", Helvetica, Arial, sans-serif"#,
            "860px",
            "#0969DA",
            "#FFFFFF",
            "#F6F8FA",
        ),
        HtmlExportTheme::Academic => (r#""Georgia", "Songti SC", "SimSun", "Times New Roman", serif"#, "740px", "#1E3A5F", "#FDFDFB", "#F4F4F0"),
    };
    let code_wrap = if wrap_code { "pre-wrap" } else { "pre" };
    format!(
        r#"
:root {{
  --accent: {accent};
  --bg: {bg};
  --card: {card_bg};
  --border: #D2D8E4;
  --divider: #E6EAF2;
  --text: #181D27;
  --muted: #5A6478;
}}
* {{ box-sizing: border-box; }}
body {{
  margin: 0;
  padding: 40px 24px 72px;
  background: var(--bg);
  color: var(--text);
  font-family: {font_stack};
  font-size: 15px;
  line-height: 1.7;
}}
main {{ max-width: {max_w}; margin: 0 auto; }}
header.tc-doc-header {{
  display: flex; justify-content: space-between; align-items: baseline;
  border-bottom: 1px solid var(--divider); padding-bottom: 12px; margin-bottom: 28px;
  font-size: 12px; color: var(--muted);
}}
nav.tc-toc {{
  background: var(--card); border: 1px solid var(--divider); border-left: 3px solid var(--accent);
  border-radius: 8px; padding: 14px 18px; margin-bottom: 28px;
}}
nav.tc-toc h2 {{ margin: 0 0 8px; font-size: 13px; color: var(--accent); text-transform: uppercase; letter-spacing: .04em; border: 0; padding: 0; }}
nav.tc-toc ul {{ margin: 0; padding-left: 16px; list-style: none; }}
nav.tc-toc li {{ margin: 4px 0; font-size: 13.5px; }}
nav.tc-toc a {{ color: var(--muted); text-decoration: none; }}
nav.tc-toc a:hover {{ color: var(--accent); text-decoration: underline; }}
h1, h2, h3, h4 {{ color: var(--text); line-height: 1.35; margin-top: 1.7em; margin-bottom: 0.6em; }}
h1 {{ font-size: 2em; border-bottom: 1px solid var(--divider); padding-bottom: 0.35em; }}
h2 {{ font-size: 1.45em; }}
a {{ color: var(--accent); text-decoration: none; }}
a:hover {{ text-decoration: underline; }}
code {{
  font-family: "Cascadia Code", "JetBrains Mono", "Liberation Mono", Consolas, monospace;
  font-size: 0.9em; background: var(--card); padding: 2px 5px; border-radius: 4px;
}}
pre {{
  background: var(--card); border: 1px solid var(--divider); border-radius: 8px;
  padding: 14px 16px; overflow-x: auto; white-space: {code_wrap}; line-height: 1.55;
}}
pre code {{ background: none; padding: 0; }}
blockquote {{
  margin: 16px 0; padding: 10px 16px; border-left: 3px solid var(--accent);
  background: var(--card); border-radius: 0 8px 8px 0; color: var(--muted);
}}
table {{ width: 100%; border-collapse: collapse; margin: 18px 0; font-size: 14px; }}
th, td {{ padding: 9px 12px; border-bottom: 1px solid var(--divider); text-align: left; }}
th {{ background: var(--card); font-weight: 600; color: var(--text); }}
img {{ max-width: 100%; height: auto; border-radius: 6px; }}
hr {{ border: 0; border-top: 1px solid var(--divider); margin: 28px 0; }}
footer.tc-doc-footer {{
  margin-top: 48px; padding-top: 14px; border-top: 1px solid var(--divider);
  font-size: 12px; color: var(--muted); text-align: right;
}}
@media print {{
  body {{ padding: 0; }}
  nav.tc-toc {{ break-inside: avoid; }}
  pre, blockquote, table {{ break-inside: avoid; }}
}}
"#
    )
}

/// Renders `markdown` into a complete, zero-dependency standalone HTML5 document string.
#[must_use]
pub fn render_markdown_to_standalone_html(markdown: &str, opts: &HtmlExportOptions) -> String {
    let mut pm_opts = Options::empty();
    pm_opts
        .insert(Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES | Options::ENABLE_GFM);

    let headings = collect_headings(markdown);
    let parser = Parser::new_ext(markdown, pm_opts);
    let mut body_html = String::new();
    html::push_html(&mut body_html, parser);

    let escaped_title = html_escape::encode_text(&opts.title);
    let css = theme_css(opts.theme, opts.wrap_code);

    let mut out = String::with_capacity(body_html.len() + css.len() + 1024);
    let _ = write!(
        out,
        "<!DOCTYPE html>\n<html lang=\"zh-CN\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{escaped_title}</title>\n<style>{css}</style>\n</head>\n<body>\n<main>\n"
    );

    if opts.include_header_footer {
        let _ = writeln!(
            out,
            "<header class=\"tc-doc-header\"><span>{escaped_title}</span><span>Exported by TextCraft v2.0 · {}</span></header>",
            opts.theme.label()
        );
    }

    if opts.include_toc && !headings.is_empty() {
        out.push_str("<nav class=\"tc-toc\"><h2>目录 · Contents</h2><ul>\n");
        for (lvl, text, slug) in &headings {
            let indent_px = usize::from(lvl.saturating_sub(1)) * 14;
            let esc = html_escape::encode_text(text);
            let _ = writeln!(out, "<li style=\"margin-left:{indent_px}px\"><a href=\"#{slug}\">{esc}</a></li>");
        }
        out.push_str("</ul></nav>\n");
    }

    out.push_str(&body_html);

    if opts.include_header_footer {
        out.push_str("\n<footer class=\"tc-doc-footer\">Generated locally by TextCraft (Pure Rust · Zero Telemetry)</footer>");
    }
    out.push_str("\n</main>\n</body>\n</html>\n");
    out
}

/// Atomically writes a standalone styled HTML export to `dest_path` using `craft-atomic`.
pub fn export_markdown_html_atomic(markdown: &str, dest_path: &Path, opts: &HtmlExportOptions) -> Result<(), String> {
    let html_doc = render_markdown_to_standalone_html(markdown, opts);
    atomic_write(dest_path, html_doc.as_bytes()).map_err(|e| format!("Failed to write HTML export: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_standalone_html_with_toc_table_and_theme() {
        let md = "# Title\n\n## Architecture\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn hi() {}\n```\n";
        let html = render_markdown_to_standalone_html(
            md,
            &HtmlExportOptions {
                title: "Spec".to_owned(),
                theme: HtmlExportTheme::Antigravity,
                include_toc: true,
                include_header_footer: true,
                wrap_code: true,
            },
        );
        assert!(html.contains("<!DOCTYPE html>"));
        assert!(html.contains("<title>Spec</title>"));
        assert!(html.contains("nav class=\"tc-toc\""));
        assert!(html.contains("Architecture"));
        assert!(html.contains("<table>"));
        assert!(html.contains("pre-wrap"));
    }
}
