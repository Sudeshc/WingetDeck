# WingetDeck

A fast, native **Windows 11 GUI** built in **Rust** (`egui` / `eframe`) to visualize, search, install, update, uninstall, and batch-manage `winget` packages.

## Features

- **Visual Overview Dashboard**
  - Clickable KPI cards: Installed Packages, Updates Available, Package Sources, and Operation Queue
  - **Update Health Donut Chart** (Up to date vs. Updates available vs. Unknown version)
  - **Packages by Source Bar Chart** (`winget`, `msstore`, local registry entries)
  - **Top Publishers & Namespaces Chart** (derived from package ID ecosystems)
- **Installed Packages Browser**
  - Instant search, source/update status filter chips, and sortable virtualized table
  - Multi-select checkboxes with contextual batch bar (**Update Selected**, **Uninstall Selected**, **Export Selected JSON**)
- **Updates View**
  - Dedicated view of upgradable packages with `current -> available` version pills
  - One-click **Update All** (`winget upgrade --all`), multi-select **Update Selected**, and `--include-unknown` toggle
- **Discover & Search**
  - Live `winget search` with Quick Explore category tags
  - Cross-referenced already-installed detection + single or multi-select **Install Selected**
- **Package Details Inspector**
  - Slide-over drawer powered by `winget show --id <id> --exact` (Publisher, Description, License, Installer Type, Release Date, clickable Homepage/Publisher URLs, Tags, Copy ID/CLI)
- **JSON Export & Import**
  - Export all installed packages (via `winget export`) or only selected packages (Winget v2.0 JSON schema)
  - Import any Winget JSON file with an interactive preview dialog to install selected items or run `winget import`
- **Live Operation Queue & Console Drawer**
  - Non-blocking background execution (`CREATE_NO_WINDOW` — no flashing terminal windows)
  - Live `\r` / `\n` streaming console output, elapsed timer, **Cancel / Skip** (process-tree termination), and **Run in Terminal** interactive fallback for OEM/UAC installers
  - Automatic refresh after mutations
- **Windows 11 Fluent Styling**
  - Native `Segoe UI Variable` / `Segoe UI` and `Cascadia Mono` / `Consolas` fonts, Dark & Light themes

## Running & Building

```powershell
cd WingetDeck

# Run in debug mode
cargo run

# Build optimized native Windows 11 executable
cargo build --release
```

The standalone release binary is created at `target\release\winget_deck.exe`.

## Running Tests

```powershell
cargo test
```

## License & Copyright

Copyright (c) 2026 Sudesh.

Licensed under the [MIT License](LICENSE).
