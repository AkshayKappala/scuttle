# Scuttle

A minimal, fast Windows desktop mod manager built with **Rust** and **Dioxus 0.7**, clean-room inspired by the architecture of [Nexus-Mods/NexusMods.App](https://github.com/Nexus-Mods/NexusMods.App) (`FileStore`, `DiskState`, `Loadout`, `Synchronizer`, automatic game discovery, and `nxm://` handling).

---

## Highlights

- **Modern Frameless Desktop UI**:
  - Custom frameless titlebar with drag, double-click maximize/restore, window controls, and quick **Preview** / **Deploy Mods** actions.
  - Compact left rail with **Home**, Steam-library-style game icons, **Settings**, and **Downloads**, plus an inline Tabler SVG icon pack and custom rounded dropdowns.
  - Top-right dismissible popup notifications with a Notification Center bell and automatic startup `nxm://` registration check.
- **Automatic Windows Game Discovery**:
  - Auto-detects games from **Steam** (`libraryfolders.vdf` + `appmanifest_*.acf`), **GOG Galaxy** Registry, and **Epic Games** manifests.
  - Displays vertical cover posters (Steam CDN + public Steam Store lookup for non-Steam titles) and local Steam `librarycache` icons.
  - Built-in presets for *Cyberpunk 2077*, *Stardew Valley*, *Baldur's Gate 3*, *Skyrim Special Edition*, *Fallout 4*, and *The Witcher 3*, plus support for adding any custom game folder.
- **Content-Addressed FileStore & Archive Importer**:
  - Deduplicates imported mod files and vanilla backups using `xxh3_64` content hashes (`%LOCALAPPDATA%\Scuttle`).
  - Imports `.zip` (pure Rust `zip`), `.7z` (pure Rust `sevenz-rust2`), and `.rar` (`7z.exe` / `UnRAR.exe` / Windows 11 `tar.exe` fallback) with smart single-wrapper-folder unwrapping.
- **Top-Down Load Order & Drag-and-Drop**:
  - Mods at the top (`#1`) load first (frameworks & dependencies); lower entries load later and win file conflicts.
  - Drag rows directly across the list (or use `▲` / `▼`) with live insertion indicators, case-insensitive Windows conflict resolution, and one-click conflict overrides.
- **Dependency Detection & Health Check**:
  - Auto-detects mod dependencies on import from SMAPI `manifest.json`, `scuttle.json`, and framework footprints (*Cyberpunk 2077* CET/RED4ext/redscript/ArchiveXL/TweakXL, *Skyrim SE* SKSE64/Address Library, *Fallout 4* F4SE), and queries **Nexus Mods v2 GraphQL** (`modRequirements`).
  - Flags missing required mods (with **Enable from library** or **Install via mod page**) and **dependency load-order warnings** when an enabled dependency loads after a mod that requires it — with one-click **Fix Order Automatically**.
  - Includes a **Game Folder Integrity Check** comparing disk state against the captured vanilla baseline and deployed manifest.
- **3-Way Synchronizer & Lossless Vanilla Restore**:
  - Fast vanilla baseline capture (`size + mtime`, lazy hashing) and previewable 3-way `SyncPlan`.
  - Deploys via **NTFS hardlinks** (zero extra disk space, no admin required) with transparent cross-drive **copy fallback**, automatically backing up overwritten vanilla files for one-click **Restore Vanilla**.
- **Downloads Manager & `nxm://` Protocol Integration**:
  - Dedicated **Downloads** view with per-game filtering, collapsible live speed graph, mod name + archive listing, and drag-and-drop / paste `nxm://` support.
  - One-click HKCU `nxm://` protocol registration (no Administrator rights needed) with single-instance handoff that focuses the existing window and opens Downloads automatically.

---

## Project Structure

```text
src/
├── main.rs               # Desktop entrypoint, frameless window & single-instance nxm:// handoff
├── lib.rs                # Library exports
├── models.rs             # Core domain models (ManagedGame, Loadout, DiskState, DependencyOrderWarning, etc.)
├── archive.rs            # .zip / .7z / .rar extraction, wrapper unwrapping & metadata extraction
├── dependencies.rs       # Manifest/framework dependency detection, order checking & auto-fix
├── discovery.rs          # Steam / GOG / Epic scanner, cover art & local Steam icon resolver
├── synchronizer.rs       # 3-way SyncPlan, hardlink/copy deployment, restore vanilla & integrity scan
├── store/                # Content-addressed FileStore (xxh3_64) & atomic JSON persistence
├── nexus/                # Nexus v1 REST + v2 GraphQL client & HKCU nxm:// protocol handler
└── ui/                   # Dioxus 0.7 views (Home/Games, Mods, Load Order, Health Check, Downloads, Settings)
assets/
└── style.css             # Dark charcoal desktop theme
tests/
└── core_tests.rs         # Integration and unit tests
```

---

## Prerequisites (Windows)

- **Rust toolchain** (MSVC target, `edition = "2024"`) and Visual Studio Build Tools (`link.exe`)
- **WebView2 Runtime** (pre-installed on Windows 10/11)
- *(Optional, for live hot-reload)* **Dioxus CLI**:
  ```powershell
  cargo install dioxus-cli --version 0.7.10 --locked
  ```

---

## Building & Running

### Development (Hot Reload)

```powershell
.\dev.ps1
```

Or directly from a Visual Studio Developer PowerShell:

```powershell
dx serve --desktop
```

> **Windows `--hot-patch` note:** If you use experimental Subsecond hot-patching (`.\dev.ps1 -HotPatch`), the script sets a short `CARGO_TARGET_DIR` (`C:\t\ml`) to stay under Windows' 32 KB command-line length limit.

### Standard Cargo Commands

```powershell
# Run in debug mode
cargo run

# Run unit & integration tests
cargo test

# Build release executable
cargo build --release
```

---

## Local Data & Privacy

Scuttle stores all runtime state locally using standard Windows AppData directories (never committed to git):
- `%APPDATA%\Scuttle\config.json` — user preferences, deployment defaults, and optional personal Nexus API key
- `%LOCALAPPDATA%\Scuttle\state.json` — managed games, library metadata, and loadouts
- `%LOCALAPPDATA%\Scuttle\filestore\` — deduplicated `xxh3_64` content blobs
- `%LOCALAPPDATA%\Scuttle\downloads\` — downloaded mod archives
- `%LOCALAPPDATA%\Scuttle\nxm_inbox\` — single-instance `nxm://` handoff queue
