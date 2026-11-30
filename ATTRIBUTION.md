# Attribution

Every third-party crate, grammar, font or asset bundled or referenced by TextCraft is recorded here alongside its provenance and SPDX licence.

## Ecosystem libraries

| Name | Source | Licence | Notes |
| --- | --- | --- | --- |
| `storytold/craft-libs` | https://github.com/storytold/craft-libs | `MIT OR Apache-2.0` | Shared Craft UI, suite themes, settings, atomic I/O, codepages and MCP server framework |
| `storytold/egui` | https://github.com/storytold/egui | `MIT OR Apache-2.0` | Patched egui 0.37 / eframe runtime shared across the Craft App Suite |
| `storytold/winit` | https://github.com/storytold/winit | `Apache-2.0` | Patched winit windowing layer shared across the Craft App Suite |

## Core Rust dependencies

| Name | Source | Licence | Notes |
| --- | --- | --- | --- |
| `ropey` | https://crates.io/crates/ropey | `MIT OR Apache-2.0` | Rope text buffer for large-file editing |
| `chardetng` | https://crates.io/crates/chardetng | `Apache-2.0 OR MIT` | Character encoding auto-detection |
| `encoding_rs` | https://crates.io/crates/encoding_rs | `(Apache-2.0 OR MIT) AND BSD-3-Clause` | WHATWG character encoding conversion |
| `syntect` | https://crates.io/crates/syntect | `MIT` | Pure-Rust (`default-fancy`) syntax highlighting engine |
| `ignore` / `grep-searcher` | https://crates.io/crates/ignore | `Unlicense OR MIT` | Fast directory traversal and streaming search |
| `similar` | https://crates.io/crates/similar | `Apache-2.0` | Text diff engine |
| `notify` | https://crates.io/crates/notify | `CC0-1.0` | Cross-platform filesystem change watcher |

## Iconography

| Name | Source | Licence | Notes |
| --- | --- | --- | --- |
| `Lucide Icons` | https://github.com/lucide-icons/lucide | `ISC` | Unified 24×24 stroke SVG icon paths rasterized via `resvg` + `tiny-skia` in `crates/ui-egui/src/icons.rs` |
