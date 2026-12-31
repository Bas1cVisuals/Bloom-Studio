pub mod download;
pub mod install;
pub mod manifest;
pub mod verify;

use crate::config::AppConfig;
use crate::ui::AppEvent;
use crate::updater::download::{
    download_and_verify_asset, fetch_small_bytes, EndpointRole, MAX_MANIFEST_BYTES,
};
use crate::updater::install::{detect_install_mode, InstallMode};
use crate::updater::manifest::{
    parse_and_validate_manifest, ManifestEval, UpdateChannel, VerifiedRelease,
};
use crate::updater::verify::{configured_production_source, verify_manifest_signature};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tao::event_loop::EventLoopProxy;

const DAY_SECS: u64 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UpdateFrequency {
    #[default]
    Daily,
    Weekly,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateConfig {
    pub auto_check: UpdateFrequency,
    pub last_checked_at: u64,
    pub skipped_version: Option<String>,
    pub channel: UpdateChannel,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            auto_check: UpdateFrequency::Daily,
            last_checked_at: 0,
            skipped_version: None,
            channel: UpdateChannel::Stable,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UpdateState {
    Idle,
    NotConfigured {
        reason: String,
    },
    Checking,
    UpToDate {
        checked_at: u64,
    },
    Available {
        version: String,
        published_at: String,
        release_notes: String,
        asset_key: String,
        asset_name: String,
        asset_size: u64,
    },
    Downloading {
        version: String,
        received_bytes: u64,
        total_bytes: u64,
    },
    Verifying {
        version: String,
    },
    ReadyToInstall {
        version: String,
        staged_path: String,
        can_auto_install: bool,
        action_hint: String,
    },
    Cancelled,
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct UiUpdateInfo {
    pub install_mode: InstallMode,
    pub install_mode_label: &'static str,
    pub config: UpdateConfig,
    pub state: UpdateState,
}

#[derive(Debug, Clone)]
pub struct ActiveOffer {
    pub release: VerifiedRelease,
    pub asset_name: String,
}

#[derive(Debug, Clone)]
pub struct StagedUpdate {
    pub version: String,
    pub staged_path: PathBuf,
    pub expected_sha256: String,
    pub expected_size: u64,
}

pub fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn should_auto_check(freq: UpdateFrequency, last_checked_at: u64, now_epoch: u64) -> bool {
    match freq {
        UpdateFrequency::Manual => false,
        UpdateFrequency::Daily => {
            last_checked_at == 0 || now_epoch.saturating_sub(last_checked_at) >= DAY_SECS
        }
        UpdateFrequency::Weekly => {
            last_checked_at == 0 || now_epoch.saturating_sub(last_checked_at) >= DAY_SECS * 7
        }
    }
}

const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/Bas1cVisuals/Bloom-Studio/releases/latest";

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

fn find_sha256_in_sums(sums_text: &str, filename: &str) -> Option<String> {
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name.eq_ignore_ascii_case(filename)
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn pick_gh_asset<'a>(
    assets: &'a [GhAsset],
    os: &str,
    arch: &str,
    mode: InstallMode,
) -> Option<(&'static str, &'a GhAsset)> {
    let candidates: &[(&'static str, &str)] = match (os, arch, mode) {
        ("windows", "x86_64", InstallMode::WindowsInstaller) => &[
            ("windows-x86_64-installer", "BloomStudio-Setup-x86_64.exe"),
            ("windows-x86_64-portable", "Bloom-Studio-windows-x86_64.exe"),
        ],
        ("windows", "x86_64", _) => &[
            ("windows-x86_64-portable", "Bloom-Studio-windows-x86_64.exe"),
            ("windows-x86_64-installer", "BloomStudio-Setup-x86_64.exe"),
        ],
        ("windows", "aarch64", InstallMode::WindowsInstaller) => &[
            ("windows-arm64-installer", "BloomStudio-Setup-arm64.exe"),
            ("windows-arm64-portable", "Bloom-Studio-windows-arm64.exe"),
        ],
        ("windows", "aarch64", _) => &[
            ("windows-arm64-portable", "Bloom-Studio-windows-arm64.exe"),
            ("windows-arm64-installer", "BloomStudio-Setup-arm64.exe"),
        ],
        ("linux", "x86_64", InstallMode::LinuxPackage) => &[
            ("linux-x86_64-deb", "_amd64.deb"),
            ("linux-x86_64-tarball", "bloom-studio-linux-x86_64.tar.gz"),
        ],
        ("linux", "x86_64", _) => &[
            ("linux-x86_64-tarball", "bloom-studio-linux-x86_64.tar.gz"),
        ],
        ("linux", "aarch64", InstallMode::LinuxPackage) => &[
            ("linux-arm64-deb", "_arm64.deb"),
            ("linux-arm64-tarball", "bloom-studio-linux-arm64.tar.gz"),
        ],
        ("linux", "aarch64", _) => &[
            ("linux-arm64-tarball", "bloom-studio-linux-arm64.tar.gz"),
        ],
        ("macos", "aarch64", _) => &[
            ("macos-arm64-dmg", "BloomStudio-macOS-arm64.dmg"),
            ("macos-arm64-tarball", "bloom-studio-macos-arm64.tar.gz"),
        ],
        _ => return None,
    };

    for &(key, pattern) in candidates {
        if let Some(asset) = assets.iter().find(|a| {
            a.name.eq_ignore_ascii_case(pattern)
                || (pattern.starts_with('_') && a.name.to_ascii_lowercase().ends_with(pattern))
        }) {
            return Some((key, asset));
        }
    }
    None
}

fn check_github_latest_release(
    current_ver: &Version,
    os: &str,
    arch: &str,
    mode: InstallMode,
) -> Result<ManifestEval, String> {
    let raw = fetch_small_bytes(
        GITHUB_LATEST_RELEASE_URL,
        EndpointRole::Manifest,
        MAX_MANIFEST_BYTES,
    )?;
    let rel: GhRelease =
        serde_json::from_slice(&raw).map_err(|e| format!("Malformed GitHub release JSON: {e}"))?;

    let ver_str = rel.tag_name.trim().trim_start_matches(['v', 'V']);
    let candidate = Version::parse(ver_str)
        .map_err(|e| format!("Invalid release version '{}': {e}", rel.tag_name))?;
    if candidate <= *current_ver {
        return Ok(ManifestEval::UpToDate);
    }

    let (asset_key, asset) = pick_gh_asset(&rel.assets, os, arch, mode)
        .ok_or_else(|| format!("No release asset found for {os}/{arch}"))?;
    let sums_asset = rel
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
        .ok_or_else(|| "Release is missing SHA256SUMS.txt checksums".to_string())?;
    let sums_bytes = fetch_small_bytes(
        &sums_asset.browser_download_url,
        EndpointRole::Asset,
        64 * 1024,
    )?;
    let sums_text = std::str::from_utf8(&sums_bytes)
        .map_err(|_| "SHA256SUMS.txt is not valid UTF-8".to_string())?;
    let sha256 = find_sha256_in_sums(sums_text, &asset.name)
        .ok_or_else(|| format!("Checksum not found for {}", asset.name))?;

    Ok(ManifestEval::UpdateAvailable(
        crate::updater::manifest::VerifiedRelease {
            version: candidate,
            published_at: rel.published_at,
            release_notes: rel.body,
            asset_key: asset_key.to_string(),
            asset: crate::updater::manifest::ManifestAsset {
                url: asset.browser_download_url.clone(),
                sha256,
                size: asset.size,
            },
        },
    ))
}

pub fn spawn_update_check_worker(
    channel: UpdateChannel,
    manual: bool,
    proxy: EventLoopProxy<AppEvent>,
) {
    std::thread::spawn(move || {
        let current_ver = match Version::parse(env!("CARGO_PKG_VERSION")) {
            Ok(v) => v,
            Err(e) => {
                let _ = proxy.send_event(AppEvent::UpdateCheckCompleted {
                    manual,
                    result: Err(UpdateCheckFailure::Failed(format!(
                        "Invalid build semver: {e}"
                    ))),
                });
                return;
            }
        };
        let mode = detect_install_mode();

        let result = match configured_production_source() {
            Ok(source) => (|| -> Result<ManifestEval, UpdateCheckFailure> {
                let manifest_bytes = fetch_small_bytes(
                    &source.manifest_url,
                    EndpointRole::Manifest,
                    MAX_MANIFEST_BYTES,
                )
                .map_err(UpdateCheckFailure::Failed)?;
                let sig_bytes =
                    fetch_small_bytes(&source.signature_url, EndpointRole::Manifest, 4096)
                        .map_err(UpdateCheckFailure::Failed)?;

                verify_manifest_signature(&manifest_bytes, &sig_bytes, &source.verifying_key)
                    .map_err(UpdateCheckFailure::Failed)?;

                parse_and_validate_manifest(
                    &manifest_bytes,
                    &current_ver,
                    channel,
                    std::env::consts::OS,
                    std::env::consts::ARCH,
                    mode,
                )
                .map_err(UpdateCheckFailure::Failed)
            })(),
            Err(_) => {
                check_github_latest_release(
                    &current_ver,
                    std::env::consts::OS,
                    std::env::consts::ARCH,
                    mode,
                )
                .map_err(UpdateCheckFailure::Failed)
            }
        };

        let _ = proxy.send_event(AppEvent::UpdateCheckCompleted { manual, result });
    });
}

#[derive(Debug, Clone)]
pub enum UpdateCheckFailure {
    #[allow(dead_code)]
    NotConfigured(String),
    Failed(String),
}

pub fn spawn_update_download_worker(
    offer: ActiveOffer,
    cancel_flag: Arc<AtomicBool>,
    proxy: EventLoopProxy<AppEvent>,
) {
    std::thread::spawn(move || {
        let staging_dir = AppConfig::data_dir().join("updates");
        let version = offer.release.version.to_string();
        let ver_for_prog = version.clone();
        let progress_proxy = proxy.clone();

        let res = download_and_verify_asset(
            &offer.release.asset.url,
            &staging_dir,
            &offer.asset_name,
            &offer.release.asset.sha256,
            offer.release.asset.size,
            &cancel_flag,
            move |received, total| {
                let _ = progress_proxy.send_event(AppEvent::UpdateDownloadProgress {
                    version: ver_for_prog.clone(),
                    received_bytes: received,
                    total_bytes: total,
                });
            },
        );

        match res {
            Ok(staged_path) => {
                let _ = proxy.send_event(AppEvent::UpdateDownloadCompleted {
                    version,
                    staged_path: Some(staged_path),
                    expected_sha256: offer.release.asset.sha256,
                    expected_size: offer.release.asset.size,
                    cancelled: false,
                    error: None,
                });
            }
            Err(err) if err == "cancelled" => {
                let _ = proxy.send_event(AppEvent::UpdateDownloadCompleted {
                    version,
                    staged_path: None,
                    expected_sha256: String::new(),
                    expected_size: 0,
                    cancelled: true,
                    error: None,
                });
            }
            Err(err) => {
                let _ = proxy.send_event(AppEvent::UpdateDownloadCompleted {
                    version,
                    staged_path: None,
                    expected_sha256: String::new(),
                    expected_size: 0,
                    cancelled: false,
                    error: Some(err),
                });
            }
        }
    });
}

pub fn filename_from_url(url: &str, fallback_key: &str) -> String {
    url.split(['?', '#'])
        .next()
        .and_then(|base| base.rsplit('/').next())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{fallback_key}.bin"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduling_respects_daily_weekly_and_manual_frequencies() {
        let now = 1_700_000_000u64;
        assert!(!should_auto_check(UpdateFrequency::Manual, 0, now));
        assert!(!should_auto_check(
            UpdateFrequency::Manual,
            now - 999_999,
            now
        ));

        assert!(should_auto_check(UpdateFrequency::Daily, 0, now));
        assert!(!should_auto_check(UpdateFrequency::Daily, now - 3600, now));
        assert!(should_auto_check(
            UpdateFrequency::Daily,
            now - DAY_SECS,
            now
        ));

        assert!(should_auto_check(UpdateFrequency::Weekly, 0, now));
        assert!(!should_auto_check(
            UpdateFrequency::Weekly,
            now - DAY_SECS * 2,
            now
        ));
        assert!(should_auto_check(
            UpdateFrequency::Weekly,
            now - DAY_SECS * 7,
            now
        ));
    }

    #[test]
    fn extracts_safe_asset_filename_from_release_url() {
        assert_eq!(
            filename_from_url(
                "https://github.com/Bas1cVisuals/Bloom-Studio/releases/download/v3.2.0/BloomStudio-Setup-x86_64.exe",
                "windows-x86_64-installer"
            ),
            "BloomStudio-Setup-x86_64.exe"
        );
    }
}
