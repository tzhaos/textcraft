# Packaging & ArtCraft Launcher Integration

TextCraft follows ArtCraft's community application conventions (`AppKind::Community` in `storytold/craft-launcher`, alongside SolidCraft and MailCraft).

## Community App Catalog Metadata

| Field | Value |
| --- | --- |
| `id` | `textcraft` |
| `name` | `TextCraft` |
| `tagline` | `Fast plain text and code editor in pure Rust` |
| `bundle` | `io.github.textcraft.textcraft` |
| `color` (sRGB) | `[30, 111, 120]` (`#1E6F78`, Slate Teal) |
| `ink_light` (sRGB) | `[20, 86, 94]` (`#14565E`) |
| `ink_dark` (sRGB) | `[106, 208, 218]` (`#6AD0DA`) |
| `license` | `MIT OR Apache-2.0` |

## Managed Update Hook

When launched or installed by ArtCraft Launcher, set:

```text
TEXTCRAFT_MANAGED_BY=ArtCraft Launcher
```

TextCraft reads `TEXTCRAFT_MANAGED_BY` at startup, displays the managed status in the top chrome, and defers updates to the managing launcher.

## Release Artifacts

- **Windows**: `textcraft-<version>-x86_64-pc-windows-msvc.msi` and portable `.zip` containing `textcraft.exe`, `textcraft-cli.exe`, `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`, and `ATTRIBUTION.md`.
- **macOS**: `textcraft-<version>-universal-apple-darwin.dmg` (`TextCraft.app`).
- **Linux**: `textcraft-<version>-x86_64.AppImage` and Flatpak (`io.github.textcraft.textcraft`).
