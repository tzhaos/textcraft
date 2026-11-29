# TextCraft Roadmap

Prioritized by real-world user frequency and pain-point severity across Windows Notepad replacement & Notepad++ communities, while strictly adhering to ArtCraft (`storytold`) pure-Rust standards and Suite Themes.

## v0.1 — Clean-Room Pure-Rust Foundation (Complete)
- [x] Workspace aligned with ArtCraft (`craft-libs`, `craft-ui`, `craft-theme`, `AGENTS.md`, `deny.toml`, `#![forbid(unsafe_code)]`)
- [x] Rope-backed buffer (`ropey`), EOL model (`LF` / `CRLF` / `CR`), transactional undo/redo & multi-cursor selection primitives
- [x] Encoding auto-detection (`chardetng`) & 17-encoding conversion (`encoding_rs` + `craft-codepage`) + binary sniffing + atomic save (`craft-atomic`)
- [x] Linear-time literal/extended/regex search & replace + `.gitignore`-aware Find-in-Files (`ignore`) + Diff engine (`similar`)
- [x] Pure-Rust syntax highlighting (`syntect`) mapped strictly to `craft-theme` semantic tokens & live `craft-theme-store` sync
- [x] Headless `textcraft-cli` & path-confined `textcraft-cli mcp` server (12 tools + E2E stdio tests)

## v0.2-A & v0.2-B — Authentic ArtCraft UI, Closed-Loop QA & Notepad++ Editing Parity (Complete)
- [x] Authentic `craft-ui` workbench (`AppShell` slots, integrated `TitleBar`, `MenuBar`, `TabStrip` with active accent bar, zero-jitter `Bar::trailing` status bar, `TextField` / `ToggleButton` / `IconButton` panels)
- [x] ArtCraft Pro dark default (`craft.pro`), atomic same-frame theme switching, runtime OS monospace + CJK font fallback, authentic I-beam / arrow cursors
- [x] Headless GUI automation driver (`UiDriver`), offscreen PNG screenshotter, AccessKit violation auditor, structured diagnostics log & `xtask screenshot`
- [x] Multi-cursor atomic transactions (`Alt+Click`, `Ctrl+Alt+Up/Down`, `Alt+J`, `Ctrl+Shift+L`)
- [x] Notepad++ line operations (`Ctrl+D`, `Alt+Up/Down`, `Ctrl+Shift+K`, `Ctrl+/`, case conversion, sort, trim trailing whitespace, remove empty lines)
- [x] Bracket matching, gutter bookmarks (`Ctrl+F2` / `F2`), vector-chevron code folding, Word Wrap, and MRU Recent Files persistence

---

## P0 (v0.3 — Stage A) — Extreme Performance, Huge Files & Instant Open (Complete)
> *Core daily-driver promise: instant launch, multi-hundred-MB files without freezing, and effortless multi-file opening.*
- [x] **Large File Protection Mode** (auto-activated above 16 MiB): skips full-file syntax/fold scans, caps single-line viewport slicing (protects against multi-MB minified JSON/CSV lines), displays `Large File` status badge
- [x] **Zero-Copy Streaming Search**: search directly over Rope slices/lines without cloning the entire buffer into a `String`, capped UI highlight budget with live truncation indicator
- [x] **Lazy Tab Hydration**: opening many files or restoring large sessions loads only the active tab immediately and hydrates background tabs on demand
- [x] **Single-Instance IPC (Safe Pure-Rust)**: double-clicking files in Explorer routes paths into the running window in milliseconds and focuses it instead of spawning duplicate processes
- [x] **Performance Regression Suite (`xtask bench`)**: reproducible benchmarks for 32 MiB+ load, random line access, streaming search, and minified-line safety

## P1 (v0.4 — Stage B) — World-Class Search, Diff, Split View & Ergonomics (Complete)
> *Power-user magnet with zero-friction everyday UX.*
- [x] **Flexible Multi-Directional Split View**: freely split up, down, left, or right with draggable dividers; view either the same file (synchronized live editing at different positions) or different files side-by-side, with optional toggleable Sync Scroll
- [x] **Built-in Side-by-Side & Unified Diff View**: 1-click compare against another tab, file on disk (unsaved changes), or split panes; synchronized scrolling, inline character-level highlights, next/prev hunk jump (`F7`/`Shift+F7`)
- [x] **Multi-Threaded Background Find-in-Files**: non-blocking parallel directory search with glob include/exclude filters (`*.rs, !target/**`) and live streaming results
- [x] **Log & Line Filtering Tools**: Bookmark All Matches, Filter Matching Lines, and Extract Matching Lines to a new tab
- [x] **Command Palette (`Ctrl+Shift+P`)** *(pure-editor focus — zero workspace file tree clutter)*

## P1.5 (v0.5 — Stage C) — Windows Native Integration & ArtCraft Identity (Complete)
> *True drop-in Windows Notepad replacement with zero background tray residency.*
- [x] **ArtCraft 3-Color Geometric Stationery SVG App Icon** (notebook & pencil, `512x512`, `rx=112`, `#0b0b0c` ink + `#efe9dc` paper + `#0E8A8A` TextCraft teal) + pure-Rust Windows `.ico` resource embedding (`xtask icon` + `apps/textcraft/build.rs`)
- [x] **Windows Explorer Context Menu (`以 TextCraft 编辑`) & HKCU Open-With Integration**: zero-admin user-scope (`HKCU`) `SystemFileAssociations` registration scoped strictly to 43 common text/note/log/config/code formats, manageable 1-click from Settings (`Ctrl+,`), Command Palette, or `textcraft-cli register-shell` / `unregister-shell` (no background tray residency by design)

## P2 (v0.6) — Pragmatic Format Helpers & Power Editing (Complete, Desktop)
- [x] `.log` severity highlighting (`ERROR` / `FATAL` / `WARN` / `INFO` / `DEBUG`, timestamps, structured `key=value`, IPv4/metrics, zero-scan Large File support)
- [x] Built-in JSON pretty-print / minify (with syntax-error caret jump) & CJK-aware delimiter column alignment (`=`, `:`, `,`, `Tab`)
- [x] Rectangular column/block selection (`Alt+Shift+Drag`, `Alt+Shift+Click`, `Alt+Shift+Arrows`) + multi-cursor block copy/cut/per-cursor paste
- [x] Relative semantic macro recording & playback (`Ctrl+Shift+R`, `Ctrl+Shift+M`, 5× / play-to-EOF, atomic persistence)
- [ ] WebAssembly preview build (`apps/textcraft-web`)

---

## Crafts Text & Knowledge Ecosystem (Shared Core Reuse)
Deepening across **text reading, authoring, and knowledge/project management** on a shared pure-Rust foundation:
- **TextCraft** *(current)*: High-speed plain text & code editor with large-file protection, multi-directional split panes, diff, and parallel search.
- **MarkCraft**: Dedicated Markdown authoring & live-preview workbench reusing TextCraft's `buffer`, `encoding`, `search`, `split`, and `EditorView` alongside `craft-markdown`, `craft-text`, `craft-flow`, and `craft-pdf`.
- **ReadCraft**: Read-only multi-format reader (TXT, PDF, DOCX, EPUB, Markdown) with responsive phone/tablet/desktop reading layouts and bookshelf management, reusing TextCraft's `encoding`/`search` core alongside `craft-pdf`, `craft-docx`, `craft-epub`, and `craft-markdown`.
- **NoteCraft**: Local-first note-taking, knowledge graph, and project management workspace built atop the shared Crafts text/Markdown/search engine.
