use crate::models::{
    DependencyOrderWarning, DependencySource, DependencyStatus, LibraryMod, Loadout, LoadoutEntry,
    ModDependency, ResolvedDependency,
};
use chrono::Utc;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Default)]
pub struct ExtractedModMetadata {
    pub detected_name: Option<String>,
    pub detected_version: Option<String>,
    pub manifest_unique_id: Option<String>,
    pub dependencies: Vec<ModDependency>,
}

#[derive(Debug, Deserialize)]
struct SmapiManifest {
    #[serde(rename = "Name")]
    name: Option<String>,
    #[serde(rename = "Version")]
    version: Option<serde_json::Value>,
    #[serde(rename = "UniqueID")]
    unique_id: Option<String>,
    #[serde(rename = "ContentPackFor")]
    content_pack_for: Option<SmapiDependency>,
    #[serde(rename = "Dependencies", default)]
    dependencies: Vec<SmapiDependency>,
}

#[derive(Debug, Deserialize)]
struct SmapiDependency {
    #[serde(rename = "UniqueID")]
    unique_id: String,
    #[serde(rename = "MinimumVersion")]
    minimum_version: Option<String>,
    #[serde(rename = "IsRequired")]
    is_required: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct ScuttleManifest {
    name: Option<String>,
    version: Option<String>,
    unique_id: Option<String>,
    #[serde(default)]
    dependencies: Vec<ScuttleManifestDep>,
}

#[derive(Debug, Deserialize)]
struct ScuttleManifestDep {
    name: String,
    nexus_game_domain: Option<String>,
    nexus_mod_id: Option<u64>,
    external_url: Option<String>,
    unique_id: Option<String>,
    min_version: Option<String>,
    notes: Option<String>,
    #[serde(default)]
    is_optional: bool,
}

/// Inspects extracted archive files for dependency metadata:
/// 1. SMAPI `manifest.json` (Stardew Valley)
/// 2. Generic `scuttle.json` / `dependencies.json`
/// 3. Well-known modding framework footprints (Cyberpunk 2077 CET/RED4ext/redscript/ArchiveXL/TweakXL, SKSE64, F4SE)
pub fn extract_archive_metadata(
    extracted_files: &[(String, PathBuf)],
    game_domain_hint: Option<&str>,
) -> ExtractedModMetadata {
    let mut meta = ExtractedModMetadata::default();

    // 1. Check for SMAPI manifest.json and generic scuttle.json
    for (rel, disk_path) in extracted_files {
        let lower = rel.to_ascii_lowercase();
        let file_name = lower.rsplit('/').next().unwrap_or(&lower);

        if file_name == "manifest.json" {
            if let Ok(raw) = fs::read_to_string(disk_path) {
                let cleaned = strip_json_bom_and_comments(&raw);
                if let Ok(smapi) = serde_json::from_str::<SmapiManifest>(&cleaned) {
                    if meta.detected_name.is_none() {
                        meta.detected_name = smapi.name;
                    }
                    if meta.detected_version.is_none() {
                        meta.detected_version = smapi.version.and_then(|v| match v {
                            serde_json::Value::String(s) => Some(s),
                            serde_json::Value::Object(map) => {
                                let maj = map.get("MajorVersion").and_then(|x| x.as_u64())?;
                                let min = map.get("MinorVersion").and_then(|x| x.as_u64()).unwrap_or(0);
                                let pat = map.get("PatchVersion").and_then(|x| x.as_u64()).unwrap_or(0);
                                Some(format!("{maj}.{min}.{pat}"))
                            }
                            _ => None,
                        });
                    }
                    if meta.manifest_unique_id.is_none() {
                        meta.manifest_unique_id = smapi.unique_id.clone();
                    }

                    if let Some(cpf) = smapi.content_pack_for {
                        let dep = smapi_dep_to_model(cpf, true, Some("ContentPackFor".into()));
                        merge_dependencies(&mut meta.dependencies, vec![dep]);
                    }
                    for d in smapi.dependencies {
                        let required = d.is_required.unwrap_or(true);
                        let dep = smapi_dep_to_model(d, required, None);
                        merge_dependencies(&mut meta.dependencies, vec![dep]);
                    }
                }
            }
        } else if file_name == "scuttle.json" || file_name == "dependencies.json" {
            if let Ok(raw) = fs::read_to_string(disk_path) {
                let cleaned = strip_json_bom_and_comments(&raw);
                if let Ok(ml) = serde_json::from_str::<ScuttleManifest>(&cleaned) {
                    if meta.detected_name.is_none() {
                        meta.detected_name = ml.name;
                    }
                    if meta.detected_version.is_none() {
                        meta.detected_version = ml.version;
                    }
                    if meta.manifest_unique_id.is_none() {
                        meta.manifest_unique_id = ml.unique_id;
                    }
                    let deps = ml
                        .dependencies
                        .into_iter()
                        .map(|d| ModDependency {
                            id: uuid::Uuid::new_v4().to_string(),
                            name: d.name,
                            target_library_mod_id: None,
                            nexus_game_domain: d.nexus_game_domain,
                            nexus_mod_id: d.nexus_mod_id,
                            external_url: d.external_url,
                            manifest_unique_id: d.unique_id,
                            min_version: d.min_version,
                            notes: d.notes,
                            is_optional: d.is_optional,
                            source: DependencySource::ArchiveManifest,
                            marked_installed_externally: false,
                        })
                        .collect();
                    merge_dependencies(&mut meta.dependencies, deps);
                }
            }
        }
    }

    // 2. Framework footprint heuristics based on deployed paths
    let lower_paths: Vec<String> = extracted_files
        .iter()
        .map(|(rel, _)| rel.to_ascii_lowercase())
        .collect();

    let domain_lower = game_domain_hint.map(|s| s.to_ascii_lowercase());

    // Cyberpunk 2077 framework detection
    let looks_like_cp77 = domain_lower.as_deref() == Some("cyberpunk2077")
        || lower_paths.iter().any(|p| {
            p.starts_with("r6/")
                || p.starts_with("red4ext/")
                || p.starts_with("archive/pc/mod/")
                || p.contains("cyber_engine_tweaks")
        });

    if looks_like_cp77 {
        let is_cet_itself = lower_paths
            .iter()
            .any(|p| p.ends_with("cyber_engine_tweaks.asi"));
        let is_red4ext_itself = lower_paths.iter().any(|p| p.ends_with("red4ext.dll"));
        let is_redscript_itself = lower_paths.iter().any(|p| p.ends_with("scc.exe"));
        let is_archivexl_itself = lower_paths.iter().any(|p| p.ends_with("archivexl.dll"));
        let is_tweakxl_itself = lower_paths.iter().any(|p| p.ends_with("tweakxl.dll"));

        if !is_cet_itself
            && lower_paths
                .iter()
                .any(|p| p.contains("cyber_engine_tweaks/mods/"))
        {
            merge_dependencies(
                &mut meta.dependencies,
                vec![nexus_framework_dep(
                    "Cyber Engine Tweaks",
                    "cyberpunk2077",
                    107,
                    "Scripting framework for modders and quality of life fixes.",
                )],
            );
        }
        if !is_redscript_itself
            && lower_paths
                .iter()
                .any(|p| p.starts_with("r6/scripts/") && p.ends_with(".reds"))
        {
            merge_dependencies(
                &mut meta.dependencies,
                vec![nexus_framework_dep(
                    "redscript",
                    "cyberpunk2077",
                    1511,
                    "Compiler for Cyberpunk 2077 scripts.",
                )],
            );
        }
        if !is_tweakxl_itself
            && lower_paths
                .iter()
                .any(|p| p.starts_with("r6/tweaks/") && (p.ends_with(".yaml") || p.ends_with(".yml") || p.ends_with(".tweak")))
        {
            merge_dependencies(
                &mut meta.dependencies,
                vec![nexus_framework_dep(
                    "TweakXL",
                    "cyberpunk2077",
                    4197,
                    "Modding tool and framework for TweakDB modifications.",
                )],
            );
        }
        if !is_archivexl_itself
            && lower_paths
                .iter()
                .any(|p| p.starts_with("archive/pc/mod/") && p.ends_with(".xl"))
        {
            merge_dependencies(
                &mut meta.dependencies,
                vec![nexus_framework_dep(
                    "ArchiveXL",
                    "cyberpunk2077",
                    4198,
                    "Resource loader extension for custom Cyberpunk 2077 assets.",
                )],
            );
        }
        if !is_red4ext_itself
            && lower_paths
                .iter()
                .any(|p| p.starts_with("red4ext/plugins/") && p.ends_with(".dll"))
        {
            merge_dependencies(
                &mut meta.dependencies,
                vec![nexus_framework_dep(
                    "RED4ext",
                    "cyberpunk2077",
                    2380,
                    "A script extender for REDengine 4.",
                )],
            );
        }
    }

    // Skyrim SE SKSE plugin detection
    if lower_paths
        .iter()
        .any(|p| (p.starts_with("skse/plugins/") || p.starts_with("data/skse/plugins/")) && p.ends_with(".dll"))
    {
        merge_dependencies(
            &mut meta.dependencies,
            vec![
                ModDependency {
                    id: uuid::Uuid::new_v4().to_string(),
                    name: "SKSE64 (Skyrim Script Extender)".into(),
                    target_library_mod_id: None,
                    nexus_game_domain: Some("skyrimspecialedition".into()),
                    nexus_mod_id: Some(30379),
                    external_url: Some("https://skse.silverlock.org/".into()),
                    manifest_unique_id: None,
                    min_version: None,
                    notes: Some("Detected SKSE plugin DLL under skse/plugins/".into()),
                    is_optional: false,
                    source: DependencySource::ArchiveManifest,
                    marked_installed_externally: false,
                },
                nexus_framework_dep(
                    "Address Library for SKSE Plugins",
                    "skyrimspecialedition",
                    32444,
                    "Commonly required by SKSE64 DLL plugins",
                ),
            ],
        );
    }

    // Fallout 4 F4SE plugin detection
    if lower_paths
        .iter()
        .any(|p| (p.starts_with("f4se/plugins/") || p.starts_with("data/f4se/plugins/")) && p.ends_with(".dll"))
    {
        merge_dependencies(
            &mut meta.dependencies,
            vec![ModDependency {
                id: uuid::Uuid::new_v4().to_string(),
                name: "F4SE (Fallout 4 Script Extender)".into(),
                target_library_mod_id: None,
                nexus_game_domain: Some("fallout4".into()),
                nexus_mod_id: Some(42147),
                external_url: Some("https://f4se.silverlock.org/".into()),
                manifest_unique_id: None,
                min_version: None,
                notes: Some("Detected F4SE plugin DLL under f4se/plugins/".into()),
                is_optional: false,
                source: DependencySource::ArchiveManifest,
                marked_installed_externally: false,
            }],
        );
    }

    meta
}

fn nexus_framework_dep(name: &str, domain: &str, mod_id: u64, note: &str) -> ModDependency {
    ModDependency {
        id: uuid::Uuid::new_v4().to_string(),
        name: name.to_string(),
        target_library_mod_id: None,
        nexus_game_domain: Some(domain.to_string()),
        nexus_mod_id: Some(mod_id),
        external_url: Some(format!("https://www.nexusmods.com/{domain}/mods/{mod_id}")),
        manifest_unique_id: None,
        min_version: None,
        notes: Some(note.to_string()),
        is_optional: false,
        source: DependencySource::ArchiveManifest,
        marked_installed_externally: false,
    }
}

fn smapi_dep_to_model(
    dep: SmapiDependency,
    is_required: bool,
    notes: Option<String>,
) -> ModDependency {
    // Map well-known SMAPI UniqueIDs to their official Nexus Mods IDs when possible.
    let known_nexus: Option<(&str, u64)> = match dep.unique_id.to_ascii_lowercase().as_str() {
        "pathoschild.contentpatcher" => Some(("Content Patcher", 1915)),
        "spacechase0.spacecore" => Some(("SpaceCore", 1348)),
        "spacechase0.genericmodconfigmenu" => Some(("Generic Mod Config Menu", 5098)),
        "spacechase0.jsonassets" => Some(("Json Assets", 1720)),
        "platonymous.toolkit" | "platonymous.pytk" => Some(("PyTK", 1726)),
        "esc.farmtype" | "esca.farmtypemanager" => Some(("Farm Type Manager", 3231)),
        _ => None,
    };

    let (name, nexus_domain, nexus_mod_id, url) = match known_nexus {
        Some((friendly, mid)) => (
            friendly.to_string(),
            Some("stardewvalley".to_string()),
            Some(mid),
            Some(format!("https://www.nexusmods.com/stardewvalley/mods/{mid}")),
        ),
        None => (dep.unique_id.clone(), None, None, None),
    };

    ModDependency {
        id: uuid::Uuid::new_v4().to_string(),
        name,
        target_library_mod_id: None,
        nexus_game_domain: nexus_domain,
        nexus_mod_id,
        external_url: url,
        manifest_unique_id: Some(dep.unique_id),
        min_version: dep.minimum_version,
        notes,
        is_optional: !is_required,
        source: DependencySource::ArchiveManifest,
        marked_installed_externally: false,
    }
}

/// Strips UTF-8 BOM, `//` line comments, and trailing commas common in SMAPI `manifest.json` files.
fn strip_json_bom_and_comments(input: &str) -> String {
    let trimmed = input.trim_start_matches('\u{feff}');
    let mut out = String::with_capacity(trimmed.len());
    let mut in_string = false;
    let mut escape = false;
    let chars: Vec<char> = trimmed.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }

        if c == '"' {
            in_string = true;
            out.push(c);
            i += 1;
            continue;
        }

        // Skip // comments
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }

        // Skip /* */ block comments
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            continue;
        }

        out.push(c);
        i += 1;
    }

    // Remove trailing commas before `}` or `]`
    let out_chars: Vec<char> = out.chars().collect();
    let mut final_str = String::with_capacity(out.len());
    let mut in_str = false;
    let mut esc = false;
    for idx in 0..out_chars.len() {
        let c = out_chars[idx];
        if in_str {
            final_str.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        if c == '"' {
            in_str = true;
            final_str.push(c);
            continue;
        }
        if c == ',' {
            let mut look = idx + 1;
            while look < out_chars.len() && out_chars[look].is_whitespace() {
                look += 1;
            }
            if look < out_chars.len() && (out_chars[look] == '}' || out_chars[look] == ']') {
                continue;
            }
        }
        final_str.push(c);
    }
    final_str
}

/// Deduplicates and merges incoming dependencies into `existing`.
pub fn merge_dependencies(existing: &mut Vec<ModDependency>, incoming: Vec<ModDependency>) {
    for dep in incoming {
        let already = existing.iter().any(|e| {
            if let (Some(ed), Some(em), Some(dd), Some(dm)) = (
                &e.nexus_game_domain,
                e.nexus_mod_id,
                &dep.nexus_game_domain,
                dep.nexus_mod_id,
            ) {
                if ed.eq_ignore_ascii_case(dd) && em == dm {
                    return true;
                }
            }
            if let (Some(eu), Some(du)) = (&e.manifest_unique_id, &dep.manifest_unique_id) {
                if eu.eq_ignore_ascii_case(du) {
                    return true;
                }
            }
            if let (Some(et), Some(dt)) = (&e.target_library_mod_id, &dep.target_library_mod_id) {
                if et == dt {
                    return true;
                }
            }
            e.name.eq_ignore_ascii_case(&dep.name)
        });
        if !already {
            existing.push(dep);
        }
    }
}

/// Checks whether `candidate` library mod satisfies `dep`.
pub fn library_mod_matches_dependency(candidate: &LibraryMod, dep: &ModDependency) -> bool {
    if let Some(target_id) = &dep.target_library_mod_id {
        if &candidate.id == target_id {
            return true;
        }
    }

    if let (Some(dep_dom), Some(dep_mid), Some(nx)) = (
        &dep.nexus_game_domain,
        dep.nexus_mod_id,
        &candidate.nexus_info,
    ) {
        if nx.game_domain.eq_ignore_ascii_case(dep_dom) && nx.mod_id == dep_mid {
            return true;
        }
    }

    if let (Some(dep_uid), Some(cand_uid)) = (&dep.manifest_unique_id, &candidate.manifest_unique_id)
    {
        if dep_uid.eq_ignore_ascii_case(cand_uid) {
            return true;
        }
    }

    if candidate.name.eq_ignore_ascii_case(&dep.name) {
        return true;
    }

    // Match Nexus mod ID embedded in local Nexus archive filenames (e.g. `RED4ext-2380-1-25-0.zip`).
    if let Some(mid) = dep.nexus_mod_id {
        let mid_str = mid.to_string();
        if candidate
            .archive_filename
            .split(['-', '_', '.'])
            .any(|tok| tok == mid_str)
        {
            return true;
        }
    }

    // Match well-known framework footprints inside locally imported archives.
    let lower_files: Vec<String> = candidate
        .files
        .iter()
        .map(|f| f.relative_path.to_ascii_lowercase())
        .collect();
    let dep_norm = normalize_mod_label(&dep.name);

    let footprint_match = match dep.nexus_mod_id {
        Some(107) => lower_files.iter().any(|p| p.ends_with("cyber_engine_tweaks.asi")),
        Some(2380) => lower_files.iter().any(|p| p.ends_with("red4ext.dll")),
        Some(1511) => lower_files.iter().any(|p| p.ends_with("scc.exe")),
        Some(4198) => lower_files.iter().any(|p| p.ends_with("archivexl.dll")),
        Some(4197) => lower_files.iter().any(|p| p.ends_with("tweakxl.dll")),
        Some(30379) => lower_files
            .iter()
            .any(|p| p.ends_with("skse64_loader.exe") || (p.contains("skse64_") && p.ends_with(".dll"))),
        Some(32444) => lower_files
            .iter()
            .any(|p| (p.contains("versionlib-") || p.contains("version-")) && p.ends_with(".bin")),
        Some(42147) => lower_files
            .iter()
            .any(|p| p.ends_with("f4se_loader.exe") || (p.contains("f4se_") && p.ends_with(".dll"))),
        _ => match dep_norm.as_str() {
            "cyber engine tweaks" | "cet" => {
                lower_files.iter().any(|p| p.ends_with("cyber_engine_tweaks.asi"))
            }
            "red4ext" => lower_files.iter().any(|p| p.ends_with("red4ext.dll")),
            "redscript" => lower_files.iter().any(|p| p.ends_with("scc.exe")),
            "archivexl" => lower_files.iter().any(|p| p.ends_with("archivexl.dll")),
            "tweakxl" => lower_files.iter().any(|p| p.ends_with("tweakxl.dll")),
            _ => false,
        },
    };
    if footprint_match {
        return true;
    }

    // Fallback: normalized name / archive filename matching (handles version suffixes like `ArchiveXL 1.16.0`).
    if dep_norm.len() >= 4 {
        let cand_name_norm = normalize_mod_label(&candidate.name);
        let cand_file_norm = normalize_mod_label(&candidate.archive_filename);
        if cand_name_norm == dep_norm
            || cand_name_norm.contains(&dep_norm)
            || cand_file_norm.contains(&dep_norm)
        {
            return true;
        }
    }

    false
}

fn normalize_mod_label(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Evaluates all dependencies for every enabled mod in `loadout`.
pub fn resolve_loadout_dependencies(
    loadout: &Loadout,
    library: &[LibraryMod],
) -> Vec<ResolvedDependency> {
    let lib_map: HashMap<&str, &LibraryMod> =
        library.iter().map(|m| (m.id.as_str(), m)).collect();
    let enabled_ids: HashSet<&str> = loadout
        .entries
        .iter()
        .filter(|e| e.enabled)
        .map(|e| e.mod_id.as_str())
        .collect();

    let mut results = Vec::new();

    for entry in loadout.entries_highest_first() {
        if !entry.enabled {
            continue;
        }
        let Some(mod_rec) = lib_map.get(entry.mod_id.as_str()) else {
            continue;
        };

        for dep in &mod_rec.dependencies {
            let status = if dep.marked_installed_externally {
                DependencyStatus::SatisfiedExternally
            } else if let Some(provider) = library
                .iter()
                .filter(|c| c.id != mod_rec.id && enabled_ids.contains(c.id.as_str()))
                .find(|c| library_mod_matches_dependency(c, dep))
            {
                DependencyStatus::Satisfied {
                    provider_mod_id: provider.id.clone(),
                    provider_name: provider.name.clone(),
                }
            } else if let Some(lib_provider) = library
                .iter()
                .filter(|c| c.id != mod_rec.id)
                .find(|c| library_mod_matches_dependency(c, dep))
            {
                DependencyStatus::InLibraryNotEnabled {
                    library_mod_id: lib_provider.id.clone(),
                    library_mod_name: lib_provider.name.clone(),
                }
            } else if let (Some(domain), Some(mid)) = (&dep.nexus_game_domain, dep.nexus_mod_id) {
                DependencyStatus::MissingNexus {
                    game_domain: domain.clone(),
                    mod_id: mid,
                    url: dep
                        .external_url
                        .clone()
                        .unwrap_or_else(|| format!("https://www.nexusmods.com/{domain}/mods/{mid}")),
                }
            } else {
                DependencyStatus::MissingExternal {
                    url: dep.external_url.clone(),
                }
            };

            results.push(ResolvedDependency {
                dependent_mod_id: mod_rec.id.clone(),
                dependent_mod_name: mod_rec.name.clone(),
                dependency: dep.clone(),
                status,
            });
        }
    }

    results
}

/// Ensures `provider_mod_id` is present and enabled in `loadout`, placing it at a lower
/// priority than `dependent_mod_id` so the dependent mod loads after its requirement.
pub fn enable_or_add_dependency_to_loadout(
    loadout: &mut Loadout,
    dependent_mod_id: Option<&str>,
    provider_mod_id: &str,
) {
    let dep_priority = dependent_mod_id.and_then(|did| {
        loadout
            .entries
            .iter()
            .find(|e| e.mod_id == did)
            .map(|e| e.priority)
    });

    if let Some(existing) = loadout
        .entries
        .iter_mut()
        .find(|e| e.mod_id == provider_mod_id)
    {
        existing.enabled = true;
        if let Some(dp) = dep_priority {
            if existing.priority >= dp {
                existing.priority = dp - 1;
            }
        }
    } else {
        let target_prio = match dep_priority {
            Some(dp) => dp - 1,
            None => loadout.next_priority(),
        };
        loadout.entries.push(LoadoutEntry {
            mod_id: provider_mod_id.to_string(),
            enabled: true,
            priority: target_prio,
            target_subpath_override: None,
        });
    }
    loadout.updated_at = Utc::now();
}

/// Detects enabled mods whose satisfied dependency is configured to load later (higher or equal
/// priority) than the dependent mod itself.
///
/// In Scuttle's synchronizer, lower priority loads first (base/frameworks) and higher priority
/// loads later (overrides/dependents). Therefore a dependency should always have strictly lower
/// priority than the mod that requires it.
pub fn find_dependency_order_warnings(
    loadout: &Loadout,
    library: &[LibraryMod],
) -> Vec<DependencyOrderWarning> {
    let priority_by_mod: HashMap<&str, i32> = loadout
        .entries
        .iter()
        .filter(|e| e.enabled)
        .map(|e| (e.mod_id.as_str(), e.priority))
        .collect();

    let resolved = resolve_loadout_dependencies(loadout, library);
    let mut warnings = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();

    for r in resolved {
        if let DependencyStatus::Satisfied {
            provider_mod_id,
            provider_name,
        } = r.status
        {
            let (Some(&dep_prio), Some(&prov_prio)) = (
                priority_by_mod.get(r.dependent_mod_id.as_str()),
                priority_by_mod.get(provider_mod_id.as_str()),
            ) else {
                continue;
            };

            if prov_prio >= dep_prio
                && seen.insert((r.dependent_mod_id.clone(), provider_mod_id.clone()))
            {
                warnings.push(DependencyOrderWarning {
                    dependent_mod_id: r.dependent_mod_id,
                    dependent_mod_name: r.dependent_mod_name,
                    dependent_priority: dep_prio,
                    dependency_mod_id: provider_mod_id,
                    dependency_mod_name: provider_name,
                    dependency_priority: prov_prio,
                });
            }
        }
    }

    warnings
}

/// Automatically adjusts priorities in `loadout` so every satisfied dependency loads earlier
/// (lower priority) than every enabled mod that depends on it. Safe against cyclic graphs.
/// Returns the number of ordering violations resolved.
pub fn auto_fix_dependency_load_order(loadout: &mut Loadout, library: &[LibraryMod]) -> usize {
    let initial_count = find_dependency_order_warnings(loadout, library).len();
    if initial_count == 0 {
        return 0;
    }

    // Bounded relaxation pass (max N+1 rounds) to prevent infinite loops on mutual/cyclic deps.
    let max_rounds = loadout.entries.len() + 2;
    for _ in 0..max_rounds {
        let warnings = find_dependency_order_warnings(loadout, library);
        if warnings.is_empty() {
            break;
        }
        for w in warnings {
            let cur_dep = loadout
                .entries
                .iter()
                .find(|e| e.mod_id == w.dependent_mod_id)
                .map(|e| e.priority);
            let cur_prov = loadout
                .entries
                .iter()
                .find(|e| e.mod_id == w.dependency_mod_id)
                .map(|e| e.priority);
            if let (Some(dp), Some(pp)) = (cur_dep, cur_prov) {
                if pp >= dp {
                    if let Some(entry) = loadout
                        .entries
                        .iter_mut()
                        .find(|e| e.mod_id == w.dependent_mod_id)
                    {
                        entry.priority = pp + 1;
                    }
                }
            }
        }
    }

    // Normalize priorities back to clean consecutive integers (1..=N) preserving order.
    let mut order: Vec<(String, i32)> = loadout
        .entries
        .iter()
        .map(|e| (e.mod_id.clone(), e.priority))
        .collect();
    order.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    for (idx, (mid, _)) in order.into_iter().enumerate() {
        if let Some(entry) = loadout.entries.iter_mut().find(|e| e.mod_id == mid) {
            entry.priority = (idx as i32) + 1;
        }
    }

    loadout.updated_at = Utc::now();
    let remaining = find_dependency_order_warnings(loadout, library).len();
    initial_count.saturating_sub(remaining)
}
