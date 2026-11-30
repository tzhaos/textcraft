//! Typora-style Markdown inline & block formatting helpers.

use super::parser::AlertKind;

/// Typora-style Markdown formatting action applied to the active selection or caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkdownFormatAction {
    ClearFormatting,
    Bold,
    Italic,
    InlineCode,
    Strike,
    Link,
    Heading(u8),
    TaskItem,
    BulletList,
    Quote,
    Alert(AlertKind),
    Table,
    CodeFence,
    Rule,
}

/// Applies a [`MarkdownFormatAction`] to `selected` text, returning the formatted replacement string.
#[must_use]
pub fn apply_format_to_selection(action: MarkdownFormatAction, selected: &str) -> String {
    match action {
        MarkdownFormatAction::ClearFormatting => strip_markdown_formatting(selected),
        MarkdownFormatAction::Bold => toggle_wrap(selected, "**", "bold"),
        MarkdownFormatAction::Italic => toggle_wrap(selected, "*", "italic"),
        MarkdownFormatAction::InlineCode => toggle_wrap(selected, "`", "code"),
        MarkdownFormatAction::Strike => toggle_wrap(selected, "~~", "strikethrough"),
        MarkdownFormatAction::Link => {
            if selected.is_empty() {
                "[link](https://)".to_owned()
            } else {
                format!("[{selected}](https://)")
            }
        }
        MarkdownFormatAction::Heading(0) => selected.trim_start_matches('#').trim_start().to_owned(),
        MarkdownFormatAction::Heading(level) => {
            let hashes = "#".repeat(usize::from(level.clamp(1, 6)));
            let stripped = selected.trim_start_matches('#').trim_start();
            if stripped.is_empty() { format!("{hashes} Heading") } else { format!("{hashes} {stripped}") }
        }
        MarkdownFormatAction::TaskItem => {
            if selected.is_empty() {
                "- [ ] ".to_owned()
            } else {
                selected.lines().map(|l| format!("- [ ] {l}")).collect::<Vec<_>>().join("\n")
            }
        }
        MarkdownFormatAction::BulletList => {
            if selected.is_empty() {
                "- ".to_owned()
            } else {
                selected.lines().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n")
            }
        }
        MarkdownFormatAction::Quote => {
            if selected.is_empty() {
                "> ".to_owned()
            } else {
                selected.lines().map(|l| format!("> {l}")).collect::<Vec<_>>().join("\n")
            }
        }
        MarkdownFormatAction::Alert(kind) => {
            let tag = format!("[!{}]", kind.title());
            if selected.is_empty() { format!("> {tag}\n> ") } else { format!("> {tag}\n> {selected}") }
        }
        MarkdownFormatAction::Table => "| Column A | Column B | Column C |\n| :--- | :---: | ---: |\n| Value 1 | Value 2 | Value 3 |".to_owned(),
        MarkdownFormatAction::CodeFence => {
            if selected.is_empty() {
                "```rust\n\n```".to_owned()
            } else {
                format!("```\n{selected}\n```")
            }
        }
        MarkdownFormatAction::Rule => "---".to_owned(),
    }
}

fn strip_markdown_formatting(input: &str) -> String {
    let mut lines = Vec::new();
    for line in input.lines() {
        let mut s = line.trim_start();
        s = s.trim_start_matches('#').trim_start();
        s = s.strip_prefix("> ").unwrap_or(s);
        s = s
            .strip_prefix("- [x] ")
            .or_else(|| s.strip_prefix("- [X] "))
            .or_else(|| s.strip_prefix("- [ ] "))
            .or_else(|| s.strip_prefix("- "))
            .or_else(|| s.strip_prefix("* "))
            .unwrap_or(s);
        let cleaned = s.replace("**", "").replace("__", "").replace("~~", "").replace(['`', '*'], "");
        lines.push(cleaned);
    }
    lines.join("\n")
}

fn toggle_wrap(selected: &str, marker: &str, placeholder: &str) -> String {
    if selected.is_empty() {
        return format!("{marker}{placeholder}{marker}");
    }
    if selected.len() >= marker.len() * 2 && selected.starts_with(marker) && selected.ends_with(marker) {
        selected[marker.len()..selected.len() - marker.len()].to_owned()
    } else {
        format!("{marker}{selected}{marker}")
    }
}
