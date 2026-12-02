<div align="center">

<img src="docs/images/icon.png" alt="TextCraft" width="128" height="128">

# TextCraft

**A fast plain text and code editor in pure Rust — built for Windows and the ArtCraft suite.**

<p><strong>English</strong> · <a href="README.zh-CN.md">简体中文</a></p>

Opens huge logs and legacy encodings without flinching, edits with multi-cursors and a floating Search / Replace / Mark / Compare studio, and exposes the same engine to CLI and MCP agents. No Electron, no WebView, no `unsafe` code.

[![written in Rust](https://img.shields.io/badge/written%20in-Rust-2B458F?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![runs on Windows](https://img.shields.io/badge/runs%20on-Windows-2B458F?style=flat-square)](https://github.com/tzhaos/textcraft/releases)
[![license MIT / Apache-2.0](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-2B458F?style=flat-square)](LICENSE-MIT)
[![agents MCP · CLI](https://img.shields.io/badge/agents-MCP%20%C2%B7%20CLI-2B458F?style=flat-square)](#for-agents-cli-and-mcp)

<p>
  <a href="#a-tour">A tour</a> ·
  <a href="#why-textcraft">Why TextCraft</a> ·
  <a href="#what-works-today">What works today</a> ·
  <a href="#measured-performance">Performance</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#for-agents-cli-and-mcp">For agents</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#downloads">Downloads</a> ·
  <a href="#license-and-credits">License</a>
</p>

<img src="docs/images/en/hero.png" alt="TextCraft main editor window in ArtCraft Pro Dark with Deep Indigo accent" width="100%">

</div>

---

## A tour

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/en/tour-editor-light.png" alt="Pure Minimal Light mode editor with 7px concave connected tabs and Git branch chip" width="100%">
      <br>
      <strong>Pure Minimal Light &amp; Connected Tabs.</strong> Cool-slate titlebar tabs fused seamlessly into a pure-white menu bar with 7px concave fillets, smooth 60–240 Hz tab reorder &amp; multi-window tear-off, Sticky Scroll headers, and pure-Rust Git status.
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/en/tour-settings.png" alt="FigCraft-aligned Left-Sidebar Settings Center with Deep Indigo accent and Display & Fluidity" width="100%">
      <br>
      <strong>Left-Sidebar Settings &amp; ArtCraft Themes.</strong> 224px vertical navigation with live search, Deep Indigo default accent, per-monitor DPI pixel snapping, 60–240+ Hz adaptive fluidity, interactive Shortcuts recorder, and full English / Simplified Chinese UI.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/en/tour-search-notifications.png" alt="Centered movable Search Studio and semantic-rail live progress toast" width="100%">
      <br>
      <strong>Centered Search Studio &amp; Live Notifications.</strong> A movable, modeless 5-tab studio (Find, Replace, Mark, Compare, In Files) paired with a non-blocking Toast stack showing live download progress (<code>MB / MB · %</code>).
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/en/tour-compare-center.png" alt="Compare tab and Notification Center drawer" width="100%">
      <br>
      <strong>Instant Compare &amp; Notification Center.</strong> Diff against disk, any open tab, or local files — plus a status-bar bell drawer keeping SHA-256 verified updates and notification history one click away.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/en/tour-diff.png" alt="Built-in side-by-side diff viewer in Obsidian Dark" width="100%">
      <br>
      <strong>Side-by-Side Diff Viewer.</strong> Inline character-level change highlights, synchronized scrolling, and <code>F7</code> / <code>Shift+F7</code> hunk navigation built straight into the workspace.
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/en/tour-export-studio.png" alt="Two-Pane Markdown Export Studio with Live A4 Paper Preview" width="100%">
      <br>
      <strong>Two-Pane Markdown Export Studio.</strong> Live A4 layout preview paired with 1-click Pure-Rust PDF 1.7 (<code>craft-pdf</code>) and zero-CDN Standalone HTML5 export across <code>Antigravity</code>, <code>GitHub</code>, and <code>Academic</code> typography themes.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/en/tour-preview.png" alt="Antigravity-grade Markdown Split Preview with Alerts, Syntect code cards, and aligned tables" width="100%">
      <br>
      <strong>Antigravity-Grade Markdown Split Preview.</strong> Lazily activated only on <code>.md</code> files (zero overhead on <code>.txt</code>): true Bold/Italic typography, 5 semantic Alerts, <code>syntect</code> code cards with 1-click Copy, pure-Rust Mermaid flowcharts, GFM footnotes, and aligned tables.
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/en/tour-markdown-live.png" alt="Single-canvas Markdown Live editing with collapsible margin table of contents" width="100%">
      <br>
      <strong>Single-Canvas Live Markdown &amp; Margin TOC.</strong> Switch cleanly between <code>Source</code> (with toggleable side-by-side Preview) and <code>Live</code> mode, featuring caret-aware inline token folding, <code>/</code> slash block commands, Focus mode, collapsible margin outline, and a hybrid right-click formatting toolbox.
    </td>
  </tr>
</table>

---

## Why TextCraft

- **Familiar.** Tabs, split views, multi-cursors, bookmarks, code folding, and a movable Find / Replace / Mark / Compare studio — everything Notepad++ and VS Code users expect, without plugin hunting.
- **Your files.** Plain files on disk in 17 real-world encodings (`UTF-8`, `UTF-8 BOM`, `UTF-16LE/BE`, `GB18030`, `Big5`, `Shift_JIS`, `EUC-KR`, `Windows-1252`), binary sniffing, and crash-safe atomic writes (`craft-atomic`).
- **Fast.** Pure-Rust `ropey` buffer, Large File Protection Mode (>16 MiB), zero-copy streaming search (`1,161 MiB/s`), lazy tab hydration (`46.4×` faster multi-file opens), and single-instance IPC.
- **Native Windows.** Built directly on `eframe` + `wgpu` + `craft-ui` with adaptive per-monitor DPI pixel-sharp rendering, adaptive 60–240+ Hz motion pacing, zero-admin `HKCU` Explorer integration, and Windows `.msi` / portable `.zip` packaging.
- **Built for agents.** Every document operation runs through a headless `textcraft-engine` exposed identically via `textcraft-cli` and a path-confined JSON-RPC 2.0 MCP server (`14` tools).
- **Private & safe.** Local-first with zero telemetry. Entire workspace enforces `#![forbid(unsafe_code)]` and zero `unwrap`/`expect`/`panic` in production code.
- **Open.** Dual-licensed under `MIT OR Apache-2.0` and built on the open [ArtCraft](https://github.com/storytold) `craft-libs` design system.

---

## What works today

| Area | Capabilities |
| --- | --- |
| **Editing & Navigation** | Rope buffer, multi-cursor editing (`Alt+Click`, `Ctrl+Alt+Up/Down`, `Alt+J`, `Ctrl+Shift+L`, `Alt+Enter` select all matches), rectangular column selection (`Alt+Shift`), smart `Tab`/`Shift+Tab` indent, auto-closing brackets with overtype & paired backspace, word-occurrence highlights, scrollbar overview marks, bookmarks (`Ctrl+F2`/`F2`), code folding, relative semantic macros (`Ctrl+Shift+R` / `Ctrl+Shift+M`). |
| **Search, Mark & Compare** | Centered movable 5-tab Search Studio (`Find`, `Replace`, `Mark`, `Compare`, `In Files`) — Normal / Extended (`\n`) / Regex modes, search & replace history, In Selection, Wrap, Preserve Case, Replace in All Open Tabs, Bookmark / Extract / Copy / Keep / Delete matching lines, parallel `.gitignore`-aware Find in Files with globs, and 1-click Diff against Disk, Open Tab, Split Panes, or any local file. |
| **Logs & Structured Tools** | Live Log Tail (`Tail -f`), non-destructive **Live Line Filter** (`Ctrl+Alt+F` with regex & invert), `.log` severity syntax highlighting, **Rainbow CSV / TSV columns**, **On-Demand MarkCraft Markdown** (`Source` / `Split` / `Live WYSIWYG` + customizable 27-icon vector toolbar), **Single-File Document Outline** (`Ctrl+Shift+O`), **Three-Tier Workbench** (`Minimal` / `Standard` / `Workspace` lazy folder tree), `Ctrl+P` Quick Switcher & `Ctrl+Tab` MRU cycling, JSON / XML / TOML pretty/minify, Base64, URL, `\uXXXX` Unicode, CJK-aware column alignment, numeric/lexicographical sort, join lines (`Ctrl+J`), line numbering, deduplicate, and reverse lines. |
| **Display & Notifications** | Adaptive per-monitor DPI & native refresh-rate telemetry (`60–240+ Hz`), physical-pixel grid snapping, frame-rate-independent kinetic smooth scrolling, unified bottom-right Toast stack with live progress bars, status-bar Notification Center drawer, and non-blocking `craft-update` self-updates with real-time `MB / MB · %` progress, cancel, and SHA-256 verification. |
| **Export & Windows Integration** | Native PDF 1.7 export (`craft-pdf`, Latin + CJK), ArtCraft Suite Theme sync (`craft-theme-store`), interactive `Settings -> Shortcuts` keymap editor with conflict detection, English & Simplified Chinese (`zh`) UI, and zero-admin `HKCU` Explorer context menu. |

---

## Measured performance

Measured on Windows x64 (`cargo xtask bench`, `--release`):

| Benchmark | Result |
| --- | --- |
| 32 MiB Streaming Disk Load (`256 KiB` chunks → `RopeBuilder`) | **21.48 ms** (`1,489.5 MiB/s`) |
| 32 MiB Streaming Atomic Save (`craft-atomic` zero full-file `String`) | **23.18 ms** (`1,380.7 MiB/s`) |
| 32 MiB Dirty Session v2 Autosave (UI thread handoff) | **6.6 µs** (`O(1)` Arc `Rope` → bg `.draft` stream) |
| 10,000 Random Line Jumps | **7.02 ms** (`0.70 µs/line`) |
| Zero-Copy Streaming Search (32 MiB full scan / 10k cap) | **27.60 ms** (`1,159.3 MiB/s`) / **0.97 ms** |
| 4 MiB Single-Line Minified JSON Viewport Slice | **0.91 µs/frame** |
| 50-File Multi-Tab Open (Lazy vs Eager) | **0.31 ms** vs `16.11 ms` (**51.3× faster**) |

---

## Quick start

Requires Rust `1.95+` (Edition 2024) on Windows:

```powershell
# Launch the native desktop app
cargo run -p textcraft

# Run the headless CLI & MCP server
cargo run -p textcraft-cli -- --help

# Run full verification (audit + fmt + clippy -D warnings + workspace tests)
cargo xtask ci

# Run release-mode large-file benchmarks & bilingual headless UI screenshot QA
cargo xtask bench
cargo xtask screenshot
```

---

## For agents (CLI and MCP)

TextCraft separates its pure-Rust headless engine from the GUI so scripts and AI agents use the exact same editing, search, transform, diff, and PDF export pipeline:

```powershell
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

# Windows Explorer HKCU context menu (no admin required)
textcraft-cli register-shell
textcraft-cli shell-status
textcraft-cli unregister-shell

# Path-confined stdio MCP server (14 tools)
textcraft-cli mcp --automation-read-root ./docs --automation-write-root ./out
```

---

## Architecture

- `crates/buffer` — Rope-backed text buffer, line endings, undo tree, folding, and multi-cursor editing
- `crates/encoding` — Encoding auto-detection, 17-encoding conversion, binary sniffer, and atomic I/O
- `crates/search` — Linear-time regex/literal/streaming search, parallel directory search, and side-by-side diff
- `crates/syntax` — Pure-Rust syntax highlighting (`syntect` + `.log` severity lexer) mapped to `craft-theme` tokens
- `crates/engine` — Headless multi-tab document engine, command dispatcher, macros, formatters, `craft-pdf` export, and session recovery
- `crates/mcp` — Path-confined JSON-RPC 2.0 MCP server (`craft-mcp-server`)
- `crates/ui-egui` — Native `craft-ui` workbench, adaptive DPI/Hz pipeline, centered Search Studio, unified Notification Center, `craft-update` integration, and headless screenshot QA (`capture_ui`)
- `apps/textcraft` — Native Windows desktop GUI application
- `apps/textcraft-cli` — Headless CLI and MCP server binary
- `xtask` — Formatting, clippy, audit, test, screenshot, benchmark, SVG→ICO icon, and version automation

---

## Downloads

Pre-built **Windows (x64)** releases with `SHA256SUMS.txt` verification and built-in non-blocking `craft-update` self-updates are published on **[GitHub Releases](https://github.com/tzhaos/textcraft/releases)**:

- **Windows x64 Installer**: `textcraft-<version>-windows-x64.msi`
- **Windows x64 Portable**: `textcraft-<version>-windows-x64-portable.zip`
- **Checksums**: `SHA256SUMS.txt`

---

## License and credits

Dual-licensed under **`MIT OR Apache-2.0`**. See [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE), [CHANGELOG.md](CHANGELOG.md), [ROADMAP.md](ROADMAP.md), and [ATTRIBUTION.md](ATTRIBUTION.md).
