use crate::dependencies::{extract_archive_metadata, merge_dependencies};
use crate::models::{normalize_rel_path, LibraryMod, ModDependency, NexusModMeta, StoredModFile};
use crate::store::file_store::FileStore;
use anyhow::{bail, Context, Result};
use chrono::Utc;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;
use walkdir::WalkDir;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    SevenZip,
    Rar,
}

impl ArchiveFormat {
    pub fn detect(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
        match ext.as_str() {
            "zip" | "pak" => Some(ArchiveFormat::Zip),
            "7z" => Some(ArchiveFormat::SevenZip),
            "rar" => Some(ArchiveFormat::Rar),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ImportOptions {
    pub custom_name: Option<String>,
    pub version: Option<String>,
    pub game_domain_hint: Option<String>,
    pub nexus_info: Option<NexusModMeta>,
    /// Optional known root folder markers (e.g., `["archive", "r6", "Data"]`) to guide smart root stripping.
    pub known_root_markers: Vec<String>,
    /// Optional pre-populated dependencies (e.g., fetched from Nexus Mods GraphQL).
    pub extra_dependencies: Vec<ModDependency>,
    /// Whether to strip a single redundant top-level wrapper folder when it isn't a known game root marker.
    pub strip_single_wrapper_dir: bool,
}

/// Imports a `.zip`, `.7z`, or `.rar` archive into the content-addressed `FileStore`
/// and returns a `LibraryMod` descriptor.
pub fn import_archive(
    archive_path: &Path,
    file_store: &FileStore,
    opts: ImportOptions,
) -> Result<LibraryMod> {
    if !archive_path.is_file() {
        bail!("Archive file does not exist: {:?}", archive_path);
    }

    let format = ArchiveFormat::detect(archive_path).ok_or_else(|| {
        anyhow::anyhow!(
            "Unsupported archive format for {:?}. Supported formats: .zip, .7z, .rar",
            archive_path
        )
    })?;

    let (archive_hash, _) = FileStore::hash_file(archive_path)?;
    let archive_filename = archive_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "mod.archive".to_string());

    let temp_dir = TempDir::new().context("Failed to create temp staging dir for extraction")?;
    extract_to_dir(archive_path, format, temp_dir.path())?;

    // Collect all extracted files as normalized relative paths.
    let mut extracted: Vec<(String, PathBuf)> = Vec::new();
    for entry in WalkDir::new(temp_dir.path()).into_iter().filter_map(|e| e.ok()) {
        if entry.file_type().is_file() {
            let rel = entry
                .path()
                .strip_prefix(temp_dir.path())
                .context("Failed to strip temp root")?;
            let rel_str = rel.to_string_lossy();
            if let Some(norm) = normalize_rel_path(&rel_str) {
                // Skip macOS resource fork junk commonly found in mod zips
                if norm.starts_with("__MACOSX/") || norm.ends_with(".DS_Store") {
                    continue;
                }
                extracted.push((norm, entry.path().to_path_buf()));
            }
        }
    }

    if extracted.is_empty() {
        bail!("Archive {:?} contained no extractable files", archive_filename);
    }

    // Smart top-level folder stripping (inspired by NexusMods.App's archive installer heuristics):
    // If all files live inside a single wrapper folder that is NOT one of the game's known root markers
    // (like `Data`, `archive`, `r6`, `Mods`, `bin`), unwrap that folder so mods deploy cleanly.
    if opts.strip_single_wrapper_dir {
        strip_redundant_wrapper(&mut extracted, &opts.known_root_markers);
    }

    // Auto-detect mod metadata & requirements from manifests (SMAPI manifest.json, scuttle.json)
    // and known framework footprints (CET, RED4ext, redscript, ArchiveXL, TweakXL, SKSE64, F4SE).
    let detected = extract_archive_metadata(&extracted, opts.game_domain_hint.as_deref());
    let mut dependencies = detected.dependencies;
    merge_dependencies(&mut dependencies, opts.extra_dependencies);

    let mut stored_files = Vec::with_capacity(extracted.len());
    let mut total_size = 0u64;

    for (rel_path, disk_path) in extracted {
        let (hash, size) = file_store.ingest_file(&disk_path)?;
        total_size += size;
        stored_files.push(StoredModFile {
            relative_path: rel_path,
            hash,
            size,
        });
    }

    stored_files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    let default_name = detected
        .detected_name
        .or_else(|| {
            archive_path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "Unnamed Mod".to_string());

    Ok(LibraryMod {
        id: uuid::Uuid::new_v4().to_string(),
        name: opts.custom_name.unwrap_or(default_name),
        version: opts
            .version
            .or(detected.detected_version)
            .unwrap_or_else(|| "1.0.0".to_string()),
        archive_filename,
        archive_hash,
        total_size,
        files: stored_files,
        nexus_info: opts.nexus_info,
        game_domain_hint: opts.game_domain_hint,
        manifest_unique_id: detected.manifest_unique_id,
        dependencies,
        imported_at: Utc::now(),
    })
}

fn strip_redundant_wrapper(files: &mut Vec<(String, PathBuf)>, known_root_markers: &[String]) {
    let markers_lower: HashSet<String> = known_root_markers
        .iter()
        .map(|m| m.to_ascii_lowercase())
        .collect();

    loop {
        let mut top_dirs: HashSet<String> = HashSet::new();
        let mut all_nested = true;
        for (rel, _) in files.iter() {
            if let Some((first, _rest)) = rel.split_once('/') {
                top_dirs.insert(first.to_string());
            } else {
                all_nested = false;
                break;
            }
        }

        if !all_nested || top_dirs.len() != 1 {
            break;
        }

        let only_dir = top_dirs.into_iter().next().unwrap();
        let lower = only_dir.to_ascii_lowercase();

        // Keep the top-level folder if it matches a known game directory marker
        // or common modding root folder.
        let standard_roots = [
            "data", "mods", "archive", "r6", "bin", "red4ext", "plugins", "content", "scripts",
            "meshes", "textures", "bepinex",
        ];
        if markers_lower.contains(&lower) || standard_roots.contains(&lower.as_str()) {
            break;
        }

        let prefix = format!("{}/", only_dir);
        for (rel, _) in files.iter_mut() {
            if let Some(stripped) = rel.strip_prefix(&prefix) {
                *rel = stripped.to_string();
            }
        }
    }
}

fn extract_to_dir(archive_path: &Path, format: ArchiveFormat, dest: &Path) -> Result<()> {
    match format {
        ArchiveFormat::Zip => extract_zip(archive_path, dest),
        ArchiveFormat::SevenZip => extract_7z(archive_path, dest),
        ArchiveFormat::Rar => extract_rar(archive_path, dest),
    }
}

fn extract_zip(archive_path: &Path, dest: &Path) -> Result<()> {
    let file = File::open(archive_path)
        .with_context(|| format!("Failed to open ZIP archive {:?}", archive_path))?;
    let mut archive = zip::ZipArchive::new(file)
        .with_context(|| format!("Invalid ZIP archive {:?}", archive_path))?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let enclosed = match entry.enclosed_name() {
            Some(p) => p.to_path_buf(),
            None => continue, // Skip unsafe paths
        };
        let out_path = dest.join(enclosed);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&out_path)?;
        io::copy(&mut entry, &mut out)?;
    }
    Ok(())
}

fn extract_7z(archive_path: &Path, dest: &Path) -> Result<()> {
    sevenz_rust2::decompress_file(archive_path, dest)
        .map_err(|e| anyhow::anyhow!("Failed to extract 7z archive {:?}: {}", archive_path, e))
}

/// Extracts `.rar` archives on Windows using available native extractors in order:
/// 1. 7-Zip (`7z.exe` on PATH or standard Program Files install)
/// 2. WinRAR's `UnRAR.exe`
/// 3. Windows 11's built-in `tar.exe` (libarchive/bsdtar supports RAR natively on Win 11 23H2+)
fn extract_rar(archive_path: &Path, dest: &Path) -> Result<()> {
    let mut errors = Vec::new();

    // 1. Try 7z.exe
    let seven_zip_candidates = [
        PathBuf::from("7z.exe"),
        PathBuf::from(r"C:\Program Files\7-Zip\7z.exe"),
        PathBuf::from(r"C:\Program Files (x86)\7-Zip\7z.exe"),
    ];
    for candidate in &seven_zip_candidates {
        if candidate.is_file() || candidate == Path::new("7z.exe") {
            let out_arg = format!("-o{}", dest.display());
            if let Ok(status) = Command::new(candidate)
                .arg("x")
                .arg("-y")
                .arg(archive_path)
                .arg(&out_arg)
                .output()
            {
                if status.status.success() {
                    return Ok(());
                }
                errors.push(format!(
                    "{:?}: {}",
                    candidate,
                    String::from_utf8_lossy(&status.stderr)
                ));
            }
        }
    }

    // 2. Try UnRAR.exe
    let unrar_candidates = [
        PathBuf::from("UnRAR.exe"),
        PathBuf::from(r"C:\Program Files\WinRAR\UnRAR.exe"),
        PathBuf::from(r"C:\Program Files (x86)\WinRAR\UnRAR.exe"),
    ];
    for candidate in &unrar_candidates {
        if candidate.is_file() || candidate == Path::new("UnRAR.exe") {
            let dest_with_slash = format!("{}\\", dest.display());
            if let Ok(status) = Command::new(candidate)
                .arg("x")
                .arg("-y")
                .arg("-o+")
                .arg(archive_path)
                .arg(&dest_with_slash)
                .output()
            {
                if status.status.success() {
                    return Ok(());
                }
                errors.push(format!(
                    "{:?}: {}",
                    candidate,
                    String::from_utf8_lossy(&status.stderr)
                ));
            }
        }
    }

    // 3. Try Windows 11 built-in bsdtar (`tar.exe -xf archive.rar -C dest`)
    if let Ok(output) = Command::new("tar.exe")
        .arg("-xf")
        .arg(archive_path)
        .arg("-C")
        .arg(dest)
        .output()
    {
        if output.status.success() {
            return Ok(());
        }
        errors.push(format!(
            "tar.exe: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    bail!(
        "Could not extract RAR archive {:?}. Install 7-Zip, WinRAR (UnRAR.exe), or use Windows 11 23H2+ built-in tar. Details: {}",
        archive_path,
        errors.join(" | ")
    );
}
