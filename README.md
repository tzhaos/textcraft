# TextCraft

**A fast, clean-room plain text and code editor built in pure Rust — designed for the ArtCraft ecosystem.**

TextCraft is built to replace the default desktop notepad and rival heavyweight classic text editors on speed, encoding fidelity, large-file handling and keyboard/AI ergonomics, while sharing ArtCraft's native `egui` + `craft-ui` + Suite Themes design system.

## Highlights

- **100% Pure Rust**: native `eframe` + `wgpu` rendering (zero Electron, zero WebView, zero JavaScript).
- **ArtCraft Design System**: built directly on `storytold/craft-libs` (`craft-ui`, `craft-theme`, `craft-theme-store`) so switching a Suite Theme restyles TextCraft seamlessly alongside WordCraft, PhotoCraft, SolidCraft and the rest of the suite.
- **Built for Large Files & Real-World Encodings**: `ropey` Rope buffer, `chardetng` + `encoding_rs` + `craft-codepage` detection/conversion, `craft-atomic` crash-safe saving.
- **Command-First & AI-Ready**: every UI action runs through the headless Command registry, exposed via `textcraft-cli` and a path-confined MCP server (`textcraft-cli mcp --automation-read-root ... --automation-write-root ...`).

## Workspace Layout

- `crates/buffer` — Rope-backed text buffer, line endings, undo tree and selection primitives
- `crates/encoding` — Character encoding detection, conversion and atomic file I/O
- `crates/search` — Linear-time regex/literal search, directory search and diff engine
- `crates/syntax` — Pure-Rust syntax highlighting mapped to `craft-theme` semantic roles
- `crates/engine` — Headless multi-tab document session, Command registry and settings
- `crates/mcp` — Confined JSON-RPC 2.0 MCP server over `craft-mcp-server`
- `crates/ui-egui` — `craft-ui` shell, virtual-scrolled `EditorView` and workbench panels
- `apps/textcraft` — Native desktop GUI application
- `apps/textcraft-cli` — Headless CLI and MCP server entrypoint
- `xtask` — Workspace formatting, lint, test and compliance checks

## Building

Requires Rust `1.95+` (Edition 2024).

```bash
cargo run -p textcraft
cargo run -p textcraft-cli -- --help
cargo run -p xtask -- check
```

## Licence

Dual-licensed under `MIT OR Apache-2.0`. See [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE) and [ATTRIBUTION.md](ATTRIBUTION.md).
