# TextCraft Roadmap

Prioritized by real-world user frequency and pain-point severity across Windows Notepad replacement & Notepad++ communities, while strictly adhering to ArtCraft (`storytold`) pure-Rust standards and Suite Themes.

## v0.1 — Clean-Room Pure-Rust Foundation (Complete)
- [x] Workspace aligned with ArtCraft (`craft-libs`, `craft-ui`, `craft-theme`, `AGENTS.md`, `deny.toml`, `#![forbid(unsafe_code)]`)
- [x] Rope-backed buffer (`ropey`), EOL model (`LF` / `CRLF` / `CR`), transactional undo/redo & multi-cursor selection primitives
- [x] Encoding auto-detection (`chardetng`) & 17-encoding conversion (`encoding_rs` + `craft-codepage`) + binary sniffing + atomic save (`craft-atomic`)
- [x] Linear-time literal/extended/regex search & replace + `.gitignore`-aware Find-in-Files (`ignore`) + Diff engine (`similar`)
- [x] Pure-Rust syntax highlighting (`syntect`) mapped strictly to `craft-theme` semantic tokens & live `craft-theme-store` sync
- [x] Headless `textcraft-cli` & path-confined `textcraft-cli mcp` server

## v0.2 — Authentic ArtCraft UI, Closed-Loop QA & Notepad++ Editing Parity (Complete)
- [x] Authentic `craft-ui` workbench (`AppShell` slots, integrated `TitleBar`, `MenuBar`, `TabStrip`, bottom status bar)
- [x] ArtCraft Pro dark default (`craft.pro`), atomic same-frame theme switching, runtime OS monospace + CJK font fallback
- [x] Headless GUI automation driver (`UiDriver`), offscreen PNG screenshotter, AccessKit violation auditor & `xtask screenshot`
- [x] Multi-cursor atomic transactions, line operations (`Ctrl+D`, `Alt+Up/Down`, `Ctrl+Shift+K`, `Ctrl+/`, sort, trim), bookmarks, code folding, Word Wrap, and MRU Recent Files

## v0.3 — Extreme Performance, Huge Files & Instant Open (Complete)
- [x] **Large File Protection Mode** (configurable 4–128 MiB threshold): skips full-file scans, caps single-line viewport slicing (protects against multi-MB minified lines)
- [x] **Zero-Copy Streaming Search**: searches directly over Rope lines without whole-buffer allocation
- [x] **Lazy Tab Hydration** & **Single-Instance Pure-Rust IPC**
- [x] **Performance Regression Suite (`xtask bench`)**

## v0.4 — World-Class Search, Diff, Split View & Ergonomics (Complete)
- [x] **Flexible Multi-Directional Split View** with drag-to-split gestures & optional Sync Scroll
- [x] **Built-in Side-by-Side Diff View** (vs Disk, vs Tab, vs Split Panes) with `F7` hunk navigation
- [x] **Multi-Threaded Background Find-in-Files** with glob include/exclude filters
- [x] **Log & Line Filtering Tools** & **Fuzzy Command Palette (`Ctrl+Shift+P`)**

## v0.5 — Windows Native Integration & ArtCraft Identity (Complete)
- [x] **ArtCraft Geometric Stationery SVG App Icon** + pure-Rust Windows `.ico` embedding (`xtask icon`)
- [x] **Windows Explorer Context Menu (`以 TextCraft 编辑`)** scoped strictly to 43 text/code/log/config formats under `HKCU` (zero admin)

## v0.6 — Pragmatic Format Helpers, Updater & Design Unification (Complete)
- [x] `.log` severity highlighting, JSON pretty/minify, CJK-aware delimiter alignment, rectangular column selection, relative semantic macros
- [x] Official `craft-update` in-app updater & cross-platform GitHub Release CI (Windows MSI/ZIP, macOS DMG, Linux tar.gz)
- [x] Unified edge-aware floating menu engine, restrained monochrome accent palette, symmetric 32px status bar, and granular 5-section Settings with full Chinese (`zh`) localization

## v0.7 — Smart Editing Ergonomics & Navigation Polish (Complete)
- [x] Multi-line `Tab`/`Shift+Tab` indent/outdent, smart closing-delimiter overtype & paired backspace
- [x] Word-occurrence highlighting & scrollbar overview marks (search matches, bookmarks, caret)
- [x] Find history (`↑`/`↓`) & Find/Replace in Selection (`Sel`)
- [x] Unsaved-changes close confirmation dialog & searchable Open Tabs quick switcher (`▾`)

## v0.8 — Live Log Tail, Structured Text Toolbox & Custom Keymaps (Complete)
- [x] **Live Log Tail (`Tail -f`)** with clickable `TAIL` status chip, auto-reload + scroll-to-bottom, and 1-click ERROR/WARN log extraction
- [x] **Pure-Rust Structured Text & Encoding Toolbox**: XML pretty/minify, Base64, URL encode/decode, `\uXXXX` Unicode escape/unescape, deduplicate lines, reverse lines (UI + CLI + MCP)
- [x] **Interactive Custom Keymap Editor (`Settings -> Shortcuts`)** with click-to-record, conflict detection, and `settings.json` persistence

## v0.9 — Native PDF Export, Performance Hardening & Documentation (Complete)
- [x] **Native Pure-Rust PDF 1.7 Export (`craft-pdf`)**: paginated A4 with headers, line numbers, column wrap, Courier + CJK (`UniGB-UTF16-H`) across GUI, CLI, and MCP
- [x] **`xtask bench` Release Performance Verification** & complete `CHANGELOG.md` / `README.md` / `ROADMAP.md`

## v1.0 — General Availability (Complete)
- [x] Final full-matrix QA (`xtask ci`, `xtask bench`, 14-scenario Light/Dark/High-Contrast/Zh visual & AccessKit audit)
- [x] Local & CI Windows x64 MSI + Portable ZIP release verification & `v1.0.0` GA tag

## v1.1 — Deep Indigo Quill Identity, Adaptive DPI/Hz, Search Studio & Notification Center (Complete)
- [x] Deep Indigo (`#2B458F`) default accent & optically centered curled-paper + goose-quill app icon
- [x] Adaptive per-monitor DPI & 60–240+ Hz fluidity engine with pixel-sharp snapping & kinetic smooth scrolling
- [x] Centered movable modeless 5-tab Search / Replace / Mark / Compare / In-Files Studio
- [x] Unified Notification Center (Toast stack + status-bar bell drawer) & real-time `MB / MB · %` `craft-update` download progress UX
- [x] Button tooltip declutter, bilingual EN/ZH ArtCraft README gallery, and streamlined Windows-only Release CI

## v1.2 — Streaming I/O, Peak Memory Flattening, 4-Layer Async Storage & Parallel Workers (Complete)
- [x] 256 KiB streaming file decode (`RopeBuilder`, `1,489 MiB/s`) & streaming atomic save (`craft-atomic`, `1,380 MiB/s`)
- [x] Four-layer crash-safe storage (`settings.toml`, lightweight `session.json` v2, independent `drafts/*.draft`, 1,000-file LRU `file_state.json`) with background `AsyncPersistenceActor` (`6.6 µs` UI handoff) & `.bak` self-healing
- [x] Lossless Session 2.0 (bookmarks, folds, search/replace history) + optional silent draft-keeping close mode
- [x] `WrapHeightIndex` block prefix-sum for Word Wrap, `2.5 ms`-budgeted checkpoint-converging `SyntaxCache`, and smooth LRU `LineRenderCache`
- [x] Parallel background workers for >2 MiB open, >1 MiB search, >256 KiB Diff, and PDF export + Diff ignore-whitespace/case, hunk merge & unified patch copy

## v1.3 — Pure-Text Powerhouse (Complete)
> **Design Positioning:** TextCraft intentionally stays a razor-sharp pure-text, log, config, and data editor — **no heavy IDE workspace file tree sidebar**. Fast cross-file jumping is served by `Ctrl+P` Quick Switcher (MRU tabs + recent + sibling files) and parallel Find-in-Files.
- [x] **Non-Destructive Live Line Filter (`Ctrl+Alt+F`)**: filter visible lines in-place with literal/regex/invert toggles and real original line numbers without mutating the document, plus 1-click Extract to Tab
- [x] **Markdown Live Split Preview (`Ctrl+Shift+V`)**: pure-Rust side-by-side preview supporting headings, inline formatting, fenced code, blockquotes, checklists, and GFM tables
- [x] **Single-File Document Outline (`Ctrl+Shift+O`)**: collapsible drawer extracting Markdown headings, JSON keys, TOML/INI sections, `.log` errors/fatals, and code symbols
- [x] **Rainbow CSV / TSV Columns**: RFC 4180 quote-aware 7-color theme-harmonious column highlighting automatically applied to `.csv`/`.tsv`
- [x] **Unified Quick Switcher (`Ctrl+P`) & MRU Tab Cycle (`Ctrl+Tab`)**: fuzzy switching across MRU open tabs, recent files, and sibling files in the active folder
- [x] **Expanded Pure-Text Toolbox**: numeric line sort (asc/desc), trim leading whitespace, join lines (`Ctrl+J`), sequential line numbering, and pretty TOML formatting (GUI + Command Palette + MCP)

## v1.4 — MarkCraft Fusion: AGY Visuals, Typora Live WYSIWYG & On-Demand Lazy Loading (Complete)
> **Single-App Zero-Bloat Architecture:** MarkCraft is fused directly into TextCraft as an **on-demand lazy subsystem (`Option<Box<MarkdownWorkbench>>`)**. Opening `.txt`, `.log`, `.json`, `.csv`, or source files allocates **zero** Markdown AST, Bold/Italic font, or PNG texture memory and keeps cold startup instantaneous. Opening a `.md` file lazily activates the full MarkCraft experience and reclaims caches automatically when all Markdown tabs close.
- [x] **Antigravity (AGY) Visual Rendering**: lazy background-loaded true Bold/Italic OS typography, 5 semantic GitHub/AGY Alert cards (`[!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]`, `[!CAUTION]`), `syntect` syntax-highlighted code cards with language header + 1-click Copy, proportional column-aligned GFM tables, inline & display math typography (`$...$` / `$$...$$`), YAML frontmatter pill, clickable external/relative links, and bounded-LRU local PNG image rendering
- [x] **Typora-Style Live WYSIWYG & Formatting**: 3-mode Markdown bar (`Source` | `Split Preview` | `Live WYSIWYG`), click-any-block seamless inline source editing with Focus Mode dimming, interactive vector task checkboxes writing back cleanly (`Ctrl+Z` undoable), live word count & reading time, and Markdown-scoped shortcuts (`Ctrl+B`, `Ctrl+I`, `Ctrl+K`, `Ctrl+Shift+X`) plus 1-click Task/Table/Alert triggers

## v1.5 — Three-Tier On-Demand Architecture, Customizable Vector Toolbar & Visual Polish (Complete)
> **Progressive Capability Scheduling:** Every subsystem is strictly lazily allocated and automatically reclaimed on downgrade (`Minimal` → single-pane 0-drawer; `Standard` → Split/Outline/Diff with 0 file-tree RAM; `Workspace` → lazy single-level Folder File Tree).
- [x] **Three-Tier Workbench Mode (`Minimal` / `Standard` / `Workspace`)**: instant switching via bottom-left status-bar pill, `View -> Workbench Mode`, `Settings -> Workspace`, or Command Palette, with automatic memory reclamation on downgrade
- [x] **Lazy Single-Level Workspace File Tree**: reads immediate children on expand only, skips `.git` / `target` / `node_modules`, supports live filename filtering and `File -> Open Folder…`
- [x] **Customizable 27-Icon Pure-Rust Vector Toolbar (`Settings -> Toolbar`)**: floating top/bottom pill or docked strip, 3 sizes, 3 color schemes (`Monochrome` / `Accent Tinted` / `Semantic Color`), `Hn▾` & `Alert▾` popups, and 6 granular feature-group toggles
- [x] **Read-Only Tab Micro-Lock**: removed the bottom-left status-bar Read-Only chip in favor of a subtle 10px vector lock icon directly on read-only tabs

## v1.6 — Visual Studio 4-Edge Docking, Lucide Icons & Antigravity Markdown (Complete)
- [x] **4-Edge Visual Studio Dock System (`dock/`)**: Docked, Auto-Hide flyout, and Floating panels on Left/Right/Top/Bottom edges with drag-to-move & reorder
- [x] **Unified Lucide Vector Iconography (`icons.rs`)**: 57 DPI-adaptive 24×24 SVG icons rasterized via `resvg` + `tiny-skia`
- [x] **`pulldown-cmark` + Clice Derived Render Cache**: `Antigravity` / `GitHub` / `MinimalProse` styles, viewport culling, async PNG/JPEG/WebP/GIF/SVG decoding, and `nucleo-matcher` fuzzy matching

## v1.7 — Multi-Threaded Resumable Updater, Transactional Installer & GitHub Markdown Parity (Complete)
- [x] **Multi-Threaded Resumable HTTPS Downloader**: 4–6 parallel HTTP Range streams, `.chunks.json` Pause/Resume checkpoints, live speed/ETA/threads telemetry, SHA-256 self-healing, and local verified cache reuse
- [x] **Crash-Safe Transactional Windows Installer**: kernel-lock parent exit sync, Zip-slip/PE checks, automatic backup & rollback (plus permanent recovery fallback), MSI `1618` auto-retry, and persistent `self-update.log`
- [x] **GitHub `README.md` Rendering Parity & UI Polish**: offline shields.io badges, HTML `<table>` image/caption grids, true `f32` page centering, borderless images, `#anchor` navigation, crisp 1px module seams, and popup-aware tooltip suppression

## v1.8 — Unified Floating-Sheet UI, Pinning Tabs, Minimal Overhaul, In-App Release Notes & Markdown Ergonomics (Complete)
- [x] **Unified 12px Floating-Sheet Architecture**: top-row Pill Tab Bar (always visible, including single-file) → below-tabs lightweight Menu Bar with pure-white floating island mode controls → flush extended sidebars with white floating rail capsules (zero sidebars in Minimal) → integrated rounded Status Bar footer & borderless whisper-thin floating scrollbars
- [x] **Tab Pinning & Right-Aligned Hover Close**: pin/unpin tabs locked to leading edge, protected from bulk close, with crisp rose-tinted hover close pills
- [x] **Minimal Mode Refinement & Hybrid Right-Click Markdown Toolbox**: 2-mode (`Source | Live`) Minimal workflow, left-vertical default floating toolbar (`FloatingLeft`), and 6-icon + `Heading ▸` + `Insert Block ▸` right-click toolbox in Source & Live modes
- [x] **In-App Release Notes Preview & Configurable Updater**: read-only Live WYSIWYG Release Notes tab, configurable download concurrency (`1`/`4`/`6`), prerelease toggle, and HTTPS mirror prefix with mandatory official SHA-256 + automatic direct fallback
- [x] **Markdown Synced Split Scroll & Drag-and-Drop Images**: Source ↔ Split Preview bi-directional scroll sync and drag-and-drop local image insertion (`<doc_dir>/assets/` auto-copy or relative link)

---

## v1.9 — Markdown Export & Rich Extensions (Complete)
- [x] **Styled Markdown Export Studio (`PDF 1.7` & Zero-CDN Standalone `HTML5`)**: `Antigravity` / `GitHub` / `Academic` typography presets, automatic TOC generation, header/footer & code wrap toggles
- [x] **Native Pure-Rust Vector Mermaid Flowcharts**: renders `flowchart LR/TD` & `graph` blocks natively via `egui::Painter` cubic Béziers & vector shapes with `Edit` source toggle (zero WebView)
- [x] **GFM Footnotes (`[^1]`) & Live WYSIWYG Slash `/` Block Command Menu**: typing `/` summons an anchored block insertion popover for headings, alerts, Mermaid diagrams, display math, tables, code cards, checklists, and footnotes

## v2.0 — Pure-Rust Git Awareness, Sticky Scroll, Whisper Minimap & Atomic Multi-File Refactor (Complete)
- [x] **Pure-Rust Git Gutter Diff, Inline Hunk Peek & Ghost Blame**: zero-subprocess `.git/HEAD` branch chip (`⎇ main (+A -D)`), colored gutter bars, click-to-peek Inline Hunk card with 1-click undoable **Revert Hunk** & **Copy Original**, plus optional active-line ghost Git blame
- [x] **Sticky Scroll Scope Headers & Whisper Minimap**: 2-line frozen structural scope headers with click-to-jump and an optional whisper-thin right-edge code minimap with Git/search highlights and click/drag scrubbing
- [x] **Project-Wide Multi-File Refactor & Atomic Replace Preview**: `.gitignore`-aware workspace scan with per-file & per-hunk red/green diff checkboxes, `craft-atomic` batch write, and 1-click byte-exact rollback

## Next Planned Milestones (v2.1+)
- **v2.1 — Tab Groups & Named Multi-Window Sessions**: Collapsible color pill tab groups in the 36px top tab bar and named multi-window workspace session snapshots.
- **v2.x — Local-First MCP / AI Inline Diff**: Path-confined BYOK / local model inline writing & refactoring suggestions rendered as single-step undoable red/green diffs.

## Crafts Ecosystem (Post-1.5 Shared Core Reuse)
- **ReadCraft**: Read-only multi-format reader (TXT, PDF, DOCX, EPUB, Markdown) reusing TextCraft's `encoding`/`search`/`markdown` core alongside `craft-pdf`.
- **NoteCraft**: Local-first note-taking and knowledge workspace built atop the shared Crafts text/Markdown/search engine.
