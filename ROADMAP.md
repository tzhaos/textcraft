# TextCraft Roadmap

## v0.1 — Fast Notepad Replacement & Core Power Features (Complete)
- [x] Workspace bootstrap aligned with ArtCraft (`craft-libs`, `craft-ui`, `craft-theme`, `AGENTS.md`, `deny.toml`)
- [x] Rope-backed large-file buffer, EOL (`LF` / `CRLF` / `CR`) model, transactional undo/redo & multi-cursor selection primitives
- [x] Full encoding auto-detection (`chardetng`) & 17-encoding conversion (`encoding_rs` + `craft-codepage`) + binary sniffing + atomic save (`craft-atomic`)
- [x] Linear-time literal/extended/regex search & replace + `.gitignore`-aware Find-in-Files (`ignore`) + Diff engine (`similar`)
- [x] Pure-Rust syntax highlighting (`syntect` `default-fancy`) mapped strictly to `craft-theme` semantic tokens (all 12 built-in Suite Themes + `craft-theme-store` live sync)
- [x] Virtual-scrolled `EditorView` (gutter, CJK IME, syntax cache, search & selection overlays, whitespace markers, keyboard-first navigation)
- [x] Multi-tab workbench, atomic crash-recovery session drafts, `notify` external file-change banner, non-blocking native Open/Save dialogs, status bar pickers
- [x] Headless `textcraft-cli` (`stats`, `find`, `grep`, `diff`, `convert`) + path-confined `textcraft-cli mcp` server (12 tools + E2E protocol tests)
- [x] Windows polish: drag-and-drop, non-UTF-8 `args_os`, `TEXTCRAFT_MANAGED_BY` launcher hook, `xtask` compliance guardrails & packaging metadata

## v0.2 — Full Power-User Parity & Web
- [ ] Split view & cloned tab views
- [ ] Interactive multi-cursor & column/block selection editing in `EditorView`
- [ ] Built-in side-by-side Diff view panel (`similar`)
- [ ] Code folding & symbol outline (`tree-sitter`)
- [ ] Macro recording & playback
- [ ] Hex / binary inspector mode
- [ ] `apps/textcraft-web` (WebAssembly)

## Ecosystem Next Steps (Shared Core Reuse)
- **MarkdownCraft**: Dedicated Markdown editor reusing TextCraft's `buffer`, `encoding`, `search` and `EditorView` crates alongside `craft-markdown`, `craft-text`, `craft-flow` and `craft-pdf`.
- **ReaderCraft**: Read-only multi-format reader (TXT, PDF, DOCX, EPUB, Markdown) with responsive phone/tablet/desktop reading layouts and bookshelf management, reusing TextCraft's `encoding`/`search` core alongside `craft-pdf`, `craft-docx`, `craft-epub` and `craft-markdown`.
