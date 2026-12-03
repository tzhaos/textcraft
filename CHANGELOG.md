# Changelog

All notable changes to **TextCraft** are documented in this file.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and Semantic Versioning.

## [2.0.3] - 2026-12-04

### Changed & Improved — Shared `craft-updater` Integration, Compact Icon Diff/Toolbar & Default Live Markdown
- **Shared Self-Updater Engine (`craft-updater` via `tzhaos/craft-libs-ext@c25f185`)**:
  - Replaced local `downloader.rs`, `installer.rs`, and updater state machine (~2,800 lines) with the shared `craft-updater` crate while preserving 100% compatibility with TextCraft's NotificationCenter UX, `--finish-update-v2` detached helper, and `UpdatePrefs`.
- **UI Refinements (`app_workspace.rs`, `markdown/mod.rs`, `diff_view.rs`, `status_bar.rs`, `toolbar.rs`, `icons.rs`)**:
  - Switched default Markdown opening mode to seamless `Live` mode (`MarkdownViewMode::Live`).
  - Upgraded the Diff Viewer toolbar to compact Lucide icon buttons (`Side-by-Side`, `Unified`, `Prev`/`Next Hunk`, `Copy Patch`, `Swap`, `Close`) with shortcut tooltips.
  - Flattened right-side Status Bar readouts and refined top toolbar controls with `Markdown`, `Braces`, `ScrollText`, and `ChevronUp` icons.

## [2.0.2] - 2026-12-03

### Changed — Shared Craft Extension Library Extraction (`tzhaos/craft-libs-ext`)
- **Deduplicated Encoding & Syntax Engines (`Cargo.toml`, `crates/*`, `apps/*`)**:
  - Extracted TextCraft's 17-encoding detection/streaming codec (`craft-encoding`, backed by `craft-atomic`, `craft-codepage`, `craft-sniff`, `chardetng`, and `encoding_rs`) and 40+ language syntax/log highlighter (`craft-syntax`, backed by `syntect`) into the shared [`tzhaos/craft-libs-ext`](https://github.com/tzhaos/craft-libs-ext) workspace aligned with `storytold/craft-libs` conventions.
  - Replaced local `crates/encoding` and `crates/syntax` with pinned `tzhaos/craft-libs-ext` dependencies so TextCraft and LoreCraft share one battle-tested foundation with zero duplicated parser or codec logic.

## [2.0.1] - 2026-12-02

### Changed & Fixed — Cleaner Markdown Mode Model, Full Status Localization & Visual Polish
- **2-State Markdown Switcher + Source-Mode Preview Toggle (`toolbar.rs`)**:
  - Streamlined the MenuBar right-side Markdown switcher to `[Source | Live]` (`源码 | 实时`), moving Split Preview into a dedicated contextual toggle button (`Ctrl+Shift+V`) inside Source mode (sharing the exact 24×24 trailing slot with Live mode's Focus toggle for zero layout shift).
- **Status Bar Clarity & Complete Operation Status Localization (`status_bar.rs`, `i18n.rs`, `zh.tsv`)**:
  - Replaced Markdown's arbitrary reading-time estimate (`· 1 min`) with clean `{words} words · {chars} chars` (`{words} 字 · {chars} 字符`) telemetry.
  - Routed all engine and UI operation status notes (`Opened file`, `Saved document`, `Closed diff viewer`, `Diff: +A -D lines`, macro & replace counts, etc.) through live `translate_status_note(...)` localization with 41 new Simplified Chinese catalog entries.
- **Instant Opaque Modals & Refreshed v2.0 Bilingual Screenshots (`export_studio.rs`, `refactor_view.rs`, `docs/images/`)**:
  - Disabled default `egui::Area` fade-in flicker on the Export Studio and Multi-File Refactor overlays so they open crisply opaque on frame 1, and refreshed all 18 EN/ZH README screenshots.

## [2.0.0] - 2026-12-02

### Added — Full FigCraft v2.0 UI Alignment, Rich Markdown Suite, Pure-Rust Git Awareness & Atomic Multi-File Refactor
- **FigCraft Design System UI Overhaul & C2 Split Editor Icon (`palette.rs`, `settings_view/`, `toolbar.rs`, `status_bar.rs`, `notifications.rs`, `live_filter.rs`)**:
  - **C2 Split Editor Monolith App Icon**: designed natively in FigCraft (`docs/design/TextCraft_Icon_Concepts.figcraft`) with a cool-gray editor gutter + pure-white canvas + Deep Indigo active line & caret, exported cleanly to `.svg`, `.ico`, and `.png` assets.
  - **Light & Dark Cool-Slate Design Tokens**: unified Light (`#EEF1F6` stage, `#FFFFFF` surface, `#FAFBFD` gutter, `#2B458F` Deep Indigo) and Dark (`#14161A` obsidian stage, `#1D2028` surface, `#181B21` editor, `#6E94F5` accent) semantic palettes while keeping High Contrast mode independent.
  - **Left-Sidebar Settings Center**: redesigned `Ctrl+,` Settings with a 224px vertical navigation sidebar (embedded search + 3px Indigo active rail), spacious cool-slate right stage with grouped cards & section subtitles, and an integrated Settings footer bar.
  - **Menu Bar & Status Bar Parity**: upgraded Markdown view controls to a labeled `[Source | Split | Live WYSIWYG]` segmented switcher with Focus toggle, balanced the Status Bar with leading semantic micro-pills + left-aligned document telemetry and trailing lightweight pickers, added 3px semantic left accent rails to floating Toasts, and added a 1-click `Errors Only` preset + Indigo `Extract to Tab` button in Live Filter.
  - Added complete 5-page **FigCraft UI Design System & Interactive Prototype** (`docs/design/TextCraft_UI_Prototype.figcraft`) and 6-concept Icon Showcase (`docs/design/TextCraft_Icon_Concepts.figcraft`).
- **Native Pure-Rust Multi-Window & 60–240 Hz Tab Reorder Engine (`multi_window.rs`, `split.rs`)**:
  - True Chrome/Edge/Win11-Notepad in-process multi-window tear-off & magnetic re-attach sharing one `wgpu` device, font atlas, and `Engine` (<16 ms, zero placeholder box), with automatic Root-window promotion when closing the main window, smooth exponential tab slide animations, and right-edge free overscroll spring-back.
- **v1.9 Rich Markdown Extensions (`markdown/mermaid.rs`, `slash_menu.rs`, `export_studio.rs`, `engine/export_html.rs`)**:
  - **Markdown Export Studio**: FigCraft-aligned two-pane split studio with live A4 paper layout preview on the left and configuration panel on the right, supporting both **Pure-Rust PDF 1.7** (`craft-pdf`) and **Zero-CDN Standalone Styled HTML5** with `Antigravity` / `GitHub` / `Academic` presets, auto-TOC, header/footer, and code-wrap toggles.
  - **Pure-Rust Vector Mermaid Flowchart Renderer**: parses `flowchart LR/TD` & `graph` fences and paints crisp layered vector cards, diamond decisions, smooth cubic Bézier connectors, and arrowheads directly on `egui::Painter` with 1-click source editing (zero WebView).
  - **GFM Footnotes (`[^1]`) & Live WYSIWYG Slash `/` Block Menu**: styled superscript footnote references and typing `/` in Live WYSIWYG opens an anchored block insertion menu with keyboard filtering and instant snippet insertion.
- **v2.0 Pure-Rust Git Gutter, Inline Hunk Peek & Ghost Blame (`engine/git.rs`, `git_cache.rs`, `editor_overlays.rs`)**:
  - Zero-subprocess `.git/HEAD` branch resolution surfaced in the Status Bar (`⎇ main (+A -D)`), non-blocking background `HEAD` baseline loading, and revision-cached line-level diff marks (`Added` / `Modified` / `DeletedBefore`).
  - Clicking any colored Git gutter bar opens an **Inline Git Hunk Peek** card showing `HEAD` vs current lines with 1-click undoable **Revert Hunk** and **Copy Original**, plus optional active-line **Ghost Git Blame**.
- **v2.0 Sticky Scroll Scope Headers, Whisper Minimap & Atomic Multi-File Refactor (`editor_overlays.rs`, `engine/refactor.rs`, `refactor_view.rs`)**:
  - **Sticky Scroll Headers**: freezes up to 2 enclosing `impl` / `fn` / `struct` / `class` / `# Heading` scopes at the top of the viewport with click-to-jump.
  - **Whisper Code Minimap**: optional right-edge code overview map (off by default in Pure Minimal Mode) with Git/search highlights, translucent indigo viewport lens, and click/drag scrubbing.
  - **Multi-File Refactor Preview**: `.gitignore`-aware workspace scan with per-file & per-hunk red/green diff checkboxes, `craft-atomic` batch writes, live open-tab refresh, and 1-click byte-exact rollback.

## [1.8.0] - 2026-12-01

### Added — Unified Search-Studio Floating-Sheet UI, Pinning Tabs, Minimal Overhaul, In-App Release Notes & Markdown Ergonomics
- **Unified 12px Rounded Master Sheet & Floating-Island Design System**:
  - Redesigned the workbench shell around a single continuous 12px rounded master sheet wrapped in a unified `#F8F9FC` (light) / elevated slate (dark) chrome ring over a calm matte backdrop, eliminating heavy IDE framing and legacy top/bottom chrome seams.
  - Promoted the **Primary Tab Strip** directly into the top window title bar (always visible even for single files, with native drag space and caption controls), placed a lightweight **30px Menu Bar** directly below the tabs with pure-white floating island mode switchers (`[Focus]`, `[Source | Split | Live]` / `[Source | Live]`, `[Outline]`), integrated the **Status Bar** cleanly inside the rounded bottom footer with micro-pill controls, and upgraded scrollbars to borderless whisper-thin floating pills.
  - Restyled Left/Right/Top/Bottom edge rails as white 12px floating island button capsules on `#F8F9FC` lanes, while docked Explorer / Search / Outline / Bookmarks sidebars extend flush inside the sheet with crisp 1px straight internal boundaries (and vanish completely in Minimal mode).
- **Native Pill Tab Bar with Tab Pinning & Crisp Hover Close (`split.rs`)**:
  - Replaced boxy tab strips with pure-Rust rounded pill tabs featuring **Pin / Unpin Tab** (locked to leading edge with clickable pin icon, protected from `Close Others` / `Close Tabs to the Right`, right-click menu entry) and strictly right-aligned `×` close buttons with rose-tinted hover feedback and dirty-dot hover morph.
- **Minimal Mode Refinement & Hybrid Right-Click Markdown Syntax Toolbox**:
  - Streamlined Minimal mode to 2 Markdown states (`Source | Live`, auto-demoting `Split` to `Live`), hid side rails and the floating toolbar, and simplified the integrated footer to mode switcher + reading metrics + notification bell.
  - Added a unified **Hybrid Right-Click Markdown Syntax Toolbox** (6-icon inline strip + `Heading ▸` + `Insert Block ▸` + standard edit actions) in both `Source` and `Live` modes, with lazy Live-mode block targeting that avoids expanding rendered blocks into raw source until an action is chosen.
  - Changed the default Markdown floating toolbar position to **Left Vertical (`FloatingLeft`)** with automatic left canvas breathing room.
- **In-App Release Notes Preview & Configurable Updater Settings**:
  - Clicking **Release Notes** on update notifications now opens the release notes natively inside a read-only Live WYSIWYG Markdown tab (`Engine::open_virtual_document`) instead of bouncing out to a browser.
  - Added granular update controls in `Settings -> System & Updates` (persisted in `settings.toml`): download concurrency (`1` / `4` / `6` threads), prerelease channel opt-in, and HTTPS-only download mirror prefix with mandatory official SHA-256 verification and automatic direct GitHub fallback.
- **Markdown Bi-Directional Synced Scrolling & Drag-and-Drop Local Image Insertion**:
  - Synchronized scrolling between Source Editor and Split Preview (`top_visible_line` → Preview, Preview block click → Source line).
  - Dragging local PNG/JPEG/WebP/GIF/SVG files onto a Markdown document copies external images into `<doc_dir>/assets/` (with collision avoidance) or links internal images cleanly via relative Markdown image syntax.

## [1.7.0] - 2026-12-01

### Added — Multi-Threaded Resumable Self-Updater, Atomic Windows Installer & GitHub Markdown Parity
- **Multi-Threaded Resumable HTTPS Downloader (`updater/downloader.rs`)**:
  - Probes HTTP Range support (`206 Partial Content`) and splits release packages into **4–6 parallel byte-range streams** (`>= 1 MiB` -> 4 threads, `>= 6 MiB` -> 6 threads) writing directly to disjoint file offsets with zero `unsafe` and zero full-file RAM buffering, with automatic fallback to single-stream resumable download when a server ignores `Range`.
  - Persists chunk checkpoints atomically to `.chunks.json` via `craft-atomic` for instant **Pause / Resume** and resilient per-chunk exponential backoff retries (`500ms -> 15s`) across transient network drops.
  - Surfaces live EWMA download speed (`MB/s`), ETA (`~Ns`), and active thread count inside `NotificationCenter`, enforces mandatory SHA-256 verification with automatic single self-healing re-download on corrupt partial splices, retries Windows AV file locks on finalize, and reuses already-verified local packages instantaneously.
- **Crash-Safe Transactional Windows Installer & Automatic Rollback (`updater/installer.rs`)**:
  - Enables seamless in-app self-updates for open-source **Portable ZIP**, **MSI**, and **Standalone** Windows installations (verified via HTTPS-only GitHub URL confinement + dual SHA-256 checks before staging and inside the helper, while continuing to exclude Cargo dev trees and `winget`/`scoop`/`chocolatey`/`WindowsApps`).
  - Uses a kernel-managed exclusive lock (`parent.lock`, `share_mode(0)`) for exact zero-polling parent exit detection, extracts portable ZIPs in an isolated staging folder with Zip-slip/Zip-bomb/PE `MZ` guards, backs up overwritten files, replaces `textcraft.exe` last with AV-lock retries, and performs automatic rollback (or permanent `recovery-<ts>` preservation) on any failure.
  - Preserves MSI `INSTALLFOLDER` and scope (`perUser`/`perMachine`), automatically retries Windows Installer busy code `1618`, logs full diagnostics to `logs/self-update.log`, and adds a 1-click **View Log** button opening the log directly inside TextCraft on failure.
- **GitHub `README.md` Rendering Parity (`markdown/`)**:
  - Offline pure-Rust **Shields.io badge** parser and two-tone `flat-square` pill renderer (`MdBlockKind::BadgeRow`).
  - Rich **HTML `<table>` layout grid** (`MdBlockKind::HtmlGrid`) rendering 2-column image + formatted caption cards (such as `A tour`) with crisp borders and responsive proportional widths.
  - Complete HTML `<p>` block & mixed inline tag rendering, borderless Markdown images without extraneous frames or italic `alt` captions, exact `Galley`-based per-link click hit-testing (removing cluttered `↗` link chips), and instant `#anchor` heading slug navigation.

### Fixed — UI Polish, Layout Borders & Tooltip Discipline
- **True `f32` Markdown Page Centering**: replaced `i8`-clamped horizontal margins (`124px` cap) in Split Preview and Live WYSIWYG with true `f32` centering (`820px` max reading column) and full `<div align="center">` alignment propagation.
- **TitleBar Button Clipping**: fixed vertical centering and height clamping of TitleBar workbench controls (`[Focus] [Source | Split | Live] [Outline]`) so buttons never clip at the bottom edge.
- **Clean Single-Title Dock Panel Headers & Crisp 1px Module Borders**: removed redundant inner tabs inside docked panels (outer edge rails own panel switching) and unified 1px `palette.border` seam lines across all docked panels, rails, and splitters.
- **Smart Tooltip Suppression**: added a click-dismiss latch in `tooltip.rs` and suppressed hover tooltips on buttons whose drawer, dropdown, or popup is already open (Notification Center bell, Workbench Mode pill, toolbar `H▾`/`Alert▾` menus, and active edge rail buttons).

## [1.6.0] - 2026-11-30

### Added — Visual Studio 4-Edge Docking, Unified Lucide Icons, Antigravity Markdown & Architecture Refactor
- **Visual Studio-Style 4-Edge Tool Window Docking (`dock/`)**:
  - Multi-tab dockable sidebars on **Left / Right / Top / Bottom** workspace edges hosting Explorer, Search, Document Outline, and Bookmarks.
  - Supports **Docked**, **Auto-Hide** (edge rail flyouts without pushing editor content), and **Floating** (draggable & resizable overlay windows), plus drag-to-move across all 4 edges and drag-to-reorder tabs on the same edge.
- **Unified Lucide Vector Iconography (`icons.rs`)**:
  - Replaced legacy hand-drawn UI primitives across the workspace tree, notifications, status bar, split tab bar, menus, and settings with 57 DPI-adaptive 24×24 Lucide SVG icons rasterized via `resvg` + `tiny-skia`.
- **Upgraded Markdown Engine, HTML Support & Default `Antigravity` Visual Style**:
  - Switched parsing to `pulldown-cmark` + `html-escape` with full support for CommonMark, GFM tables/task lists, HTML containers (`<div align>`, `<details>`/`<summary>`, `<table>`, `<ul>`/`<ol>`, `<kbd>`, `<u>`, `<mark>`, `<sup>`, `<sub>`, `<br/>`, HTML5 entities), and 5 semantic Alerts (`NOTE`, `TIP`, `IMPORTANT`, `WARNING`, `CAUTION`).
  - Kept the full multi-style preset architecture (`Antigravity` / `GitHub` / `MinimalProse`) and promoted **`Antigravity`** to the default visual theme: frameless left-bar alerts & blockquotes, borderless-column modern tables, icon-only Copy code cards, frameless centered display math with upgraded Unicode LaTeX formatting (`\frac`, `\sqrt`, `\mathbb`, braced super/subscripts), frameless `<details>` disclosure, centered italic image captions, and persisted Markdown Split Preview ratio (`md_split_ratio_permille`).
  - Added comprehensive Markdown syntax reference showcase in `docs/markdown-showcase.md`.

### Performance & Architecture
- **Clice-Style Derived Render Caching & Async Multi-Format Image Decoding**:
  - Added `MarkdownRenderCache` (`Arc<Galley>` caching for `syntect`-highlighted code blocks and inline text layouts, viewport culling for `O(visible)` scrolling, single-block Live WYSIWYG invalidation fast path, and AST reuse in Document Outline).
  - Moved Markdown image decoding off the UI thread onto a dedicated background worker supporting **PNG, JPEG, WebP, GIF, and SVG** (`image` + `resvg`).
- **Zero-Allocation Steady-State UI Frames & Helix-Grade Fuzzy Matching**:
  - Eliminated per-frame `SettingsSnapshot` / `MenuBar` / `FrameInitCache` allocations and redundant `dock_layout` clones; upgraded Command Palette (`Ctrl+Shift+P`) and Quick Switcher (`Ctrl+P`) to `nucleo-matcher`.
- **Modular Codebase Decomposition & Manifest Cleanup**:
  - Decomposed monolithic UI modules into focused submodules (`app_io.rs`, `app_actions.rs`, `app_workspace.rs`, `settings_view/`, `markdown/`, `dock/`), pruned unused workspace crate dependencies, and ensured zero `clippy -D warnings` diagnostics.

## [1.5.1] - 2026-11-30

### Changed — Editable-Surface Toolbox Scoping & Tab-Bar View Controls
- **Scoped Formatting Toolbox Strictly to Editable Canvas**: removed the top full-width toolbar band above the tab bar; the floating/docked vector-icon toolbox now renders exclusively inside the active editable document surface (below the tab strip in Source/Split/Live modes) and automatically hides on read-only files, Settings, read-only Markdown preview panes, Document Outline, and the Workspace File Tree, with adaptive compact spacing on narrow split panes.
- **Separated Document View Controls & Reading Stats**: relocated `Source | Split | Live`, `Focus Mode`, and `Document Outline` controls cleanly to the right edge of the active tab bar (including Live WYSIWYG mode), moved Markdown word count & reading time into the bottom status bar, and trimmed `Settings -> Toolbar` to the 4 pure editing-toolbox feature groups.

## [1.5.0] - 2026-11-30

### Added — Progressive Three-Tier Architecture, Customizable Vector-Icon Toolbar & Visual Layout Polish
- **Three-Tier Progressive On-Demand Workbench (`Minimal` / `Standard` / `Workspace`)**:
  - **Minimal Mode**: distraction-free single-pane reading, editing, and core tools (`outline = None`, `workspace_tree = None`, collapses split panes).
  - **Standard Mode** (default): full pure-text & Markdown power workbench with Split View, Document Outline, Diff, Live Filter, and Search Studio — `workspace_tree = None` (**0 file-tree RAM/I/O**).
  - **Workspace Mode**: lazily allocates a single-level lazy-expand Folder File Tree (`Option<Box<WorkspaceTreeState>>`, skipping `.git` / `target` / `node_modules`) on the left, with instant filename filter, Open Folder (`File -> Open Folder…`), and Refresh vector header icons. Downgrading back to `Standard` or `Minimal` drops the tree immediately and reclaims memory.
  - Switchable instantaneously from the bottom-left Status Bar mode pill, **View -> Workbench Mode**, **Settings -> Workspace**, or Command Palette.
- **Customizable Floating / Docked Pure-Rust Vector-Icon Toolbar (`toolbar.rs` + `Settings -> Toolbar`)**:
  - Replaces plain-text button clutter with 27 crisp 1.45px pixel-snapped vector icons (icon-only with rich hover tooltips for atomic actions; icon + short label reserved exclusively for the unified `Source | Split | Live` segmented switcher), plus `Hn▾` (H1–H6 + Plain Paragraph) and `Alert▾` (5 AGY semantic callouts) popups.
  - Full live customization persisted in `settings.toml`: **Visibility** (`Markdown Only` / `Always` / `Hidden`), **Position** (`Floating Top` pill / `Docked Top` / `Floating Bottom` pill), **Size** (`Compact` / `Standard` / `Relaxed`), **Icon Color Scheme** (`Monochrome` / `Accent Tinted` / `Semantic Color`), and 6 granular **Feature Group** toggles (`History & Clear Format`, `Headings`, `Inline Formatting`, `Block Insertion`, `View Mode Switcher`, `Focus & Outline Tools`).
  - Adaptive plain-text toolbar strip (`Undo`, `Redo`, `Find`, `Filter`, `Quick Switch`, `Word Wrap`, `Split Right`) when `Always` visibility is enabled on non-Markdown files.

### Changed — Visual & Ergonomic Polish
- **Relocated Read-Only Indicator to Tab Micro-Lock**: removed the visually misplaced bottom-left amber `Read-Only` status-bar tag and replaced it with a subtle 10px pure-Rust vector lock icon right beside the filename on read-only tabs (with `[Read-Only]` in the tab tooltip), giving the bottom-left status bar cleanly to the Workbench Mode switcher.
- **Markdown Code Block Copy Icon**: upgraded the code card `Copy` / `Copied` control with a crisp vector double-sheet / checkmark icon.

## [1.4.0] - 2026-11-30

### Added — MarkCraft Fusion (AGY Visuals + Typora Live WYSIWYG + Zero-Overhead Lazy Loading)
- **On-Demand Lazy MarkCraft Subsystem (`Option<Box<MarkdownWorkbench>>`)**: opening `.txt`, `.log`, `.json`, `.csv`, or code files incurs **zero** Markdown AST, Bold/Italic font, or image-texture allocation and shows zero Markdown toolbar chrome. Opening any `.md` / `.markdown` file lazily activates the Markdown workbench and background-loads OS Bold/Italic fonts, automatically reclaiming caches when all Markdown tabs close.
- **Antigravity (AGY)-Aligned Markdown Rendering**:
  - True OS Bold (`segoeuib.ttf` + `msyhbd.ttc`) & Italic (`segoeuii.ttf`) typography with centered `780px` reading rhythm.
  - 5 GitHub/Antigravity semantic Alert callout cards (`> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]`, `[!CAUTION]`) with left accent bars and vector icons.
  - `syntect` multi-language syntax-highlighted code cards with language title bar and 1-click **Copy / Copied** button.
  - Proportional GFM tables with `:---` / `:---:` / `---:` alignment (eliminating awkward mid-word column wrapping), YAML frontmatter pills, inline & display math (`$...$` / `$$...$$`) Unicode beautification, clickable links (external URLs & relative local files), and bounded 24-texture LRU local PNG image rendering.
- **Typora-Aligned Live WYSIWYG & Authoring Ergonomics**:
  - Clean 3-mode Markdown context bar (**Source** | **Split Preview** | **Live WYSIWYG**) with live word count & reading time and Typora-style **Focus** dimming toggle.
  - **Live WYSIWYG (`Live`)**: renders the document as a single Antigravity-styled canvas where clicking any block seamlessly activates inline source editing (`Esc` / click-outside commits & re-renders).
  - **Interactive Vector Task Checkboxes**: clicking `- [ ]` / `- [x]` directly updates the underlying buffer as a single `Ctrl+Z`-undoable edit.
  - **Markdown-Scoped Formatting Shortcuts & Toolbar Triggers**: `Ctrl+B` (Bold), `Ctrl+I` (Italic), `Ctrl+K` (Link), `Ctrl+Shift+X` (Strikethrough), plus 1-click `H2`, `Task`, `Table`, and `Alert` insertion.

## [1.3.0] - 2026-11-30

### Added — Pure-Text Powerhouse (Zero Heavy IDE Sidebar)
- **Non-Destructive Live Line Filter (`Ctrl+Alt+F`)**: compact top filter bar projecting only matching (or inverted non-matching) lines through the editor's virtual row view with real original line numbers, literal/regex/case/invert toggles, live match counter, and 1-click **Extract to Tab** — without mutating a single byte of the file.
- **Markdown Live Split Preview (`Ctrl+Shift+V`)**: pure-Rust side-by-side Markdown preview rendering headings (`H1`–`H6`), inline bold/code/strikethrough/links, fenced code blocks, blockquotes, task checklists, and GFM tables in live ArtCraft theme tokens.
- **Single-File Document Outline (`Ctrl+Shift+O`)**: lightweight collapsible drawer with instant substring filter for navigating Markdown headings, JSON object keys, TOML/INI sections, `.log` ERROR/FATAL milestones, and Rust/Python/JS/TS/C/Go symbols.
- **Rainbow CSV / TSV Columns**: RFC 4180 quote-aware delimiter parser coloring columns across 7 theme-harmonious WCAG-contrasted hues inside the cached line renderer (enabled automatically for `.csv` / `.tsv`, toggleable via **View -> Rainbow CSV Columns**).
- **Fuzzy Quick Switcher (`Ctrl+P`) & MRU Tab Cycling (`Ctrl+Tab`)**: centered quick switcher spanning MRU open tabs, recent files, and text-friendly sibling files in the active file's folder — eliminating the need for a permanent workspace file tree.
- **Expanded Pure-Text Toolbox (GUI + Command Palette + MCP)**: numeric line sort (`Sort Lines Numerically Asc/Desc`), `Trim Leading Whitespace`, `Join Lines` (`Ctrl+J`), `Number Lines (1. )`, and `Format TOML (Pretty)`.

## [1.2.0] - 2026-11-30

### Performance & Storage Architecture
- **Streaming Chunked File Load & Zero-Allocation Atomic Save**: `stream_decode_file` (`256 KiB` chunks -> `RopeBuilder`, `1,489.5 MiB/s`) and `write_chunks_atomic` (`Rope::chunks()` -> `craft-atomic` `BufWriter`, `1,380.7 MiB/s`) eliminate intermediate whole-file `Vec<u8>`/`String` copies, slashing peak RAM on large files.
- **Four-Layer Crash-Safe Async Storage & Lossless Session 2.0**:
  - Human-readable `settings.toml` (auto-migrating legacy `settings.json`), lightweight `session.json` v2 skeleton, independent streaming `drafts/<id>.draft` raw UTF-8 files (with orphan pruning), and bounded 1,000-file LRU `file_state.json` remembering cursor, bookmarks, and folded lines across sessions.
  - Dedicated background `AsyncPersistenceActor` (write-coalescing thread) reducing 32 MiB dirty-draft UI autosave cost to **`6.6 µs`** via `O(1)` Arc-shared `Rope` cloning, plus `.bak` backup rotation and automatic `.corrupt-<ts>` quarantine + recovery notification.
  - Restores bookmarks, code folding, and search/replace histories across launches, plus optional **Settings -> Files & Saving -> Close Without Prompt (Keep Drafts)**.
- **Block-Indexed Word Wrap, Checkpoint Syntax Convergence & Bounded LRU Galley Cache**:
  - `WrapHeightIndex` (`256`-row block prefix-sum) accelerates Word Wrap scrolling and line jumps to `O(N / 256)` / `O(1)` updates.
  - `SyntaxCache` enforces a strict `2.5 ms/frame` time budget, stores parser checkpoints every `256` lines, and stops re-lexing early via `LineHighlighter::state_equals` state convergence on in-place edits.
  - `LineRenderCache` switches from abrupt full clears to smooth LRU half-eviction (`MAX_LINE_GALLEY_CACHE = 512`).
- **Parallel Multi-Threaded Background Workers (`workers.rs`)**: offloads >2 MiB file opens (with live `MB / MB · %` progress & Cancel), >1 MiB document search (generational lock-free `Rope` scan), >256 KiB Diff computation, and PDF 1.7 export off the UI thread with unified `NotificationCenter` progress cards.

### Added
- **Diff Viewer Merge, Ignore & Patch Upgrades**: added `Ignore Space`, `Ignore Case`, `Use Left` (undoable hunk merge into active document), and `Copy Patch` (standard unified diff to clipboard) directly in the Diff toolbar.

## [1.1.0] - 2026-11-30

### Added
- **Deep Indigo Identity & Curled-Paper Quill Icon**: switched default accent to Deep Indigo (`#2B458F`) with dark-surface luminance tuning, and redesigned the pure-Rust SVG / multi-resolution `.ico` app icon into an optically centered deep-indigo tile featuring a gently curled parchment sheet and goose quill pen writing ink.
- **Adaptive Per-Monitor DPI & Refresh-Rate Engine**: live `eframe::ViewportHooks` monitor DPI & Hz telemetry, physical-pixel snapping (`snap_to_pixel`, hairline strokes, adaptive corner tessellation), refresh-rate-adaptive `wgpu` surface latency, frame-rate-independent kinetic smooth scrolling, and **Settings -> Appearance -> Display & Fluidity**.
- **Centered Movable 5-Tab Search / Replace / Mark / Compare / In-Files Studio**: replaced the top-right corner bar with a centered, draggable, modeless floating studio supporting search/replace history dropdowns, Normal / Extended (`\n`) / Regex mode selector, `Alt+Enter` Select All Matches as Multi-Cursors, Copy Matches, Preserve Case replace, Replace in All Open Tabs, Bookmark / Clear / Extract / Copy / Keep / Delete matching lines, 1-click Compare (vs Disk, Open Tab, Split Panes, or File Picker), and integrated parallel Find in Files.
- **Unified Notification System & Real-Time Update Progress UX**: standalone `NotificationCenter` combining a bottom-right floating Toast stack (max 3 live cards, hover pauses auto-dismiss, determinate/indeterminate Deep Indigo progress bars, inline action buttons) with a status-bar bell Notification Center drawer; rewired `craft-update` to stream live byte-accurate `MB / MB · %` download progress, cancellation (`Stop`), SHA-256 verification status, ready-to-restart cards, and clear error/retry states without modal blocking.

### Changed
- **Button Tooltip Hygiene**: removed redundant hover tooltips from self-descriptive text buttons while keeping tooltips strictly on icon-only buttons, cryptic 2-character symbols (`Aa`/`ab`), and truncated error readouts.
- **ArtCraft-Style README & Windows-Only Release Pipeline**: aligned `README.md` with ArtCraft sibling apps (`docs/images/` visual tour gallery, centered hero, `flat-square` badges) and streamlined `.github/workflows/release.yml` strictly to Windows x64 MSI + Portable ZIP + `SHA256SUMS.txt`.

## [1.0.0] - 2026-11-30

### General Availability
- **Production-Ready Pure-Rust Text & Code Editor**: zero `unsafe` code (`#![forbid(unsafe_code)]`), zero panic/unwrap/expect/allow lints in production paths, complete `xtask ci` (audit + fmt + clippy `-D warnings` + 68 workspace tests), `xtask bench` large-file regression suite, and 14-scenario headless GUI + AccessKit verification across Light, Dark, High-Contrast, English, and Simplified Chinese (`zh`).
- **Complete Feature Set**:
  - Rope-backed editor (`ropey`) with Large File Protection Mode (>16 MiB), zero-copy streaming search (`1,161 MiB/s`), lazy tab hydration (`46.4×` faster multi-file open), single-instance IPC, 17-encoding auto-detection & crash-safe atomic save.
  - Multi-cursor & rectangular column editing, smart multi-line `Tab`/`Shift+Tab` indent/outdent, smart bracket/quote overtype & paired backspace, word-occurrence highlighting, scrollbar overview marks, bookmarks, code folding, relative semantic macros, Find history & Find/Replace in Selection, unsaved-changes close guard, and Open Tabs quick switcher.
  - Multi-directional Split View (drag-to-split + Sync Scroll), built-in Side-by-Side Diff Viewer (`F7`), parallel Find-in-Files with globs, and Fuzzy Command Palette (`Ctrl+Shift+P`).
  - Live Log Tail (`Tail -f`), `.log` severity highlighting, 1-click ERROR/WARN extraction, pure-Rust JSON/XML/Base64/URL/Unicode/Dedupe/Reverse/Column-Align toolbox, and native paginated PDF 1.7 export (`craft-pdf`, Latin + CJK) across GUI, `textcraft-cli`, and the 14-tool path-confined MCP server.
  - ArtCraft Suite Themes (`craft-theme-store`), restrained monochrome default accent, unified edge-aware floating menus, interactive **Settings -> Shortcuts** keymap editor with conflict detection, zero-admin Windows Explorer context menu (`以 TextCraft 编辑`), and official `craft-update` in-app auto-updater.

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
