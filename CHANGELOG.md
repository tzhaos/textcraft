# Changelog

All notable changes to **TextCraft** are documented in this file.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and Semantic Versioning.

## [0.9.0] - 2026-11-30

### Added
- **Native Pure-Rust PDF 1.7 Export (`craft-pdf`)**: export any document to a paginated A4 PDF with header/page numbers, optional line-number gutter, column wrapping, Standard-14 Courier for Latin/code, and predefined Type0 CJK (`UniGB-UTF16-H`) for Chinese/CJK text — available in **File -> Export as PDF…**, Command Palette, `textcraft-cli export-pdf`, and MCP `document_export_pdf`.
- **Documentation & Performance Baseline**: refreshed `README.md` with release benchmark metrics, installation links, CLI/MCP reference, and complete `CHANGELOG.md` + `ROADMAP.md`.

## [0.8.0] - 2026-11-30

### Added
- **Live Log Tail (`Tail -f`) & Log-Level Extraction**: toggleable `View -> Follow Tail (Live Log)` with clickable `TAIL` status chip, 400ms live reload + smooth scroll-to-bottom on disk appends, plus 1-click **Extract Log Errors (`ERROR / FATAL`)** and **Extract Log Warnings & Errors**.
- **Pure-Rust Structured Text & Encoding Toolbox**: XML pretty-print & minify (with balanced-tag validation), RFC 4648 Base64 encode/decode, RFC 3986 URL encode/decode, `\uXXXX` Unicode escape/unescape (including UTF-16 surrogate pairs), Remove Duplicate Lines, and Reverse Line Order — unified across the GUI (`Edit` menus & Command Palette), `textcraft-cli transform`, and MCP `document_transform`.
- **Interactive Custom Keymap Settings (`Settings -> Shortcuts`)**: 6th Settings sidebar category with click-to-record keybinding pills, real-time duplicate conflict badges, per-shortcut and reset-all controls, and `settings.json` persistence.

## [0.7.0] - 2026-11-30

### Added
- **Smart Editing Ergonomics**: atomic multi-line `Tab` / `Shift+Tab` indent & outdent, smart closing-delimiter overtype (`)`, `]`, `}`, `"`, `'`), and paired-delimiter backspace (`(|)`).
- **Word Occurrence Highlighting & Scrollbar Overview Marks**: subtle soft highlight of matching words under the caret/selection and a 5px right-edge overview lane showing search matches, bookmarks, and caret position (both configurable in Settings).
- **Find History & Find/Replace in Selection**: `↑`/`↓` query history recall in Find/Replace plus an inline `Sel` scope toggle to confine matches and Replace All to the active selection.
- **Unsaved Changes Close Guard & Open Tabs Quick Switcher**: clean `Save` / `Don't Save` / `Cancel` modal when closing a dirty tab, and a searchable `▾` Open Tabs dropdown at the far right of the tab bar.

## [0.6.1] - 2026-11-29

### Changed
- **Unified Edge-Aware Floating Menu Engine**: unified top MenuBar, Dropdowns, Status Pickers, and Right-Click Context Menus onto a single 4-direction viewport-aware rounded card system with automatic scrollbar suppression on standard desktop viewports.
- **Restrained Monochrome Visual Polish**: switched default accent to `Monochrome` (charcoal in Light / off-white in Dark) with 6 architectural swatches, neutral soft menu hover, symmetric 32px bottom status bar pills, pixel-aligned monochrome sidebar icons, and rebuilt `NumericStepper` / `SegmentedControl` / `AccentSwatchPicker` Settings controls.
- **Comprehensive 5-Section Settings**: added granular persisted Appearance, Editor, Files & Saving, Workspace, and System & Updates preferences with full Simplified Chinese (`zh`) localization.

## [0.6.0] - 2026-11-29

### Added
- **Official `craft-update` In-App Auto-Updater**: checks `tzhaos/textcraft` GitHub Releases with SHA-256 checksum verification and safe apply-on-exit handoff.
- **Cross-Platform GitHub Release Pipeline**: automated Windows x64/ARM64 MSI & Portable ZIP, macOS Universal DMG, Linux x64/ARM64 tar.gz, and `SHA256SUMS.txt`.
- **Power-User Editing**: `.log` severity syntax lexer, JSON pretty-print/minify with syntax-error caret jump, CJK-aware delimiter column alignment, rectangular column/block selection (`Alt+Shift`), and relative semantic macro recording & playback (`Ctrl+Shift+R` / `Ctrl+Shift+M`).

## [0.5.0] - 2026-11-28

### Added
- **ArtCraft Geometric Stationery Icon**: pure-Rust `512×512` SVG and embedded Windows `.ico` resource (`xtask icon`).
- **Windows Explorer HKCU Context Menu**: zero-admin `以 TextCraft 编辑` integration scoped strictly to 43 text/code/log/config formats, manageable from Settings, Command Palette, or `textcraft-cli`.

## [0.4.0] - 2026-11-28

### Added
- **Multi-Directional Split View** with drag-to-split gestures and synchronized scrolling.
- **Built-in Side-by-Side Diff Viewer** with inline character-level highlights and `F7` hunk navigation.
- **Parallel Background Find-in-Files** with glob include/exclude filters and live streaming results.
- **Log & Line Filtering** (Bookmark All Matches, Filter Lines, Extract Matching Lines) and **Command Palette (`Ctrl+Shift+P`)**.

## [0.3.0] - 2026-11-28

### Added
- **Large File Protection Mode** (>16 MiB configurable threshold), zero-copy streaming search, lazy tab hydration, single-instance pure-Rust IPC, and `xtask bench` regression suite.

## [0.1.0 - 0.2.0] - 2026-11-27

### Added
- Clean-room pure-Rust foundation (`#![forbid(unsafe_code)]`), Rope buffer (`ropey`), 17-encoding auto-detection & atomic save, linear-time regex search, pure-Rust syntax highlighting (`syntect`), ArtCraft Suite Themes (`craft-ui`, `craft-theme-store`), multi-cursor editing, headless GUI automation (`capture_ui`), CLI, and confined MCP server.
