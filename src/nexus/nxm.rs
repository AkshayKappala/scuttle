use anyhow::{bail, Context, Result};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use url::Url;

/// Parsed `nxm://` download link from Nexus Mods.
/// Example: `nxm://cyberpunk2077/mods/107/files/12345?key=abc&expires=1700000000&user_id=99`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NxmLink {
    pub raw: String,
    pub game_domain: String,
    pub mod_id: u64,
    pub file_id: u64,
    pub key: Option<String>,
    pub expires: Option<u64>,
    pub user_id: Option<u64>,
}

impl NxmLink {
    pub fn parse(input: &str) -> Result<Self> {
        let trimmed = input.trim().trim_matches('"');
        let url = Url::parse(trimmed)
            .with_context(|| format!("Invalid nxm URL: {}", trimmed))?;

        if !url.scheme().eq_ignore_ascii_case("nxm") {
            bail!("Expected nxm:// scheme, got {}://", url.scheme());
        }

        let game_domain = url
            .host_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Missing game domain in nxm URL"))?
            .to_ascii_lowercase();

        let segments: Vec<&str> = url
            .path_segments()
            .map(|s| s.filter(|seg| !seg.is_empty()).collect())
            .unwrap_or_default();

        // Expected path: /mods/<mod_id>/files/<file_id>
        if segments.len() < 4
            || !segments[0].eq_ignore_ascii_case("mods")
            || !segments[2].eq_ignore_ascii_case("files")
        {
            bail!(
                "Unexpected nxm path '{}'. Expected /mods/<mod_id>/files/<file_id>",
                url.path()
            );
        }

        let mod_id: u64 = segments[1]
            .parse()
            .with_context(|| format!("Invalid mod_id '{}'", segments[1]))?;
        let file_id: u64 = segments[3]
            .parse()
            .with_context(|| format!("Invalid file_id '{}'", segments[3]))?;

        let mut key = None;
        let mut expires = None;
        let mut user_id = None;

        for (k, v) in url.query_pairs() {
            match k.as_ref() {
                "key" => key = Some(v.into_owned()),
                "expires" => expires = v.parse::<u64>().ok(),
                "user_id" => user_id = v.parse::<u64>().ok(),
                _ => {}
            }
        }

        Ok(Self {
            raw: trimmed.to_string(),
            game_domain,
            mod_id,
            file_id,
            key,
            expires,
            user_id,
        })
    }
}

/// Enqueues an incoming `nxm://` link in Scuttle's inbox directory so a running GUI instance picks it up.
pub fn enqueue_nxm_link(inbox_dir: &Path, raw_link: &str) -> Result<PathBuf> {
    fs::create_dir_all(inbox_dir)?;
    let filename = format!(
        "{}_{}.nxm",
        chrono::Utc::now().timestamp_millis(),
        uuid::Uuid::new_v4()
    );
    let path = inbox_dir.join(filename);
    fs::write(&path, raw_link.trim())?;
    Ok(path)
}

/// Drains all queued `nxm://` links from the inbox directory.
pub fn drain_nxm_inbox(inbox_dir: &Path) -> Vec<String> {
    let mut links = Vec::new();
    let Ok(entries) = fs::read_dir(inbox_dir) else {
        return links;
    };

    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("nxm"))
        .collect();
    paths.sort();

    for path in paths {
        if let Ok(content) = fs::read_to_string(&path) {
            let trimmed = content.trim().to_string();
            if !trimmed.is_empty() {
                links.push(trimmed);
            }
        }
        let _ = fs::remove_file(&path);
    }
    links
}

/// Kernel-enforced single-instance lock on Windows using `share_mode(0)`.
/// When held, a secondary `scuttle.exe nxm://...` launch detects an active instance,
/// drops its link into `nxm_inbox`, and exits immediately.
pub struct SingleInstanceGuard {
    _file: File,
}

impl SingleInstanceGuard {
    pub fn try_acquire(data_root: &Path) -> Option<Self> {
        let _ = fs::create_dir_all(data_root);
        let lock_path = data_root.join("scuttle.lock");

        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let file = OpenOptions::new()
                .create(true)
                .write(true)
                .share_mode(0)
                .open(&lock_path)
                .ok()?;
            Some(Self { _file: file })
        }

        #[cfg(not(windows))]
        {
            let file = OpenOptions::new()
                .create(true)
                .write(true)
                .open(&lock_path)
                .ok()?;
            Some(Self { _file: file })
        }
    }
}

/// Registers Scuttle as the current user's `nxm://` URI protocol handler in Windows Registry
/// (`HKCU\Software\Classes\nxm`) without requiring Administrator privileges.
#[cfg(windows)]
pub fn register_nxm_protocol(exe_path: &Path) -> Result<()> {
    use winreg::enums::*;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (nxm_key, _) = hkcu
        .create_subkey(r"Software\Classes\nxm")
        .context("Failed to create HKCU\\Software\\Classes\\nxm")?;
    nxm_key.set_value("", &"URL:Nexus Mod Protocol")?;
    nxm_key.set_value("URL Protocol", &"")?;

    let (icon_key, _) = nxm_key.create_subkey("DefaultIcon")?;
    icon_key.set_value("", &format!("\"{}\",0", exe_path.display()))?;

    let (cmd_key, _) = nxm_key.create_subkey(r"shell\open\command")?;
    cmd_key.set_value("", &format!("\"{}\" \"%1\"", exe_path.display()))?;

    Ok(())
}

#[cfg(not(windows))]
pub fn register_nxm_protocol(_exe_path: &Path) -> Result<()> {
    bail!("Windows registry nxm:// registration is only supported on Windows")
}

#[cfg(windows)]
pub fn unregister_nxm_protocol() -> Result<()> {
    use winreg::enums::*;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.delete_subkey_all(r"Software\Classes\nxm") {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).context("Failed to remove HKCU\\Software\\Classes\\nxm"),
    }
}

#[cfg(not(windows))]
pub fn unregister_nxm_protocol() -> Result<()> {
    Ok(())
}

#[cfg(windows)]
pub fn current_nxm_handler_command() -> Option<String> {
    use winreg::enums::*;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey(r"Software\Classes\nxm\shell\open\command")
        .ok()?;
    key.get_value::<String, _>("").ok()
}

#[cfg(not(windows))]
pub fn current_nxm_handler_command() -> Option<String> {
    None
}

pub fn is_nxm_registered_for_current_exe() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(cmd) = current_nxm_handler_command() else {
        return false;
    };
    cmd.to_ascii_lowercase()
        .contains(&exe.display().to_string().to_ascii_lowercase())
}
