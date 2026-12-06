use chrono::{Duration, Utc};
use scuttle::archive::{import_archive, ImportOptions};
use scuttle::dependencies::{
    auto_fix_dependency_load_order, enable_or_add_dependency_to_loadout,
    find_dependency_order_warnings, resolve_loadout_dependencies,
};
use scuttle::discovery::{
    extract_vdf_value, load_steam_local_icon_data_uri, parse_steam_library_folders,
};
use scuttle::models::{
    AppDatabase, DependencyStatus, GameStoreSource, LibraryMod, Loadout, LoadoutEntry, ManagedGame,
    NexusModMeta, SyncActionKind,
};
use scuttle::nexus::nxm::{drain_nxm_inbox, enqueue_nxm_link, NxmLink};
use scuttle::nexus::{is_remote_version_newer, parse_nexus_mod_url};
use scuttle::store::AppStorage;
use scuttle::synchronizer::{
    apply_sync, capture_disk_state, check_integrity, plan_sync, resolve_loadout_files,
    restore_vanilla,
};
use scuttle::ui::state::{
    format_relative_time, format_speed, replace_existing_nexus_mod, scan_downloads_dir,
};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::{Duration as StdDuration, SystemTime};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;

fn create_test_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let file = File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default();
    for (name, content) in entries {
        zip.start_file(*name, options).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn end_to_end_import_conflicts_sync_integrity_and_restore_vanilla() {
    let temp = TempDir::new().unwrap();
    let app_dir = temp.path().join("app_data");
    let game_dir = temp.path().join("fake_game");
    let archives_dir = temp.path().join("archives");
    fs::create_dir_all(&game_dir).unwrap();
    fs::create_dir_all(&archives_dir).unwrap();

    // Populate fake game with vanilla files
    fs::create_dir_all(game_dir.join("Data/Textures")).unwrap();
    fs::write(game_dir.join("game.exe"), b"VANILLA_EXE_BYTES").unwrap();
    fs::write(
        game_dir.join("Data/Textures/hero.dds"),
        b"VANILLA_HERO_TEXTURE",
    )
    .unwrap();

    let storage = AppStorage::open_at(app_dir).unwrap();

    // Create Mod A (wrapped in a redundant single folder that should be smart-unwrapped)
    let zip_a = archives_dir.join("HD_Hero_A.zip");
    create_test_zip(
        &zip_a,
        &[
            ("HD_Hero_Wrapper/Textures/hero.dds", b"MOD_A_HERO_DDS"),
            ("HD_Hero_Wrapper/Meshes/sword.nif", b"MOD_A_SWORD"),
        ],
    );

    // Create Mod B (uses different casing for hero.dds to test Windows case-insensitive conflict!)
    let zip_b = archives_dir.join("Dark_Hero_B.zip");
    create_test_zip(
        &zip_b,
        &[
            ("Textures/HERO.DDS", b"MOD_B_DARK_HERO_DDS"),
            ("Scripts/extra.pex", b"MOD_B_SCRIPT"),
        ],
    );

    let mod_a = import_archive(
        &zip_a,
        &storage.file_store,
        ImportOptions {
            strip_single_wrapper_dir: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mod_b = import_archive(
        &zip_b,
        &storage.file_store,
        ImportOptions {
            strip_single_wrapper_dir: true,
            ..Default::default()
        },
    )
    .unwrap();

    // Verify smart unwrapping worked on Mod A
    assert!(mod_a
        .files
        .iter()
        .any(|f| f.relative_path == "Textures/hero.dds"));
    assert!(mod_a
        .files
        .iter()
        .any(|f| f.relative_path == "Meshes/sword.nif"));

    let library = vec![mod_a.clone(), mod_b.clone()];

    // Baseline vanilla snapshot
    let vanilla = capture_disk_state(&game_dir, false).unwrap();
    assert_eq!(vanilla.files.len(), 2);

    let mut game = ManagedGame {
        id: "g1".into(),
        name: "Test RPG".into(),
        root_path: game_dir.clone(),
        mod_target_subpath: "Data".into(),
        nexus_domain: Some("testrpg".into()),
        steam_app_id: None,
        thumbnail_url: None,
        store_source: GameStoreSource::Custom,
        preset_id: None,
        active_loadout_id: Some("l1".into()),
        vanilla_snapshot: Some(vanilla),
        applied_state: None,
        created_at: Utc::now(),
    };

    // Loadout: Mod B (priority 2) overrides Mod A (priority 1)
    let mut loadout = Loadout {
        id: "l1".into(),
        game_id: "g1".into(),
        name: "Default".into(),
        entries: vec![
            LoadoutEntry {
                mod_id: mod_a.id.clone(),
                enabled: true,
                priority: 1,
                target_subpath_override: None,
            },
            LoadoutEntry {
                mod_id: mod_b.id.clone(),
                enabled: true,
                priority: 2,
                target_subpath_override: None,
            },
        ],
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };

    // 1. Conflict detection (case-insensitive Windows collision on Data/Textures/hero.dds)
    let (resolved, conflicts) = resolve_loadout_files(&game, &loadout, &library);
    assert_eq!(resolved.len(), 3);
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].winner_mod_id, mod_b.id);
    assert_eq!(conflicts[0].overridden_mods[0].0, mod_a.id);

    // 2. Sync plan dry-run
    let plan = plan_sync(&game, &loadout, &library).unwrap();
    assert_eq!(plan.actions.len(), 3);
    assert!(plan
        .actions
        .iter()
        .any(|a| a.kind == SyncActionKind::OverwriteVanilla));

    // 3. Apply sync (prefer hardlinks, falls back to copy if needed)
    let summary = apply_sync(&mut game, &loadout, &library, &storage.file_store, true).unwrap();
    assert_eq!(summary.deployed_hardlinks + summary.deployed_copies, 3);
    assert_eq!(summary.backed_up_vanilla_files, 1);

    assert_eq!(
        fs::read(game_dir.join("Data/Textures/HERO.DDS")).unwrap(),
        b"MOD_B_DARK_HERO_DDS"
    );
    assert_eq!(
        fs::read(game_dir.join("Data/Meshes/sword.nif")).unwrap(),
        b"MOD_A_SWORD"
    );
    assert_eq!(
        fs::read(game_dir.join("Data/Scripts/extra.pex")).unwrap(),
        b"MOD_B_SCRIPT"
    );

    // 4. Integrity check should be clean immediately after sync
    let clean_report = check_integrity(&game).unwrap();
    assert!(clean_report.is_clean, "Report was not clean: {:?}", clean_report);

    // 5. Drop an unmanaged extra file & verify integrity check flags it
    let junk_path = game_dir.join("unmanaged_reshade.ini");
    fs::write(&junk_path, b"JUNK").unwrap();
    let dirty_report = check_integrity(&game).unwrap();
    assert!(!dirty_report.is_clean);
    assert_eq!(dirty_report.unmanaged_extra, vec!["unmanaged_reshade.ini"]);
    fs::remove_file(&junk_path).unwrap();

    // 6. Swap priority so Mod A wins and re-sync
    loadout.entries[0].priority = 10;
    let summary2 = apply_sync(&mut game, &loadout, &library, &storage.file_store, true).unwrap();
    assert_eq!(summary2.deployed_hardlinks + summary2.deployed_copies, 1);
    assert_eq!(
        fs::read(game_dir.join("Data/Textures/hero.dds")).unwrap(),
        b"MOD_A_HERO_DDS"
    );

    // 7. Restore to vanilla -> mod files deleted, empty folders pruned, vanilla texture restored!
    let restore_summary = restore_vanilla(&mut game, &storage.file_store).unwrap();
    assert_eq!(restore_summary.removed_files, 2);
    assert_eq!(restore_summary.restored_vanilla_files, 1);
    assert!(game.applied_state.is_none());
    assert!(!game_dir.join("Data/Meshes/sword.nif").exists());
    assert!(!game_dir.join("Data/Scripts/extra.pex").exists());
    assert!(!game_dir.join("Data/Scripts").exists());
    assert_eq!(
        fs::read(game_dir.join("Data/Textures/hero.dds")).unwrap(),
        b"VANILLA_HERO_TEXTURE"
    );

    let post_restore = check_integrity(&game).unwrap();
    assert!(post_restore.is_clean);
}

#[test]
fn nxm_url_parsing_and_inbox_queue() {
    let link = NxmLink::parse(
        "nxm://cyberpunk2077/mods/107/files/45678?key=SECRET_KEY&expires=1900000000&user_id=42",
    )
    .unwrap();
    assert_eq!(link.game_domain, "cyberpunk2077");
    assert_eq!(link.mod_id, 107);
    assert_eq!(link.file_id, 45678);
    assert_eq!(link.key.as_deref(), Some("SECRET_KEY"));
    assert_eq!(link.expires, Some(1900000000));
    assert_eq!(link.user_id, Some(42));

    // Reject non-nxm URLs
    assert!(NxmLink::parse("https://nexusmods.com/cyberpunk2077/mods/107").is_err());

    // Inbox queue round-trip
    let tmp = TempDir::new().unwrap();
    enqueue_nxm_link(tmp.path(), &link.raw).unwrap();
    let drained = drain_nxm_inbox(tmp.path());
    assert_eq!(drained, vec![link.raw]);
    assert!(drain_nxm_inbox(tmp.path()).is_empty());
}

#[test]
fn steam_vdf_parsing_extracts_values_and_libraries() {
    let acf = r#"
    "AppState"
    {
        "appid"     "1091500"
        "name"      "Cyberpunk 2077"
        "installdir"    "Cyberpunk 2077"
    }
    "#;
    assert_eq!(extract_vdf_value(acf, "appid").as_deref(), Some("1091500"));
    assert_eq!(
        extract_vdf_value(acf, "name").as_deref(),
        Some("Cyberpunk 2077")
    );
    assert_eq!(
        extract_vdf_value(acf, "installdir").as_deref(),
        Some("Cyberpunk 2077")
    );

    let tmp = TempDir::new().unwrap();
    let steam_root = tmp.path().join("Steam");
    let extra_lib = tmp.path().join("SteamLib2");
    fs::create_dir_all(steam_root.join("steamapps")).unwrap();
    fs::create_dir_all(&extra_lib).unwrap();
    let escaped = extra_lib.display().to_string().replace('\\', "\\\\");
    fs::write(
        steam_root.join("steamapps/libraryfolders.vdf"),
        format!("\"libraryfolders\" {{\n  \"1\" {{\n    \"path\" \"{}\"\n  }}\n}}", escaped),
    )
    .unwrap();

    let libs = parse_steam_library_folders(&steam_root);
    assert_eq!(libs.len(), 2);
    assert_eq!(libs[1], extra_lib);

    // Classic flat Steam librarycache icon
    let cache = steam_root.join("appcache/librarycache");
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join("1091500_icon.jpg"), b"\xFF\xD8\xFFtestjpg").unwrap();
    let flat_uri = load_steam_local_icon_data_uri(&steam_root, 1091500).unwrap();
    assert!(flat_uri.starts_with("data:image/jpeg;base64,"));

    // Modern hashed subfolder Steam librarycache icon
    let hashed_dir = cache.join("292030");
    fs::create_dir_all(&hashed_dir).unwrap();
    fs::write(hashed_dir.join("header.jpg"), vec![0u8; 40_000]).unwrap();
    fs::write(
        hashed_dir.join("a1b2c3d4e5f60718293a4b5c6d7e8f9012345678.jpg"),
        b"\x89PNGtestpng",
    )
    .unwrap();
    let hashed_uri = load_steam_local_icon_data_uri(&steam_root, 292030).unwrap();
    assert!(hashed_uri.starts_with("data:image/png;base64,"));
}

#[test]
fn smapi_manifest_and_cyberpunk_framework_dependency_detection_and_resolution() {
    let temp = TempDir::new().unwrap();
    let storage = AppStorage::open_at(temp.path().join("app_data")).unwrap();
    let archives = temp.path().join("archives");
    let game_dir = temp.path().join("game");
    fs::create_dir_all(&archives).unwrap();
    fs::create_dir_all(&game_dir).unwrap();

    // 1. SMAPI Content Pack archive with // comments and trailing commas in manifest.json
    let smapi_zip = archives.join("ExpandedFarm.zip");
    create_test_zip(
        &smapi_zip,
        &[
            (
                "ExpandedFarm/manifest.json",
                br#"{
                    // SMAPI manifest with comment + trailing comma
                    "Name": "Expanded Farm Pack",
                    "Version": "2.1.0",
                    "UniqueID": "Author.ExpandedFarm",
                    "ContentPackFor": {
                        "UniqueID": "Pathoschild.ContentPatcher",
                        "MinimumVersion": "2.0.0",
                    },
                    "Dependencies": [
                        { "UniqueID": "spacechase0.SpaceCore", "IsRequired": true },
                        { "UniqueID": "spacechase0.GenericModConfigMenu", "IsRequired": false },
                    ],
                }"#,
            ),
            ("ExpandedFarm/content.json", b"{}"),
        ],
    );

    let farm_mod = import_archive(
        &smapi_zip,
        &storage.file_store,
        ImportOptions {
            strip_single_wrapper_dir: true,
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(farm_mod.name, "Expanded Farm Pack");
    assert_eq!(farm_mod.version, "2.1.0");
    assert_eq!(
        farm_mod.manifest_unique_id.as_deref(),
        Some("Author.ExpandedFarm")
    );
    assert_eq!(farm_mod.dependencies.len(), 3);

    // Import Content Patcher into Library (not enabled in loadout yet)
    let cp_zip = archives.join("ContentPatcher.zip");
    create_test_zip(
        &cp_zip,
        &[(
            "ContentPatcher/manifest.json",
            br#"{
                "Name": "Content Patcher",
                "Version": "2.4.0",
                "UniqueID": "Pathoschild.ContentPatcher"
            }"#,
        )],
    );
    let cp_mod = import_archive(
        &cp_zip,
        &storage.file_store,
        ImportOptions {
            strip_single_wrapper_dir: true,
            ..Default::default()
        },
    )
    .unwrap();

    let library = vec![farm_mod.clone(), cp_mod.clone()];
    let mut loadout = Loadout {
        id: "l_smapi".into(),
        game_id: "g_sv".into(),
        name: "Default".into(),
        entries: vec![LoadoutEntry {
            mod_id: farm_mod.id.clone(),
            enabled: true,
            priority: 5,
            target_subpath_override: None,
        }],
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };

    let resolved = resolve_loadout_dependencies(&loadout, &library);
    assert_eq!(resolved.len(), 3);

    // Content Patcher should be recognized as InLibraryNotEnabled
    let cp_dep = resolved
        .iter()
        .find(|r| r.dependency.manifest_unique_id.as_deref() == Some("Pathoschild.ContentPatcher"))
        .unwrap();
    assert!(matches!(
        cp_dep.status,
        DependencyStatus::InLibraryNotEnabled { .. }
    ));

    // SpaceCore should be MissingNexus (#1348)
    let sc_dep = resolved
        .iter()
        .find(|r| r.dependency.manifest_unique_id.as_deref() == Some("spacechase0.SpaceCore"))
        .unwrap();
    assert!(matches!(
        sc_dep.status,
        DependencyStatus::MissingNexus { mod_id: 1348, .. }
    ));

    // Enable Content Patcher via dependency resolver -> must be placed at lower priority than farm_mod
    enable_or_add_dependency_to_loadout(&mut loadout, Some(&farm_mod.id), &cp_mod.id);
    let cp_entry = loadout.entries.iter().find(|e| e.mod_id == cp_mod.id).unwrap();
    assert!(cp_entry.enabled);
    assert!(cp_entry.priority < 5);
    assert!(find_dependency_order_warnings(&loadout, &library).is_empty());

    // Now misorder Content Patcher to load AFTER farm_mod (higher priority) -> should emit warning!
    if let Some(e) = loadout.entries.iter_mut().find(|e| e.mod_id == cp_mod.id) {
        e.priority = 99;
    }
    let warnings = find_dependency_order_warnings(&loadout, &library);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].dependent_mod_id, farm_mod.id);
    assert_eq!(warnings[0].dependency_mod_id, cp_mod.id);

    // Auto-fix should put Content Patcher back before farm_mod and clear warnings
    let fixed = auto_fix_dependency_load_order(&mut loadout, &library);
    assert_eq!(fixed, 1);
    assert!(find_dependency_order_warnings(&loadout, &library).is_empty());

    let resolved_after = resolve_loadout_dependencies(&loadout, &library);
    let cp_dep_after = resolved_after
        .iter()
        .find(|r| r.dependency.manifest_unique_id.as_deref() == Some("Pathoschild.ContentPatcher"))
        .unwrap();
    assert!(cp_dep_after.status.is_satisfied());

    // 2. Cyberpunk 2077 framework footprint detection + SyncPlan warning
    let cp77_zip = archives.join("CyberOverhaul.zip");
    create_test_zip(
        &cp77_zip,
        &[
            ("r6/scripts/overhaul/main.reds", b"// redscript"),
            ("r6/tweaks/overhaul/stats.yaml", b"foo: bar"),
            ("archive/pc/mod/overhaul.xl", b"factories: []"),
        ],
    );
    let cp77_mod = import_archive(
        &cp77_zip,
        &storage.file_store,
        ImportOptions {
            game_domain_hint: Some("cyberpunk2077".into()),
            strip_single_wrapper_dir: true,
            ..Default::default()
        },
    )
    .unwrap();
    let nexus_ids: Vec<u64> = cp77_mod
        .dependencies
        .iter()
        .filter_map(|d| d.nexus_mod_id)
        .collect();
    assert!(nexus_ids.contains(&1511)); // redscript
    assert!(nexus_ids.contains(&4197)); // TweakXL
    assert!(nexus_ids.contains(&4198)); // ArchiveXL

    let cp77_game = ManagedGame {
        id: "g_cp77".into(),
        name: "Cyberpunk 2077".into(),
        root_path: game_dir,
        mod_target_subpath: "".into(),
        nexus_domain: Some("cyberpunk2077".into()),
        steam_app_id: Some(1091500),
        thumbnail_url: None,
        store_source: GameStoreSource::Custom,
        preset_id: Some("cyberpunk2077".into()),
        active_loadout_id: Some("l_cp77".into()),
        vanilla_snapshot: None,
        applied_state: None,
        created_at: Utc::now(),
    };
    let cp77_loadout = Loadout {
        id: "l_cp77".into(),
        game_id: "g_cp77".into(),
        name: "Default".into(),
        entries: vec![LoadoutEntry {
            mod_id: cp77_mod.id.clone(),
            enabled: true,
            priority: 1,
            target_subpath_override: None,
        }],
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };
    let plan = plan_sync(&cp77_game, &cp77_loadout, &[cp77_mod]).unwrap();
    assert_eq!(plan.missing_dependencies.len(), 3);

    // 3. Nexus mod URL parsing
    assert_eq!(
        parse_nexus_mod_url("https://www.nexusmods.com/cyberpunk2077/mods/107?tab=files"),
        Some(("cyberpunk2077".to_string(), 107))
    );
}

#[test]
fn format_relative_time_covers_all_ranges() {
    let now = Utc::now();
    assert_eq!(format_relative_time(now - Duration::seconds(10)), "just now");
    assert_eq!(format_relative_time(now + Duration::seconds(30)), "just now");
    assert_eq!(format_relative_time(now - Duration::minutes(1)), "1 min ago");
    assert_eq!(format_relative_time(now - Duration::minutes(5)), "5 mins ago");
    assert_eq!(format_relative_time(now - Duration::hours(1)), "1 hour ago");
    assert_eq!(format_relative_time(now - Duration::hours(2)), "2 hours ago");
    assert_eq!(format_relative_time(now - Duration::days(1)), "1 day ago");
    assert_eq!(format_relative_time(now - Duration::days(3)), "3 days ago");
    assert_eq!(format_relative_time(now - Duration::days(7)), "1 week ago");
    assert_eq!(format_relative_time(now - Duration::days(14)), "2 weeks ago");
    assert_eq!(format_relative_time(now - Duration::days(35)), "1 month ago");
    assert_eq!(format_relative_time(now - Duration::days(95)), "3 months ago");
    assert_eq!(format_relative_time(now - Duration::days(400)), "1 year ago");
    assert_eq!(format_relative_time(now - Duration::days(800)), "2 years ago");
}

#[test]
fn format_speed_formats_bytes_kb_mb_gb_and_invalid_inputs() {
    assert_eq!(format_speed(0.0), "0 B/s");
    assert_eq!(format_speed(-128.0), "0 B/s");
    assert_eq!(format_speed(f64::NAN), "0 B/s");
    assert_eq!(format_speed(f64::INFINITY), "0 B/s");
    assert_eq!(format_speed(512.0), "512 B/s");
    assert_eq!(format_speed(768.0 * 1024.0), "768 KB/s");
    assert_eq!(format_speed(1.5 * 1024.0 * 1024.0), "1.5 MB/s");
    assert_eq!(format_speed(2.1 * 1024.0 * 1024.0), "2.1 MB/s");
    assert_eq!(format_speed(1.25 * 1024.0 * 1024.0 * 1024.0), "1.25 GB/s");
}

#[test]
fn scan_downloads_dir_filters_archives_and_sorts_newest_first() {
    let temp = TempDir::new().unwrap();
    let missing = temp.path().join("does_not_exist");
    assert!(scan_downloads_dir(&missing).is_empty());

    let dl_dir = temp.path().join("downloads");
    fs::create_dir_all(&dl_dir).unwrap();

    // Unsupported files and a directory with an archive-like name must be ignored.
    fs::write(dl_dir.join("readme.txt"), b"notes").unwrap();
    fs::write(dl_dir.join("partial.part"), b"incomplete").unwrap();
    fs::create_dir_all(dl_dir.join("folder.zip")).unwrap();

    let now = SystemTime::now();
    let older_path = dl_dir.join("older_mod.zip");
    let mid_path = dl_dir.join("mid_mod.7z");
    let newest_path = dl_dir.join("newest_mod.RAR");

    {
        let mut f = File::create(&older_path).unwrap();
        f.write_all(b"1111").unwrap();
        f.set_modified(now - StdDuration::from_secs(300)).unwrap();
    }
    {
        let mut f = File::create(&mid_path).unwrap();
        f.write_all(b"222222").unwrap();
        f.set_modified(now - StdDuration::from_secs(120)).unwrap();
    }
    {
        let mut f = File::create(&newest_path).unwrap();
        f.write_all(b"33333333").unwrap();
        f.set_modified(now - StdDuration::from_secs(10)).unwrap();
    }

    let entries = scan_downloads_dir(&dl_dir);
    let names: Vec<&str> = entries.iter().map(|e| e.filename.as_str()).collect();
    assert_eq!(names, vec!["newest_mod.RAR", "mid_mod.7z", "older_mod.zip"]);
    assert_eq!(entries[0].size, 8);
    assert_eq!(entries[0].path, newest_path);
    assert_eq!(entries[1].size, 6);
    assert_eq!(entries[1].path, mid_path);
    assert_eq!(entries[2].size, 4);
    assert_eq!(entries[2].path, older_path);
}

#[test]
fn loadout_drag_move_entry_to_index_reorders_and_normalizes() {
    let mut loadout = Loadout {
        id: "l_drag".into(),
        game_id: "g_drag".into(),
        name: "Default".into(),
        entries: vec![
            LoadoutEntry { mod_id: "a".into(), enabled: true, priority: 10, target_subpath_override: None },
            LoadoutEntry { mod_id: "b".into(), enabled: true, priority: 20, target_subpath_override: None },
            LoadoutEntry { mod_id: "c".into(), enabled: true, priority: 30, target_subpath_override: None },
            LoadoutEntry { mod_id: "d".into(), enabled: true, priority: 40, target_subpath_override: None },
        ],
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };

    // Drag D (idx 3) up onto B (idx 1) -> [a, d, b, c]
    assert!(loadout.move_entry_to_index("d", 1));
    let order: Vec<&str> = loadout.entries_load_order().iter().map(|e| e.mod_id.as_str()).collect();
    assert_eq!(order, vec!["a", "d", "b", "c"]);
    let prios: Vec<i32> = loadout.entries_load_order().iter().map(|e| e.priority).collect();
    assert_eq!(prios, vec![1, 2, 3, 4]);

    // Drag A (idx 0) down onto C (idx 3) -> [d, b, c, a]
    assert!(loadout.move_entry_to_index("a", 3));
    let order2: Vec<&str> = loadout.entries_load_order().iter().map(|e| e.mod_id.as_str()).collect();
    assert_eq!(order2, vec!["d", "b", "c", "a"]);

    // Dropping onto same index is a no-op
    assert!(!loadout.move_entry_to_index("b", 1));
}

#[test]
fn storage_persists_separate_config_json_and_state_json() {
    let temp = TempDir::new().unwrap();
    let data_dir = temp.path().join("local");
    let config_path = temp.path().join("roaming").join("config.json");

    let storage = AppStorage::open_at_with_config(data_dir.clone(), config_path.clone()).unwrap();
    let mut db = storage.load_db().unwrap();
    db.config.nexus_api_key = Some("test_key_123".into());
    db.config.prefer_hardlinks = false;
    storage.save_db(&db).unwrap();

    assert!(config_path.is_file());
    assert!(data_dir.join("state.json").is_file());

    // Even if a fresh storage instance opens with the same paths, config is loaded from config.json
    let storage2 = AppStorage::open_at_with_config(data_dir, config_path).unwrap();
    let reloaded = storage2.load_db().unwrap();
    assert_eq!(reloaded.config.nexus_api_key.as_deref(), Some("test_key_123"));
    assert!(!reloaded.config.prefer_hardlinks);
}

#[test]
fn local_archive_requirement_satisfies_dependency_by_footprint_and_name() {
    let temp = TempDir::new().unwrap();
    let storage = AppStorage::open_at(temp.path().join("app_data")).unwrap();
    let archives = temp.path().join("archives");
    fs::create_dir_all(&archives).unwrap();

    // Dependent mod requiring Cyber Engine Tweaks + RED4ext
    let dep_zip = archives.join("CoolHudMod.zip");
    create_test_zip(
        &dep_zip,
        &[
            ("bin/x64/plugins/cyber_engine_tweaks/mods/CoolHud/init.lua", b"print('hi')"),
            ("red4ext/plugins/CoolHud/CoolHud.dll", b"dll"),
        ],
    );
    let hud_mod = import_archive(&dep_zip, &storage.file_store, ImportOptions::default()).unwrap();

    // Local archive with versioned filename and no nexus_info
    let cet_zip = archives.join("CET_1.38.1_Game_2.5.zip");
    create_test_zip(
        &cet_zip,
        &[("bin/x64/plugins/cyber_engine_tweaks.asi", b"asi")],
    );
    let cet_mod = import_archive(&cet_zip, &storage.file_store, ImportOptions::default()).unwrap();

    let red4ext_zip = archives.join("red4ext_v1.25.0.zip");
    create_test_zip(
        &red4ext_zip,
        &[("red4ext/RED4ext.dll", b"dll")],
    );
    let red4ext_mod = import_archive(&red4ext_zip, &storage.file_store, ImportOptions::default()).unwrap();

    let library = vec![hud_mod.clone(), cet_mod.clone(), red4ext_mod.clone()];
    let loadout = Loadout {
        id: "l_local".into(),
        game_id: "g_cp".into(),
        name: "Default".into(),
        entries: vec![
            LoadoutEntry { mod_id: cet_mod.id, enabled: true, priority: 1, target_subpath_override: None },
            LoadoutEntry { mod_id: red4ext_mod.id, enabled: true, priority: 2, target_subpath_override: None },
            LoadoutEntry { mod_id: hud_mod.id, enabled: true, priority: 3, target_subpath_override: None },
        ],
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };

    let resolved = resolve_loadout_dependencies(&loadout, &library);
    assert_eq!(resolved.len(), 2);
    assert!(resolved.iter().all(|r| r.status.is_satisfied()));
}

#[test]
fn version_comparison_detects_newer_nexus_versions() {
    assert!(is_remote_version_newer("1.38.1", "1.38.2"));
    assert!(is_remote_version_newer("v1.9.9", "2.0.0"));
    assert!(is_remote_version_newer("1.0", "1.0.1"));
    assert!(!is_remote_version_newer("v1.38.1", "1.38.1"));
    assert!(!is_remote_version_newer("2.0.0", "1.9.9"));
    assert!(!is_remote_version_newer("1.0.0", ""));
}

#[test]
fn replacing_nexus_mod_update_removes_old_version_and_preserves_load_order() {
    let old_mod = LibraryMod {
        id: "old_id".into(),
        name: "CET".into(),
        version: "1.38.1".into(),
        archive_filename: "CET_1.38.1.zip".into(),
        archive_hash: "h1".into(),
        total_size: 100,
        files: vec![],
        nexus_info: Some(NexusModMeta {
            game_domain: "cyberpunk2077".into(),
            mod_id: 107,
            file_id: 1,
            author: None,
            summary: None,
            picture_url: None,
        }),
        game_domain_hint: Some("cyberpunk2077".into()),
        manifest_unique_id: None,
        dependencies: vec![],
        imported_at: Utc::now(),
    };
    let new_mod = LibraryMod {
        id: "new_id".into(),
        version: "1.38.2".into(),
        archive_filename: "CET_1.38.2.zip".into(),
        archive_hash: "h2".into(),
        ..old_mod.clone()
    };

    let mut db = AppDatabase {
        library: vec![old_mod],
        loadouts: vec![Loadout {
            id: "l1".into(),
            game_id: "g1".into(),
            name: "Default".into(),
            entries: vec![LoadoutEntry {
                mod_id: "old_id".into(),
                enabled: true,
                priority: 3,
                target_subpath_override: None,
            }],
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }],
        ..Default::default()
    };

    let removed_archives =
        replace_existing_nexus_mod(&mut db, &new_mod.id, "cyberpunk2077", 107, &new_mod.archive_filename);
    db.library.insert(0, new_mod);

    assert_eq!(removed_archives, vec!["CET_1.38.1.zip"]);
    assert_eq!(db.library.len(), 1);
    assert_eq!(db.library[0].id, "new_id");
    assert_eq!(db.loadouts[0].entries.len(), 1);
    assert_eq!(db.loadouts[0].entries[0].mod_id, "new_id");
    assert_eq!(db.loadouts[0].entries[0].priority, 3);
}
