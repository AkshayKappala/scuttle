pub mod nxm;

use crate::models::{DependencySource, ModDependency};
use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use nxm::NxmLink;
use reqwest::header::{HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio::io::AsyncWriteExt;

const NEXUS_API_BASE: &str = "https://api.nexusmods.com/v1";
const NEXUS_GRAPHQL_URL: &str = "https://api.nexusmods.com/v2/graphql";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NexusUserInfo {
    pub user_id: u64,
    pub name: String,
    #[serde(default)]
    pub is_premium: bool,
    #[serde(default)]
    pub is_supporter: bool,
    pub profile_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NexusModInfo {
    pub mod_id: u64,
    pub name: Option<String>,
    pub summary: Option<String>,
    pub version: Option<String>,
    pub author: Option<String>,
    pub picture_url: Option<String>,
    pub domain_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NexusFileInfo {
    pub file_id: u64,
    pub name: Option<String>,
    pub version: Option<String>,
    pub file_name: Option<String>,
    pub size_in_bytes: Option<u64>,
    #[serde(default)]
    pub is_primary: bool,
    pub category_name: Option<String>,
    pub uploaded_timestamp: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
struct NexusFilesResponse {
    #[serde(default)]
    files: Vec<NexusFileInfo>,
}

#[derive(Debug, Clone, Deserialize)]
struct NexusGameInfo {
    pub id: u64,
    pub domain_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NexusDownloadLink {
    pub name: String,
    pub short_name: String,
    #[serde(rename = "URI")]
    pub uri: String,
}

#[derive(Debug, Clone)]
pub struct NexusClient {
    http: reqwest::Client,
}

impl NexusClient {
    pub fn new(api_key: &str) -> Result<Self> {
        let mut headers = HeaderMap::new();
        headers.insert(
            "apikey",
            HeaderValue::from_str(api_key.trim()).context("Invalid Nexus API key characters")?,
        );
        headers.insert("Application-Name", HeaderValue::from_static("Scuttle"));
        headers.insert(
            "Application-Version",
            HeaderValue::from_static(env!("CARGO_PKG_VERSION")),
        );

        let http = reqwest::Client::builder()
            .default_headers(headers)
            .user_agent(format!("Scuttle/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .context("Failed to construct HTTP client")?;

        Ok(Self { http })
    }

    pub async fn validate_api_key(&self) -> Result<NexusUserInfo> {
        let url = format!("{}/users/validate.json", NEXUS_API_BASE);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .context("Failed to contact Nexus Mods API")?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!("Nexus API key validation failed ({}): {}", status, body);
        }

        resp.json::<NexusUserInfo>()
            .await
            .context("Failed to parse Nexus user info")
    }

    pub async fn get_mod_info(&self, game_domain: &str, mod_id: u64) -> Result<NexusModInfo> {
        let url = format!("{}/games/{}/mods/{}.json", NEXUS_API_BASE, game_domain, mod_id);
        let resp = self.http.get(&url).send().await?;
        if !resp.status().is_success() {
            bail!(
                "Failed to fetch mod info for {}/{} (HTTP {})",
                game_domain,
                mod_id,
                resp.status()
            );
        }
        resp.json::<NexusModInfo>()
            .await
            .context("Failed to parse Nexus mod info")
    }

    pub async fn get_file_info(
        &self,
        game_domain: &str,
        mod_id: u64,
        file_id: u64,
    ) -> Result<NexusFileInfo> {
        let url = format!(
            "{}/games/{}/mods/{}/files/{}.json",
            NEXUS_API_BASE, game_domain, mod_id, file_id
        );
        let resp = self.http.get(&url).send().await?;
        if !resp.status().is_success() {
            bail!(
                "Failed to fetch file info for {}/{}/{} (HTTP {})",
                game_domain,
                mod_id,
                file_id,
                resp.status()
            );
        }
        resp.json::<NexusFileInfo>()
            .await
            .context("Failed to parse Nexus file info")
    }

    /// Lists files for a Nexus mod (optionally filtering to main files), sorted with primary/newest first.
    pub async fn get_mod_files(
        &self,
        game_domain: &str,
        mod_id: u64,
        main_only: bool,
    ) -> Result<Vec<NexusFileInfo>> {
        let mut url = format!(
            "{}/games/{}/mods/{}/files.json",
            NEXUS_API_BASE, game_domain, mod_id
        );
        if main_only {
            url.push_str("?category=main");
        }
        let resp = self.http.get(&url).send().await?;
        if !resp.status().is_success() {
            bail!(
                "Failed to fetch file list for {}/{} (HTTP {})",
                game_domain,
                mod_id,
                resp.status()
            );
        }
        let mut parsed = resp
            .json::<NexusFilesResponse>()
            .await
            .context("Failed to parse Nexus mod files list")?;
        parsed.files.sort_by(|a, b| {
            b.is_primary
                .cmp(&a.is_primary)
                .then_with(|| b.uploaded_timestamp.cmp(&a.uploaded_timestamp))
                .then_with(|| b.file_id.cmp(&a.file_id))
        });
        Ok(parsed.files)
    }

    /// Fetches mod requirements via Nexus Mods v2 GraphQL (`modRequirements`).
    pub async fn get_mod_requirements(
        &self,
        game_domain: &str,
        mod_id: u64,
    ) -> Result<Vec<ModDependency>> {
        let game_url = format!("{}/games/{}.json", NEXUS_API_BASE, game_domain);
        let game_resp = self.http.get(&game_url).send().await?;
        if !game_resp.status().is_success() {
            bail!(
                "Failed to resolve Nexus game '{}' (HTTP {})",
                game_domain,
                game_resp.status()
            );
        }
        let game_info: NexusGameInfo = game_resp.json().await?;

        let query = r#"
            query ModRequirements($gameId: ID!, $modId: ID!) {
                mods(filter: { gameId: [{ value: $gameId, op: EQUALS }], modId: [{ value: $modId, op: EQUALS }] }) {
                    nodes {
                        modRequirements {
                            nexusRequirements {
                                nodes {
                                    modId
                                    modName
                                    url
                                    notes
                                    externalRequirement
                                }
                            }
                            dlcRequirements {
                                gameExpansion {
                                    name
                                }
                                notes
                            }
                        }
                    }
                }
            }
        "#;

        let payload = serde_json::json!({
            "query": query,
            "variables": {
                "gameId": game_info.id.to_string(),
                "modId": mod_id.to_string()
            }
        });

        let resp = self
            .http
            .post(NEXUS_GRAPHQL_URL)
            .json(&payload)
            .send()
            .await
            .context("Failed to query Nexus Mods v2 GraphQL API")?;

        if !resp.status().is_success() {
            bail!("Nexus GraphQL returned HTTP {}", resp.status());
        }

        let val: serde_json::Value = resp.json().await?;
        let mut deps = Vec::new();

        let Some(mod_node) = val.pointer("/data/mods/nodes/0/modRequirements") else {
            return Ok(deps);
        };

        if let Some(nodes) = mod_node
            .pointer("/nexusRequirements/nodes")
            .and_then(|n| n.as_array())
        {
            for node in nodes {
                let name = node
                    .get("modName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Required Mod")
                    .to_string();
                let is_external = node
                    .get("externalRequirement")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let url = node
                    .get("url")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                let notes = node
                    .get("notes")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.to_string());

                let req_mod_id = if !is_external {
                    node.get("modId").and_then(|v| {
                        v.as_u64()
                            .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
                    })
                } else {
                    None
                };

                let req_domain = req_mod_id.map(|_| {
                    url.as_deref()
                        .and_then(extract_nexus_domain_from_url)
                        .unwrap_or_else(|| game_info.domain_name.clone())
                });

                deps.push(ModDependency {
                    id: uuid::Uuid::new_v4().to_string(),
                    name,
                    target_library_mod_id: None,
                    nexus_game_domain: req_domain,
                    nexus_mod_id: req_mod_id,
                    external_url: url,
                    manifest_unique_id: None,
                    min_version: None,
                    notes,
                    is_optional: false,
                    source: DependencySource::NexusGraphQl,
                    marked_installed_externally: false,
                });
            }
        }

        if let Some(dlcs) = mod_node.get("dlcRequirements").and_then(|d| d.as_array()) {
            for dlc in dlcs {
                if let Some(dlc_name) = dlc.pointer("/gameExpansion/name").and_then(|v| v.as_str())
                {
                    let notes = dlc
                        .get("notes")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| format!("DLC requirement: {s}"))
                        .or_else(|| Some("Official game DLC / expansion requirement".into()));
                    deps.push(ModDependency {
                        id: uuid::Uuid::new_v4().to_string(),
                        name: format!("DLC: {dlc_name}"),
                        target_library_mod_id: None,
                        nexus_game_domain: None,
                        nexus_mod_id: None,
                        external_url: None,
                        manifest_unique_id: None,
                        min_version: None,
                        notes,
                        is_optional: false,
                        source: DependencySource::NexusGraphQl,
                        marked_installed_externally: false,
                    });
                }
            }
        }

        Ok(deps)
    }

    pub async fn get_download_links(&self, link: &NxmLink) -> Result<Vec<NexusDownloadLink>> {
        let mut url = format!(
            "{}/games/{}/mods/{}/files/{}/download_link.json",
            NEXUS_API_BASE, link.game_domain, link.mod_id, link.file_id
        );

        if let (Some(key), Some(expires)) = (&link.key, link.expires) {
            url.push_str(&format!("?key={}&expires={}", key, expires));
        }

        let resp = self.http.get(&url).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!(
                "Failed to obtain download link (HTTP {}). Note: free accounts require a valid key & expires from an nxm:// link. Details: {}",
                status,
                body
            );
        }

        resp.json::<Vec<NexusDownloadLink>>()
            .await
            .context("Failed to parse Nexus download links")
    }

    pub async fn download_to_file<F>(
        &self,
        download_url: &str,
        dest_path: &Path,
        mut on_progress: F,
    ) -> Result<u64>
    where
        F: FnMut(u64, Option<u64>),
    {
        if let Some(parent) = dest_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }

        let resp = reqwest::Client::new()
            .get(download_url)
            .send()
            .await
            .context("Failed to start mod archive download")?;

        if !resp.status().is_success() {
            bail!("Download server returned HTTP {}", resp.status());
        }

        let total = resp.content_length();
        let mut file = tokio::fs::File::create(dest_path)
            .await
            .with_context(|| format!("Failed to create download file {:?}", dest_path))?;

        let mut stream = resp.bytes_stream();
        let mut downloaded = 0u64;

        while let Some(chunk) = stream.next().await {
            let bytes = chunk.context("Error while streaming download")?;
            file.write_all(&bytes).await?;
            downloaded += bytes.len() as u64;
            on_progress(downloaded, total);
        }

        file.flush().await?;
        Ok(downloaded)
    }
}

/// Extracts the game domain from a Nexus Mods URL like `https://www.nexusmods.com/cyberpunk2077/mods/107`.
pub fn extract_nexus_domain_from_url(raw_url: &str) -> Option<String> {
    let parsed = url::Url::parse(raw_url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if !host.contains("nexusmods.com") {
        return None;
    }
    let segs: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
    if segs.len() >= 3 && segs[1].eq_ignore_ascii_case("mods") {
        Some(segs[0].to_ascii_lowercase())
    } else {
        None
    }
}

/// Parses a Nexus Mods URL like `https://www.nexusmods.com/cyberpunk2077/mods/107` into `(domain, mod_id)`.
pub fn parse_nexus_mod_url(raw_url: &str) -> Option<(String, u64)> {
    let parsed = url::Url::parse(raw_url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if !host.contains("nexusmods.com") {
        return None;
    }
    let segs: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
    if segs.len() >= 3 && segs[1].eq_ignore_ascii_case("mods") {
        let mod_id = segs[2].parse::<u64>().ok()?;
        Some((segs[0].to_ascii_lowercase(), mod_id))
    } else {
        None
    }
}

/// Returns `true` when `remote` represents a strictly newer version than `local`.
pub fn is_remote_version_newer(local: &str, remote: &str) -> bool {
    let clean = |s: &str| {
        s.trim()
            .trim_start_matches(['v', 'V'])
            .trim()
            .to_string()
    };
    let l_str = clean(local);
    let r_str = clean(remote);
    if l_str.is_empty() || r_str.is_empty() || l_str.eq_ignore_ascii_case(&r_str) {
        return false;
    }

    let tokenize = |s: &str| -> Vec<String> {
        s.split(['.', '-', '_', '+'])
            .filter(|t| !t.is_empty())
            .map(|t| t.to_string())
            .collect()
    };

    let l_parts = tokenize(&l_str);
    let r_parts = tokenize(&r_str);
    let max_len = l_parts.len().max(r_parts.len());

    for i in 0..max_len {
        let lp = l_parts.get(i).map(String::as_str).unwrap_or("0");
        let rp = r_parts.get(i).map(String::as_str).unwrap_or("0");
        match (lp.parse::<u64>(), rp.parse::<u64>()) {
            (Ok(ln), Ok(rn)) => {
                if rn > ln {
                    return true;
                }
                if rn < ln {
                    return false;
                }
            }
            _ => {
                let cmp = rp.to_ascii_lowercase().cmp(&lp.to_ascii_lowercase());
                if cmp == std::cmp::Ordering::Greater {
                    return true;
                }
                if cmp == std::cmp::Ordering::Less {
                    return false;
                }
            }
        }
    }

    false
}
