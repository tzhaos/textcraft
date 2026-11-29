# TextCraft

**A fast, clean-room plain text and code editor built in 100% pure Rust — designed for the ArtCraft ecosystem.**

[![GitHub Releases](https://img.shields.io/github/v/release/tzhaos/textcraft?label=Download)](https://github.com/tzhaos/textcraft/releases)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)

TextCraft is built to replace the default desktop notepad and rival heavyweight classic text editors on launch speed, encoding fidelity, huge-file handling, and keyboard/AI ergonomics — while sharing ArtCraft's native `egui` + `craft-ui` + Suite Themes design system (`#![forbid(unsafe_code)]`, zero Electron, zero WebView).

## Download

Pre-built native binaries and installers are published on **[GitHub Releases](https://github.com/tzhaos/textcraft/releases)** with `SHA256SUMS.txt` verification and built-in `craft-update` auto-updates:

- **Windows (x64 & ARM64)**: `.msi` installer and portable `.zip`
- **macOS (Apple Silicon & Intel)**: Universal `.dmg`
- **Linux (x64 & ARM64)**: `.tar.gz` archive

## Key Features

- **Pure-Rust Native Performance**: `eframe` + `wgpu` rendering, `ropey` Rope buffer, Large File Protection Mode (>16 MiB configurable threshold), zero-copy streaming search, lazy tab hydration, and single-instance pure-Rust IPC.
- **Real-World Encodings & Crash-Safe Saving**: automatic encoding detection (`chardetng`) across 17 encodings (`UTF-8`, `UTF-8 BOM`, `UTF-16LE/BE`, `GB18030`, `Big5`, `Shift_JIS`, `EUC-KR`, `Windows-1252`, etc.), binary sniffing, and atomic crash-safe writes (`craft-atomic`).
- **Power-User Editing & Navigation**:
  - Multi-cursor atomic editing (`Alt+Click`, `Ctrl+Alt+Up/Down`, `Alt+J`, `Ctrl+Shift+L`) and rectangular column/block selection (`Alt+Shift`).
  - Smart multi-line `Tab`/`Shift+Tab` indent/outdent, auto-closing brackets/quotes with overtype & paired backspace, word-occurrence highlighting, scrollbar overview marks, bookmarks (`Ctrl+F2`/`F2`), and code folding.
  - Flexible multi-directional **Split View** (drag-to-split + Sync Scroll), built-in **Side-by-Side Diff Viewer** (`F7` hunk navigation), parallel **Find in Files** with glob filters, **Find History** + **Find/Replace in Selection**, **Open Tabs Quick Switcher**, and **Relative Semantic Macros** (`Ctrl+Shift+R` / `Ctrl+Shift+M`).
- **Live Log Tail & Structured Text Toolbox**:
  - Live Log Tail (`View -> Follow Tail` / `Tail -f`), `.log` severity highlighting, and 1-click ERROR / WARN log extraction.
  - Pure-Rust **JSON** & **XML** pretty-print/minify, **Base64** encode/decode, **URL** percent encode/decode, **`\uXXXX` Unicode** escape/unescape, CJK-aware delimiter column alignment (`=`, `:`, `,`, `Tab`), deduplicate lines, and reverse line order.
- **Native PDF 1.7 Export (`craft-pdf`)**: paginated A4 export with headers, optional line numbers, column wrap, Standard-14 Courier + Type0 CJK (`UniGB-UTF16-H`) across GUI (**File -> Export as PDF…**), CLI, and MCP.
- **Customizable UI, Keymaps & Bilingual i18n**: ArtCraft Suite Themes (`craft-theme-store`), restrained monochrome default accent with 6 architectural swatches, unified edge-aware floating menus, interactive **Settings -> Shortcuts** keymap editor with conflict detection, English & Simplified Chinese (`zh`) UI, and zero-admin Windows Explorer context menu (`以 TextCraft 编辑`).
- **Command-First CLI & Confined MCP Server**: headless `textcraft-cli` and path-confined JSON-RPC 2.0 MCP server (`14` tools over `craft-mcp-server`).

## Measured Performance (`cargo xtask bench`, `--release`)

| Benchmark | Result |
| --- | --- |
| 32 MiB Rope Load (390,169 lines) | **30.60 ms** (`1,045.9 MiB/s`) |
| 10,000 Random Line Jumps | **7.60 ms** (`0.76 µs/line`) |
| Zero-Copy Streaming Search (32 MiB full scan) | **27.55 ms** (`1,161.4 MiB/s`) |
| Zero-Copy Streaming Search (10k UI match cap) | **0.93 ms** |
| 4 MiB Single-Line Minified JSON Viewport Slice | **1.49 µs/frame** |
| 50-File Multi-Tab Open (Lazy vs Eager) | **0.20 ms** vs `9.46 ms` (**46.4× faster**) |

## CLI & MCP Usage

```bash
# File stats, search, parallel grep, unified diff, encoding/EOL conversion
textcraft-cli stats notes.txt
textcraft-cli find "ERROR" app.log
textcraft-cli grep "TODO" ./src
textcraft-cli diff old.rs new.rs
textcraft-cli convert legacy.txt utf-8 lf clean.txt

# Pure-Rust text transforms & native PDF export
textcraft-cli transform json-pretty data.json formatted.json
textcraft-cli transform xml-pretty config.xml
textcraft-cli transform base64-encode secret.txt
textcraft-cli export-pdf main.rs main.pdf

# Windows Explorer HKCU context menu integration (no admin required)
textcraft-cli register-shell
textcraft-cli shell-status
textcraft-cli unregister-shell

# Path-confined stdio MCP server (14 tools)
textcraft-cli mcp --automation-read-root ./docs --automation-write-root ./out
```

## Workspace Layout

- `crates/buffer` — Rope-backed text buffer, line endings, undo tree, folding, and multi-cursor editing
- `crates/encoding` — Encoding auto-detection, 17-encoding conversion, binary sniffer, and atomic I/O
- `crates/search` — Linear-time regex/literal/streaming search, parallel directory search, and side-by-side diff
- `crates/syntax` — Pure-Rust syntax highlighting (`syntect` + `.log` severity lexer) mapped to `craft-theme` tokens
- `crates/engine` — Headless multi-tab document engine, command dispatcher, macros, formatters, `craft-pdf` export, and session recovery
- `crates/mcp` — Path-confined JSON-RPC 2.0 MCP server (`craft-mcp-server`)
- `crates/ui-egui` — Native `craft-ui` workbench, virtual-scrolled `EditorView`, split panes, diff view, Settings, and headless screenshot QA (`capture_ui`)
- `apps/textcraft` — Native desktop GUI application
- `apps/textcraft-cli` — Headless CLI and MCP server binary
- `xtask` — Formatting, clippy, audit, test, screenshot, benchmark, icon, and version automation

## Building from Source

Requires Rust `1.95+` (Edition 2024).

```bash
cargo run -p textcraft
cargo run -p textcraft-cli -- --help
cargo xtask ci          # audit + fmt + clippy (-D warnings) + full workspace tests
cargo xtask bench       # release-mode large-file performance benchmark suite
cargo xtask screenshot  # headless 14-scenario UI screenshot & AccessKit audit
```

## Licence

Dual-licensed under `MIT OR Apache-2.0`. See [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE), [CHANGELOG.md](CHANGELOG.md), and [ATTRIBUTION.md](ATTRIBUTION.md).
