use crate::models::{DiscoveredGame, GamePreset, GameStoreSource};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Built-in game presets inspired by NexusMods.App's supported titles and top modded PC games.
pub fn builtin_presets() -> Vec<GamePreset> {
    vec![
        GamePreset {
            id: "cyberpunk2077".into(),
            name: "Cyberpunk 2077".into(),
            nexus_domain: "cyberpunk2077".into(),
            steam_app_id: Some(1091500),
            gog_ids: vec!["1423049311".into(), "2093619782".into()],
            epic_app_names: vec!["77f2b98e2cef40c8a7437518bfac20e7".into()],
            default_mod_subpath: "".into(),
            known_root_markers: vec![
                "archive".into(),
                "r6".into(),
                "bin".into(),
                "red4ext".into(),
                "engine".into(),
            ],
        },
        GamePreset {
            id: "stardewvalley".into(),
            name: "Stardew Valley".into(),
            nexus_domain: "stardewvalley".into(),
            steam_app_id: Some(413150),
            gog_ids: vec!["1453375253".into()],
            epic_app_names: vec![],
            default_mod_subpath: "Mods".into(),
            known_root_markers: vec!["Mods".into()],
        },
        GamePreset {
            id: "baldursgate3".into(),
            name: "Baldur's Gate 3".into(),
            nexus_domain: "baldursgate3".into(),
            steam_app_id: Some(1086940),
            gog_ids: vec!["1456460669".into()],
            epic_app_names: vec![],
            default_mod_subpath: "Data".into(),
            known_root_markers: vec!["Data".into(), "bin".into(), "Mods".into()],
        },
        GamePreset {
            id: "skyrimspecialedition".into(),
            name: "Skyrim Special Edition".into(),
            nexus_domain: "skyrimspecialedition".into(),
            steam_app_id: Some(489830),
            gog_ids: vec!["1711230643".into(), "1801825368".into()],
            epic_app_names: vec![],
            default_mod_subpath: "Data".into(),
            known_root_markers: vec![
                "Data".into(),
                "skse".into(),
                "meshes".into(),
                "textures".into(),
            ],
        },
        GamePreset {
            id: "fallout4".into(),
            name: "Fallout 4".into(),
            nexus_domain: "fallout4".into(),
            steam_app_id: Some(377160),
            gog_ids: vec!["1998527297".into()],
            epic_app_names: vec![],
            default_mod_subpath: "Data".into(),
            known_root_markers: vec![
                "Data".into(),
                "f4se".into(),
                "meshes".into(),
                "textures".into(),
            ],
        },
        GamePreset {
            id: "witcher3".into(),
            name: "The Witcher 3: Wild Hunt".into(),
            nexus_domain: "witcher3".into(),
            steam_app_id: Some(292030),
            gog_ids: vec!["1207664643".into(), "1495134320".into()],
            epic_app_names: vec![],
            default_mod_subpath: "mods".into(),
            known_root_markers: vec!["mods".into(), "dlc".into(), "bin".into(), "content".into()],
        },
    ]
}

pub fn find_preset_by_id(id: &str) -> Option<GamePreset> {
    builtin_presets().into_iter().find(|p| p.id == id)
}

/// Returns a reliable vertical cover artwork URL (600x900) for a game using Steam's public CDN.
pub fn steam_poster_url(steam_app_id: u32) -> String {
    format!(
        "https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/{steam_app_id}/library_600x900.jpg"
    )
}

/// Resolves the best available square library icon for a managed game (used in the left rail,
/// titlebar, and Downloads sidebar), matching Steam's own compact square library icons:
/// 1. Local Steam `appcache/librarycache` square icon (`{appid}_icon.jpg` or hashed subfolder icon)
///    encoded as a `data:` URI so WebView2 renders it offline with zero latency.
/// 2. Fallback to the game's poster thumbnail URL (`resolve_game_thumbnail`).
pub fn resolve_game_icon(game: &crate::models::ManagedGame) -> Option<String> {
    let app_id = game
        .steam_app_id
        .or_else(|| {
            game.preset_id
                .as_deref()
                .and_then(find_preset_by_id)
                .and_then(|p| p.steam_app_id)
        })
        .or_else(|| {
            game.nexus_domain.as_deref().and_then(|dom| {
                builtin_presets()
                    .into_iter()
                    .find(|p| p.nexus_domain.eq_ignore_ascii_case(dom))
                    .and_then(|p| p.steam_app_id)
            })
        })
        .or_else(|| {
            let lower_name = game.name.to_ascii_lowercase();
            builtin_presets()
                .into_iter()
                .find(|p| {
                    let pn = p.name.to_ascii_lowercase();
                    lower_name.contains(&pn) || pn.contains(&lower_name)
                })
                .and_then(|p| p.steam_app_id)
        });

    if let Some(id) = app_id {
        if let Some(steam_root) = locate_steam_root() {
            if let Some(data_uri) = load_steam_local_icon_data_uri(&steam_root, id) {
                return Some(data_uri);
            }
        }
    }

    resolve_game_thumbnail(game)
}

/// Reads Steam's local square library icon from `<steam_root>/appcache/librarycache/`
/// (supports both classic `{appid}_icon.jpg` and Steam's hashed `{appid}/<hash>.jpg` layout)
/// and returns a `data:image/...;base64,...` URI.
pub fn load_steam_local_icon_data_uri(steam_root: &Path, app_id: u32) -> Option<String> {
    let cache_dir = steam_root.join("appcache").join("librarycache");
    if !cache_dir.is_dir() {
        return None;
    }

    // 1. Classic flat layout: `{appid}_icon.jpg` (or `.png`)
    for ext in ["jpg", "png", "ico"] {
        let flat = cache_dir.join(format!("{app_id}_icon.{ext}"));
        if flat.is_file() {
            if let Some(uri) = file_to_image_data_uri(&flat) {
                return Some(uri);
            }
        }
    }

    // 2. Modern Steam subfolder layout: `librarycache/{appid}/<40-char-hex-hash>.jpg`
    // Steam puts `header.jpg`, `library_600x900.jpg`, `library_hero.jpg`, `logo.png`,
    // and the square client icon named as a 40-char SHA1 hex digest `<hash>.jpg` (small file).
    let app_dir = cache_dir.join(app_id.to_string());
    if app_dir.is_dir() {
        let mut best_hash_icon: Option<(PathBuf, u64)> = None;
        if let Ok(entries) = fs::read_dir(&app_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                let ext = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if ext != "jpg" && ext != "jpeg" && ext != "png" {
                    continue;
                }
                // Direct `icon.jpg` if present
                if stem.eq_ignore_ascii_case("icon") {
                    if let Some(uri) = file_to_image_data_uri(&p) {
                        return Some(uri);
                    }
                }
                // 40-hex-char Steam icon hash filename (not header/hero/logo/library_*)
                let is_hex_hash =
                    stem.len() == 40 && stem.chars().all(|c| c.is_ascii_hexdigit());
                if is_hex_hash {
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(u64::MAX);
                    // Client icons are tiny (typically 1 KB – 64 KB)
                    if size > 0
                        && size < 128 * 1024
                        && best_hash_icon.as_ref().is_none_or(|(_, s)| size < *s)
                    {
                        best_hash_icon = Some((p, size));
                    }
                }
            }
        }
        if let Some((icon_path, _)) = best_hash_icon {
            if let Some(uri) = file_to_image_data_uri(&icon_path) {
                return Some(uri);
            }
        }
    }

    None
}

fn file_to_image_data_uri(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    if bytes.is_empty() || bytes.len() > 512 * 1024 {
        return None;
    }
    let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        "image/x-icon"
    } else {
        "image/jpeg"
    };
    Some(format!("data:{mime};base64,{}", encode_base64(&bytes)))
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Resolves the best available poster/thumbnail URL for a managed game (stored URL -> steam_app_id -> preset match).
pub fn resolve_game_thumbnail(game: &crate::models::ManagedGame) -> Option<String> {
    if let Some(url) = &game.thumbnail_url {
        if !url.trim().is_empty() {
            return Some(url.clone());
        }
    }
    if let Some(app_id) = game.steam_app_id {
        return Some(steam_poster_url(app_id));
    }
    if let Some(pid) = &game.preset_id {
        if let Some(preset) = find_preset_by_id(pid) {
            if let Some(app_id) = preset.steam_app_id {
                return Some(steam_poster_url(app_id));
            }
        }
    }
    if let Some(dom) = &game.nexus_domain {
        if let Some(preset) = builtin_presets()
            .into_iter()
            .find(|p| p.nexus_domain.eq_ignore_ascii_case(dom))
        {
            if let Some(app_id) = preset.steam_app_id {
                return Some(steam_poster_url(app_id));
            }
        }
    }
    // Fallback: match by game name against built-in presets
    let lower_name = game.name.to_ascii_lowercase();
    builtin_presets()
        .into_iter()
        .find(|p| {
            let pn = p.name.to_ascii_lowercase();
            lower_name.contains(&pn) || pn.contains(&lower_name)
        })
        .and_then(|p| p.steam_app_id)
        .map(steam_poster_url)
}

/// Resolves a thumbnail URL for a discovered (not yet added) game.
pub fn resolve_discovered_thumbnail(item: &DiscoveredGame) -> Option<String> {
    if let Some(app_id) = item.app_id.as_deref().and_then(|s| s.parse::<u32>().ok()) {
        if item.store_source == GameStoreSource::Steam {
            return Some(steam_poster_url(app_id));
        }
    }
    item.preset
        .as_ref()
        .and_then(|p| p.steam_app_id)
        .map(steam_poster_url)
}

/// Best-effort online lookup of a Steam AppID by game title via Steam's public Store Search API
/// (no API key required) so even custom / GOG / Epic games get official vertical cover art.
pub async fn lookup_steam_app_id_by_name(game_name: &str) -> Option<u32> {
    let trimmed = game_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let url = reqwest::Url::parse_with_params(
        "https://store.steampowered.com/api/storesearch/",
        &[("term", trimmed), ("l", "english"), ("cc", "US")],
    )
    .ok()?;
    let resp = reqwest::Client::new()
        .get(url)
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: serde_json::Value = resp.json().await.ok()?;
    json.pointer("/items/0/id")
        .and_then(|v| v.as_u64())
        .map(|id| id as u32)
}

/// Attempts to launch a managed game on Windows:
/// 1. Steam URI (`steam://rungameid/<id>`) when Steam AppID is known
/// 2. Largest `.exe` in the game root or `bin/x64/` folder as fallback
pub fn launch_game(game: &crate::models::ManagedGame) -> anyhow::Result<String> {
    let steam_id = game.steam_app_id.or_else(|| {
        game.preset_id
            .as_deref()
            .and_then(find_preset_by_id)
            .and_then(|p| p.steam_app_id)
    });

    #[cfg(windows)]
    {
        if game.store_source == GameStoreSource::Steam {
            if let Some(app_id) = steam_id {
                let uri = format!("steam://rungameid/{app_id}");
                std::process::Command::new("cmd")
                    .args(["/C", "start", "", &uri])
                    .spawn()?;
                return Ok(format!("Launching {} via Steam...", game.name));
            }
        }

        // Search common game executable locations
        let search_dirs = [
            game.root_path.clone(),
            game.root_path.join("bin").join("x64"),
            game.root_path.join("bin"),
        ];
        let mut best_exe: Option<(PathBuf, u64)> = None;
        for dir in search_dirs {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                {
                    let fname = p
                        .file_name()
                        .map(|n| n.to_string_lossy().to_ascii_lowercase())
                        .unwrap_or_default();
                    if fname.contains("unins") || fname.contains("crash") || fname.contains("redist") {
                        continue;
                    }
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    if best_exe.as_ref().is_none_or(|(_, s)| size > *s) {
                        best_exe = Some((p, size));
                    }
                }
            }
        }

        if let Some((exe, _)) = best_exe {
            let parent = exe.parent().unwrap_or(&game.root_path);
            std::process::Command::new(&exe)
                .current_dir(parent)
                .spawn()?;
            return Ok(format!(
                "Launched {}",
                exe.file_name().unwrap_or_default().to_string_lossy()
            ));
        }

        if let Some(app_id) = steam_id {
            let uri = format!("steam://rungameid/{app_id}");
            std::process::Command::new("cmd")
                .args(["/C", "start", "", &uri])
                .spawn()?;
            return Ok(format!("Launching {} via Steam...", game.name));
        }
    }

    anyhow::bail!(
        "Could not locate an executable in {:?}",
        game.root_path
    )
}

/// Scans Steam, GOG Galaxy, and Epic Games installations on Windows.
pub fn discover_games() -> Vec<DiscoveredGame> {
    let presets = builtin_presets();
    let mut found = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    let mut push_unique = |game: DiscoveredGame| {
        if !game.root_path.is_dir() {
            return;
        }
        let canon = game
            .root_path
            .canonicalize()
            .unwrap_or_else(|_| game.root_path.clone())
            .to_string_lossy()
            .to_ascii_lowercase();
        if seen_paths.insert(canon) {
            found.push(game);
        }
    };

    for g in discover_steam_games(&presets) {
        push_unique(g);
    }
    for g in discover_gog_games(&presets) {
        push_unique(g);
    }
    for g in discover_epic_games(&presets) {
        push_unique(g);
    }

    // Sort preset-matched games first, then alphabetically.
    found.sort_by(|a, b| {
        b.preset
            .is_some()
            .cmp(&a.preset.is_some())
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    found
}

fn discover_steam_games(presets: &[GamePreset]) -> Vec<DiscoveredGame> {
    let mut results = Vec::new();
    let Some(steam_root) = locate_steam_root() else {
        return results;
    };

    let library_roots = parse_steam_library_folders(&steam_root);
    for lib_root in library_roots {
        let steamapps = lib_root.join("steamapps");
        let Ok(entries) = fs::read_dir(&steamapps) else {
            continue;
        };

        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().to_string();
            if !file_name.starts_with("appmanifest_") || !file_name.ends_with(".acf") {
                continue;
            }
            let Ok(content) = fs::read_to_string(entry.path()) else {
                continue;
            };
            let Some(app_id_str) = extract_vdf_value(&content, "appid") else {
                continue;
            };
            let Some(installdir) = extract_vdf_value(&content, "installdir") else {
                continue;
            };
            let name = extract_vdf_value(&content, "name").unwrap_or_else(|| installdir.clone());

            // Skip Steamworks Common Redistributables and Proton tools
            if app_id_str == "228980" || name.starts_with("Proton ") || name.starts_with("Steam Linux Runtime") {
                continue;
            }

            let install_path = steamapps.join("common").join(&installdir);
            if !install_path.is_dir() {
                continue;
            }

            let app_id_num: Option<u32> = app_id_str.parse().ok();
            let preset = app_id_num
                .and_then(|id| presets.iter().find(|p| p.steam_app_id == Some(id)).cloned());

            results.push(DiscoveredGame {
                name,
                root_path: install_path,
                store_source: GameStoreSource::Steam,
                preset,
                app_id: Some(app_id_str),
            });
        }
    }

    results
}

fn locate_steam_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use winreg::enums::*;
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(key) = hkcu.open_subkey(r"Software\Valve\Steam") {
            if let Ok(path_str) = key.get_value::<String, _>("SteamPath") {
                let p = PathBuf::from(path_str);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        if let Ok(key) = hklm.open_subkey(r"SOFTWARE\WOW6432Node\Valve\Steam") {
            if let Ok(path_str) = key.get_value::<String, _>("InstallPath") {
                let p = PathBuf::from(path_str);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
    }

    let fallback = PathBuf::from(r"C:\Program Files (x86)\Steam");
    if fallback.is_dir() {
        Some(fallback)
    } else {
        None
    }
}

/// Parses Steam's `steamapps/libraryfolders.vdf` for all configured library paths.
pub fn parse_steam_library_folders(steam_root: &Path) -> Vec<PathBuf> {
    let mut libs = vec![steam_root.to_path_buf()];
    let vdf_path = steam_root.join("steamapps").join("libraryfolders.vdf");
    let Ok(content) = fs::read_to_string(&vdf_path) else {
        return libs;
    };

    for line in content.lines() {
        if let Some((k, v)) = parse_vdf_kv_line(line) {
            if k.eq_ignore_ascii_case("path") {
                let unescaped = v.replace("\\\\", "\\");
                let p = PathBuf::from(unescaped);
                if p.is_dir() && !libs.iter().any(|existing| existing == &p) {
                    libs.push(p);
                }
            }
        }
    }
    libs
}

/// Extracts a quoted key-value pair from Valve KeyValues (`.vdf`/`.acf`) text.
pub fn extract_vdf_value(content: &str, target_key: &str) -> Option<String> {
    for line in content.lines() {
        if let Some((k, v)) = parse_vdf_kv_line(line) {
            if k.eq_ignore_ascii_case(target_key) {
                return Some(v);
            }
        }
    }
    None
}

fn parse_vdf_kv_line(line: &str) -> Option<(String, String)> {
    let mut quotes = Vec::new();
    let mut in_quote = false;
    let mut current = String::new();
    let mut chars = line.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '"' {
            if in_quote {
                quotes.push(std::mem::take(&mut current));
                in_quote = false;
            } else {
                in_quote = true;
            }
        } else if in_quote {
            if c == '\\' {
                if let Some(&next) = chars.peek() {
                    if next == '"' || next == '\\' {
                        current.push(chars.next().unwrap());
                        continue;
                    }
                }
            }
            current.push(c);
        }
    }

    if quotes.len() >= 2 {
        Some((quotes[0].clone(), quotes[1].clone()))
    } else {
        None
    }
}

fn discover_gog_games(presets: &[GamePreset]) -> Vec<DiscoveredGame> {
    let mut results = Vec::new();

    #[cfg(windows)]
    {
        use winreg::enums::*;
        use winreg::RegKey;

        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        let paths = [
            r"SOFTWARE\WOW6432Node\GOG.com\Games",
            r"SOFTWARE\GOG.com\Games",
        ];

        for reg_path in paths {
            let Ok(games_key) = hklm.open_subkey(reg_path) else {
                continue;
            };
            for subkey_name in games_key.enum_keys().flatten() {
                let Ok(game_key) = games_key.open_subkey(&subkey_name) else {
                    continue;
                };
                let Ok(path_str) = game_key.get_value::<String, _>("path") else {
                    continue;
                };
                let root_path = PathBuf::from(path_str.trim());
                if !root_path.is_dir() {
                    continue;
                }
                let name = game_key
                    .get_value::<String, _>("gameName")
                    .or_else(|_| game_key.get_value::<String, _>("GAMENAME"))
                    .unwrap_or_else(|_| subkey_name.clone());
                let game_id = game_key
                    .get_value::<String, _>("gameID")
                    .unwrap_or_else(|_| subkey_name.clone());

                let preset = presets
                    .iter()
                    .find(|p| p.gog_ids.iter().any(|id| id == &game_id))
                    .cloned();

                results.push(DiscoveredGame {
                    name,
                    root_path,
                    store_source: GameStoreSource::Gog,
                    preset,
                    app_id: Some(game_id),
                });
            }
        }
    }

    #[cfg(not(windows))]
    let _ = presets;

    results
}

fn discover_epic_games(presets: &[GamePreset]) -> Vec<DiscoveredGame> {
    let mut results = Vec::new();
    let manifests_dir = PathBuf::from(r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests");
    let Ok(entries) = fs::read_dir(&manifests_dir) else {
        return results;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("item") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(install_loc) = val.get("InstallLocation").and_then(|v| v.as_str()) else {
            continue;
        };
        let root_path = PathBuf::from(install_loc);
        if !root_path.is_dir() {
            continue;
        }
        let name = val
            .get("DisplayName")
            .and_then(|v| v.as_str())
            .unwrap_or("Epic Game")
            .to_string();
        let app_name = val
            .get("AppName")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let preset = app_name.as_deref().and_then(|an| {
            presets
                .iter()
                .find(|p| p.epic_app_names.iter().any(|x| x.eq_ignore_ascii_case(an)))
                .cloned()
        });

        results.push(DiscoveredGame {
            name,
            root_path,
            store_source: GameStoreSource::Epic,
            preset,
            app_id: app_name,
        });
    }

    results
}
