//! Self-contained GitHub Releases updater inspired by SnipLite.
//!
//! Queries the GitHub Releases API for `codeime/easy-complete`, selects the
//! highest published version (including prereleases when the running build is
//! itself a prerelease), downloads the ARM64 DMG with streaming progress,
//! verifies its bundle ID, version, and code signature, strips quarantine,
//! preserves a live IME helper when its `FastabCodeDigest` is unchanged, and
//! atomically swaps the `.app` bundle after the app exits.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fastab_util::consts::{APP_BUNDLE_ID, GITHUB_REPO_NAME};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::EventLoopProxy;
use crate::event::{Event, WindowEvent};
use crate::webview::DASHBOARD_ID;

const GITHUB_RELEASES_API: &str = "https://api.github.com/repos/codeime/easy-complete/releases?per_page=30";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const BACKGROUND_START_DELAY: Duration = Duration::from_secs(15);
const BACKGROUND_POLL_INTERVAL: Duration = Duration::from_secs(3 * 3600);

pub const KEY_DISABLE_AUTO_UPDATES: &str = "app.disableAutoupdates";
pub const KEY_UPDATE_INTERVAL: &str = "app.updateInterval";
pub const KEY_LAST_UPDATE_CHECK: &str = "app.lastUpdateCheck";
pub const KEY_SKIPPED_VERSION: &str = "app.skippedVersion";

/// Metadata for a downloadable GitHub release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub version: String,
    pub download_url: String,
    pub asset_name: String,
    pub page_url: String,
    pub size: u64,
    pub body: String,
}

impl ReleaseInfo {
    /// Bulleted release notes extracted in the requested language.
    pub fn notes(&self, zh: bool) -> Vec<String> {
        parse_release_notes(&self.body, zh)
    }
}

/// Live state of the updater shown in Settings -> Updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading {
        release: ReleaseInfo,
        received: u64,
        total: u64,
    },
    Installing(ReleaseInfo),
    Failed {
        message: String,
        release: Option<ReleaseInfo>,
    },
}

/// A verified, unpacked `.app` bundle ready to replace the running bundle.
#[derive(Debug, Clone)]
pub struct StagedApp {
    pub staging_dir: PathBuf,
    pub app_path: PathBuf,
    pub target_app: PathBuf,
    pub restart_ime: bool,
}

impl StagedApp {
    pub fn cleanup(&self) {
        let _ = std::fs::remove_dir_all(&self.staging_dir);
    }
}

/// Version string of the running build (e.g. `"0.0.27"` or `"0.0.27-beta.4"`).
pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Whether the running build is a prerelease (contains `-alpha`, `-beta`, etc.).
pub fn current_is_prerelease() -> bool {
    semver::Version::parse(current_version()).is_ok_and(|v| !v.pre.is_empty())
}

/// Returns `true` when `candidate` is strictly newer than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let c = candidate.trim().trim_start_matches('v');
    let cur = current.trim().trim_start_matches('v');
    if let (Ok(a), Ok(b)) = (semver::Version::parse(c), semver::Version::parse(cur)) {
        return a > b;
    }
    let parse_nums = |s: &str| -> Vec<u64> {
        s.split('-')
            .next()
            .unwrap_or("")
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect()
    };
    let a = parse_nums(c);
    let b = parse_nums(cur);
    let len = a.len().max(b.len());
    for i in 0..len {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

/// Whether macOS `major.minor` satisfies an `LSMinimumSystemVersion`. A value
/// that cannot be read does not block the update.
#[cfg(target_os = "macos")]
fn meets_minimum_os(minimum: &str, major: i64, minor: i64) -> bool {
    let mut parts = minimum.trim().split('.').map(|part| part.parse::<i64>().ok());
    let Some(Some(minimum_major)) = parts.next() else {
        return true;
    };
    let minimum_minor = parts.next().flatten().unwrap_or(0);
    (major, minor) >= (minimum_major, minimum_minor)
}

/// Interval in seconds between automatic background update checks.
/// Slightly shorter than the nominal period (matching SnipLite) so a check
/// a few hours early still counts.
pub fn update_interval_seconds(interval: &str) -> u64 {
    match interval {
        "weekly" => 6 * 86400 + 12 * 3600,
        "monthly" => 29 * 86400,
        _ => 20 * 3600,
    }
}

pub fn auto_check_enabled() -> bool {
    !fastab_settings::settings::get_bool_or(KEY_DISABLE_AUTO_UPDATES, false)
}

pub fn update_interval() -> String {
    fastab_settings::settings::get_string_or(KEY_UPDATE_INTERVAL, "daily".into())
}

pub fn last_update_check() -> Option<i64> {
    let ts = fastab_settings::settings::get_int_or(KEY_LAST_UPDATE_CHECK, 0);
    (ts > 0).then_some(ts)
}

pub fn record_last_check() {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    if now > 0 {
        let _ = fastab_settings::settings::set_value(KEY_LAST_UPDATE_CHECK, now);
    }
}

pub fn skipped_version() -> Option<String> {
    let v = fastab_settings::settings::get_string_or(KEY_SKIPPED_VERSION, String::new());
    (!v.is_empty()).then_some(v)
}

pub fn set_skipped_version(version: Option<&str>) {
    let val = match version {
        Some(v) => serde_json::Value::String(v.to_string()),
        None => serde_json::Value::Null,
    };
    let _ = fastab_settings::settings::set_value(KEY_SKIPPED_VERSION, val);
}

pub fn is_check_due() -> bool {
    if !auto_check_enabled() {
        return false;
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let last = last_update_check().unwrap_or(0).max(0) as u64;
    let interval = update_interval_seconds(&update_interval());
    now.saturating_sub(last) >= interval
}

/// Picks the highest published release from GitHub's `/releases` JSON array
/// that has a downloadable macOS ARM64 asset (`.dmg` or `.zip`).
pub fn select_highest_release(releases: &[serde_json::Value], include_prereleases: bool) -> Option<ReleaseInfo> {
    let mut best: Option<ReleaseInfo> = None;

    for item in releases {
        if item.get("draft").and_then(serde_json::Value::as_bool) == Some(true) {
            continue;
        }
        let is_pre = item.get("prerelease").and_then(serde_json::Value::as_bool) == Some(true);
        if is_pre && !include_prereleases {
            continue;
        }
        let Some(tag) = item.get("tag_name").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let version = tag.strip_prefix('v').unwrap_or(tag);
        if version.is_empty() || !version.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        let Some(page_url) = item.get("html_url").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(assets) = item.get("assets").and_then(serde_json::Value::as_array) else {
            continue;
        };

        let Some((asset_name, download_url, size)) = pick_macos_asset(assets, version) else {
            continue;
        };

        let candidate = ReleaseInfo {
            version: version.to_string(),
            download_url,
            asset_name,
            page_url: page_url.to_string(),
            size,
            body: item
                .get("body")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string(),
        };

        let replace = best
            .as_ref()
            .is_none_or(|current| is_newer(&candidate.version, &current.version));
        if replace {
            best = Some(candidate);
        }
    }

    best
}

fn pick_macos_asset(assets: &[serde_json::Value], version: &str) -> Option<(String, String, u64)> {
    let versioned_dmg = format!("Fastab-{version}-arm64.dmg");
    let extract = |asset: &serde_json::Value| -> Option<(String, String, u64)> {
        let name = asset.get("name")?.as_str()?;
        let url = asset.get("browser_download_url")?.as_str()?;
        let size = asset.get("size").and_then(serde_json::Value::as_u64).unwrap_or(0);
        Some((name.to_string(), url.to_string(), size))
    };

    // 1. Prefer versioned ARM64 DMG
    if let Some(found) = assets
        .iter()
        .find(|a| a.get("name").and_then(serde_json::Value::as_str) == Some(versioned_dmg.as_str()))
        .and_then(extract)
    {
        return Some(found);
    }
    // 2. Fallback to unversioned ARM64 DMG
    if let Some(found) = assets
        .iter()
        .find(|a| a.get("name").and_then(serde_json::Value::as_str) == Some("Fastab-arm64.dmg"))
        .and_then(extract)
    {
        return Some(found);
    }
    // 3. Fallback to any other Fastab macOS / arm64 .dmg or .zip. The repository also holds
    //    Easy Complete's v3.0.0 betas, which are another product with a higher version.
    assets
        .iter()
        .find(|a| {
            let Some(name) = a.get("name").and_then(serde_json::Value::as_str) else {
                return false;
            };
            let lower = name.to_ascii_lowercase();
            lower.starts_with("fastab")
                && (lower.ends_with(".dmg") || lower.ends_with(".zip"))
                && (lower.contains("arm64") || lower.contains("macos"))
        })
        .and_then(extract)
}

/// Extracts concise bullet points from a GitHub Release body.
///
/// Supports SnipLite's localized headings (`### 更新内容` / `### What's new`)
/// and falls back to Fastab's `CHANGELOG.md` release body (everything before
/// `---` or `### Install`).
pub fn parse_release_notes(body: &str, zh: bool) -> Vec<String> {
    let localized_heading = if zh { "### 更新内容" } else { "### What's new" };
    let localized = extract_under_heading(body, localized_heading);
    if !localized.is_empty() {
        return localized;
    }

    let mut out: Vec<String> = Vec::new();
    for raw in body.lines() {
        let line = raw.trim();
        if line == "---" || line.eq_ignore_ascii_case("### Install") || line.starts_with("### 安装") {
            break;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            let cleaned = item.trim();
            if !cleaned.is_empty() {
                out.push(cleaned.to_string());
            }
        } else if let Some(last) = out.last_mut() {
            last.push(' ');
            last.push_str(line);
        } else {
            out.push(line.to_string());
        }
    }
    out
}

fn extract_under_heading(body: &str, heading: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut inside = false;
    for raw in body.lines() {
        let line = raw.trim();
        if line.starts_with('#') {
            inside = line == heading;
            continue;
        }
        if !inside || line.is_empty() {
            continue;
        }
        if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            out.push(item.trim().to_string());
        } else if let Some(last) = out.last_mut() {
            last.push(' ');
            last.push_str(line);
        } else {
            out.push(line.to_string());
        }
    }
    out
}

/// Fetches the highest eligible release from GitHub Releases API.
pub async fn fetch_latest_release() -> Result<ReleaseInfo, String> {
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent(format!("fastab/{}", current_version()))
        .build()
        .map_err(|err| format!("HTTP client error: {err}"))?;

    let resp = client
        .get(GITHUB_RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|err| err.to_string())?;

    if !resp.status().is_success() {
        return Err(format!("GitHub API returned HTTP {}", resp.status().as_u16()));
    }

    let list: Vec<serde_json::Value> = resp.json().await.map_err(|err| err.to_string())?;
    let include_pre = current_is_prerelease();
    select_highest_release(&list, include_pre)
        .ok_or_else(|| format!("No downloadable macOS release found for {GITHUB_REPO_NAME}"))
}

/// Returns the enclosing `.app` bundle path when running inside a macOS app bundle.
pub fn current_app_bundle() -> Option<PathBuf> {
    let exe = fastab_util::current_exe_origin().ok()?;
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && bundle.extension()? == "app")
        .then(|| bundle.to_path_buf())
}

/// Whether the running `.app` bundle can be atomically replaced in place.
#[cfg(target_os = "macos")]
pub fn can_replace_current_app() -> Option<PathBuf> {
    let app = current_app_bundle()?;
    let parent = app.parent()?;
    let writable = |p: &std::path::Path| {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt as _;
        let Ok(cpath) = CString::new(p.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `access` with W_OK checks writability of a NUL-terminated path.
        unsafe { libc::access(cpath.as_ptr(), libc::W_OK) == 0 }
    };
    (writable(&app) && writable(parent)).then_some(app)
}

#[cfg(not(target_os = "macos"))]
pub fn can_replace_current_app() -> Option<PathBuf> {
    None
}

/// Downloads `release`, unpacks it (DMG or ZIP), verifies bundle ID, version,
/// and code signature, clears quarantine, and checks whether the bundled IME
/// code digest changed.
#[cfg(target_os = "macos")]
pub async fn download_and_stage<F>(
    release: &ReleaseInfo,
    target_app: PathBuf,
    cancel: Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<StagedApp, String>
where
    F: FnMut(u64, u64),
{
    use std::sync::atomic::Ordering;

    use tokio::io::AsyncWriteExt as _;

    let staging_dir = std::env::temp_dir().join(format!("fastab-update-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&staging_dir).map_err(|err| format!("Failed to create temp directory: {err}"))?;

    let archive_path = staging_dir.join(&release.asset_name);

    let download_result: Result<(), String> = async {
        let client = reqwest::Client::builder()
            .connect_timeout(REQUEST_TIMEOUT)
            .user_agent(format!("fastab/{}", current_version()))
            .build()
            .map_err(|err| err.to_string())?;

        let mut resp = client
            .get(&release.download_url)
            .send()
            .await
            .map_err(|err| err.to_string())?;

        if !resp.status().is_success() {
            return Err(format!("Download failed with HTTP {}", resp.status().as_u16()));
        }

        let total = resp.content_length().unwrap_or(release.size);
        let mut received: u64 = 0;
        let mut file = tokio::fs::File::create(&archive_path)
            .await
            .map_err(|err| format!("Failed to create download file: {err}"))?;

        while let Some(chunk) = resp.chunk().await.map_err(|err| err.to_string())? {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".to_string());
            }
            file.write_all(&chunk)
                .await
                .map_err(|err| format!("Failed writing update file: {err}"))?;
            received = received.saturating_add(chunk.len() as u64);
            on_progress(received, total);
        }
        file.flush().await.map_err(|err| err.to_string())?;
        Ok(())
    }
    .await;

    if let Err(err) = download_result {
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    let expected_version = release.version.clone();
    let unpack_dir = staging_dir.clone();
    let archive = archive_path.clone();
    let target = target_app.clone();

    let staged =
        tokio::task::spawn_blocking(move || unpack_and_verify(&archive, &unpack_dir, &target, &expected_version))
            .await
            .map_err(|err| format!("Install task failed: {err}"))?;

    if staged.is_err() {
        let _ = std::fs::remove_dir_all(&staging_dir);
    }
    staged
}

#[cfg(not(target_os = "macos"))]
pub async fn download_and_stage<F>(
    _release: &ReleaseInfo,
    _target_app: PathBuf,
    _cancel: Arc<AtomicBool>,
    _on_progress: F,
) -> Result<StagedApp, String>
where
    F: FnMut(u64, u64),
{
    Err("In-app updates are only supported on macOS".to_string())
}

#[cfg(target_os = "macos")]
fn unpack_and_verify(
    archive: &std::path::Path,
    staging_dir: &std::path::Path,
    target_app: &std::path::Path,
    expected_version: &str,
) -> Result<StagedApp, String> {
    let staged_app = staging_dir.join("Fastab.app");
    let lower = archive
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if lower.ends_with(".dmg") {
        let mount_dir = staging_dir.join("mount");
        std::fs::create_dir_all(&mount_dir).map_err(|e| format!("Failed to create mount point: {e}"))?;
        let attach_ok = run_tool(
            "/usr/bin/hdiutil",
            &[
                "attach",
                archive.to_string_lossy().as_ref(),
                "-readonly",
                "-nobrowse",
                "-mountpoint",
                mount_dir.to_string_lossy().as_ref(),
            ],
        );
        if !attach_ok {
            return Err("Failed to mount update disk image".to_string());
        }
        let mounted_app = mount_dir.join("Fastab.app");
        let copy_ok = mounted_app.is_dir()
            && run_tool(
                "/usr/bin/ditto",
                &[
                    mounted_app.to_string_lossy().as_ref(),
                    staged_app.to_string_lossy().as_ref(),
                ],
            );
        let _ = run_tool(
            "/usr/bin/hdiutil",
            &["detach", mount_dir.to_string_lossy().as_ref(), "-force"],
        );
        if !copy_ok {
            return Err("Failed to extract Fastab.app from disk image".to_string());
        }
    } else if lower.ends_with(".zip") {
        if !run_tool(
            "/usr/bin/ditto",
            &[
                "-x",
                "-k",
                archive.to_string_lossy().as_ref(),
                staging_dir.to_string_lossy().as_ref(),
            ],
        ) {
            return Err("Failed to extract update archive".to_string());
        }
    } else {
        return Err("Unsupported update archive format".to_string());
    }

    let _ = std::fs::remove_file(archive);

    if !staged_app.is_dir() {
        return Err("Downloaded package does not contain Fastab.app".to_string());
    }

    // Verify CFBundleIdentifier and CFBundleShortVersionString.
    let plist = staged_app.join("Contents/Info.plist");
    let bundle_id = read_plist_string(&plist, "CFBundleIdentifier");
    let bundle_version = read_plist_string(&plist, "CFBundleShortVersionString");
    if bundle_id.as_deref() != Some(APP_BUNDLE_ID) || bundle_version.as_deref() != Some(expected_version) {
        return Err("Downloaded app failed bundle identity verification".to_string());
    }

    // LaunchServices refuses an app that needs a newer macOS, and by then the
    // running one would already be gone.
    if let Some(minimum) = read_plist_string(&plist, "LSMinimumSystemVersion") {
        let os = macos_utils::os::OperatingSystemVersion::get();
        if !meets_minimum_os(&minimum, os.major() as i64, os.minor() as i64) {
            return Err(format!("This version needs macOS {minimum} or later"));
        }
    }

    // Verify code signature (passes for both Developer ID and ad-hoc signed builds).
    if !run_tool(
        "/usr/bin/codesign",
        &["--verify", "--deep", "--strict", staged_app.to_string_lossy().as_ref()],
    ) {
        return Err("Downloaded app failed signature verification".to_string());
    }

    // Clear quarantine flag so Gatekeeper does not block relaunching the verified bundle.
    let _ = run_tool(
        "/usr/bin/xattr",
        &["-dr", "com.apple.quarantine", staged_app.to_string_lossy().as_ref()],
    );

    // AGENTS.md invariant: only restart the IME helper when its FastabCodeDigest changed,
    // so open Otty/Ghostty/Kitty windows keep their live IMK connections across updates.
    let old_ime_plist = target_app.join("Contents/Helpers/FastabInputMethod.app/Contents/Info.plist");
    let new_ime_plist = staged_app.join("Contents/Helpers/FastabInputMethod.app/Contents/Info.plist");
    let old_digest = read_plist_string(&old_ime_plist, "FastabCodeDigest");
    let new_digest = read_plist_string(&new_ime_plist, "FastabCodeDigest");
    let restart_ime = !matches!((old_digest, new_digest), (Some(a), Some(b)) if !a.is_empty() && a == b);

    Ok(StagedApp {
        staging_dir: staging_dir.to_path_buf(),
        app_path: staged_app,
        target_app: target_app.to_path_buf(),
        restart_ime,
    })
}

#[cfg(target_os = "macos")]
fn read_plist_string(plist: &std::path::Path, key: &str) -> Option<String> {
    let output = std::process::Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-", &plist.to_string_lossy()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

#[cfg(target_os = "macos")]
fn run_tool(tool: &str, args: &[&str]) -> bool {
    std::process::Command::new(tool)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Spawns a detached shell helper that waits for the running app processes to
/// exit, swaps the staged `.app` bundle into place atomically (rolling back on
/// failure), and launches the updated app.
#[cfg(target_os = "macos")]
pub fn spawn_swap_and_relaunch(staged: &StagedApp, wait_pids: &[u32]) -> Result<(), String> {
    let pids = wait_pids.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
    let restart_ime = if staged.restart_ime { "1" } else { "0" };
    // $0 = space-separated PIDs to wait for
    // $1 = target app path
    // $2 = staged new app path
    // $3 = staging parent dir to clean up
    // $4 = "1" to stop old IME helper, "0" to preserve it
    let script = r#"
for pid in $0; do
    i=0
    while kill -0 "$pid" 2>/dev/null && [ "$i" -lt 100 ]; do
        sleep 0.2
        i=$((i + 1))
    done
done
if [ "$4" = "1" ]; then
    pkill -x fastab_input_method 2>/dev/null || true
    i=0
    while pgrep -x fastab_input_method >/dev/null 2>&1 && [ "$i" -lt 25 ]; do
        sleep 0.2
        i=$((i + 1))
    done
fi
old="$1.old-$$"
if mv "$1" "$old" && mv "$2" "$1"; then
    rm -rf "$old"
else
    [ -d "$old" ] && mv "$old" "$1"
fi
rm -rf "$3"
open "$1"
"#;

    info!(
        target = %staged.target_app.display(),
        staged = %staged.app_path.display(),
        restart_ime = staged.restart_ime,
        %pids,
        "Spawning atomic bundle swap and relaunch helper"
    );

    std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .arg(pids)
        .arg(&staged.target_app)
        .arg(&staged.app_path)
        .arg(&staged.staging_dir)
        .arg(restart_ime)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|err| format!("Failed to start update installer: {err}"))?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn spawn_swap_and_relaunch(_staged: &StagedApp, _wait_pids: &[u32]) -> Result<(), String> {
    Err("In-app updates are only supported on macOS".to_string())
}

/// Reads the live desktop app PID from its `desktop.running` marker if present.
pub fn desktop_running_pid() -> Option<u32> {
    let path = fastab_util::directories::desktop_running_marker_path().ok()?;
    let text = std::fs::read_to_string(path).ok()?;
    text.trim().parse::<u32>().ok().filter(|&pid| pid > 1)
}

/// Starts the lightweight background update checker in the desktop daemon.
///
/// Runs 15 seconds after startup and then every 3 hours. Only performs a
/// network request when automatic checks are enabled and the configured
/// interval has elapsed. Opens Settings on the Updates tab only when a newer,
/// non-skipped version is found.
pub fn start_automatic_checks(proxy: EventLoopProxy) {
    tokio::spawn(async move {
        tokio::time::sleep(BACKGROUND_START_DELAY).await;
        loop {
            if is_check_due() {
                match fetch_latest_release().await {
                    Ok(release) => {
                        record_last_check();
                        info!(latest = %release.version, current = current_version(), "Background update check complete");
                        let skipped = skipped_version().is_some_and(|v| v == release.version);
                        if is_newer(&release.version, current_version()) && !skipped {
                            let _ = proxy.send_event(Event::WindowEvent {
                                window_id: DASHBOARD_ID,
                                window_event: WindowEvent::Batch(vec![
                                    WindowEvent::NavigateRelative {
                                        path: "/updates?check=1".into(),
                                    },
                                    WindowEvent::Show,
                                ]),
                            });
                        }
                    },
                    Err(err) => {
                        warn!(%err, "Background update check failed");
                    },
                }
            }
            tokio::time::sleep(BACKGROUND_POLL_INTERVAL).await;
        }
    });
}

/// Triggers an update check from the tray, menu bar, or CLI IPC.
///
/// When `interactive` is true, opens Settings directly to the Updates tab and
/// starts a live check there so the user sees progress, release notes, and
/// one-click install.
pub fn trigger_check(proxy: &EventLoopProxy, interactive: bool) -> bool {
    if interactive {
        return proxy
            .send_event(Event::WindowEvent {
                window_id: DASHBOARD_ID,
                window_event: WindowEvent::Batch(vec![
                    WindowEvent::NavigateRelative {
                        path: "/updates?check=1".into(),
                    },
                    WindowEvent::Show,
                ]),
            })
            .is_ok();
    }
    let proxy = proxy.clone();
    tokio::spawn(async move {
        if let Ok(release) = fetch_latest_release().await {
            record_last_check();
            let skipped = skipped_version().is_some_and(|v| v == release.version);
            if is_newer(&release.version, current_version()) && !skipped {
                let _ = proxy.send_event(Event::WindowEvent {
                    window_id: DASHBOARD_ID,
                    window_event: WindowEvent::Batch(vec![
                        WindowEvent::NavigateRelative {
                            path: "/updates?check=1".into(),
                        },
                        WindowEvent::Show,
                    ]),
                });
            }
        }
    });
    true
}

/// Formats a byte count in megabytes (e.g. `"14.2 MB"`).
pub fn format_megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    format!("{mb:.1} MB")
}

/// Formats a Unix timestamp (seconds) as a readable local date/time string.
pub fn format_check_time(unix_secs: i64, zh: bool) -> String {
    let Ok(dt) = time::OffsetDateTime::from_unix_timestamp(unix_secs) else {
        return String::new();
    };
    let local = time::UtcOffset::current_local_offset().map_or(dt, |off| dt.to_offset(off));
    if zh {
        format!(
            "{:04}年{:02}月{:02}日 {:02}:{:02}",
            local.year(),
            u8::from(local.month()),
            local.day(),
            local.hour(),
            local.minute()
        )
    } else {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            local.year(),
            u8::from(local.month()),
            local.day(),
            local.hour(),
            local.minute()
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn semver_comparison_handles_stable_and_prereleases() {
        assert!(is_newer("0.0.28", "0.0.27"));
        assert!(is_newer("v0.0.28", "0.0.27"));
        assert!(is_newer("0.0.27", "0.0.27-beta.4"));
        assert!(is_newer("0.0.27-beta.5", "0.0.27-beta.4"));
        assert!(!is_newer("0.0.27-beta.4", "0.0.27-beta.4"));
        assert!(!is_newer("0.0.27-beta.4", "0.0.27"));
        assert!(!is_newer("0.0.26", "0.0.27"));
        assert!(is_newer("1.2", "1.1"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_update_that_needs_a_newer_macos_is_refused() {
        assert!(meets_minimum_os("13.0", 13, 0));
        assert!(meets_minimum_os("13.0", 27, 3));
        assert!(meets_minimum_os("13", 13, 5));
        assert!(!meets_minimum_os("13.0", 12, 7));
        assert!(!meets_minimum_os("14.2", 14, 1));
        assert!(meets_minimum_os("", 12, 0));
    }

    #[test]
    fn highest_release_skips_drafts_and_respects_prerelease_flag() {
        let list = vec![
            json!({
                "tag_name": "v0.0.29",
                "draft": true,
                "prerelease": false,
                "html_url": "https://example.com/29",
                "body": "- draft",
                "assets": [{ "name": "Fastab-0.0.29-arm64.dmg", "browser_download_url": "https://example.com/29.dmg", "size": 100 }]
            }),
            json!({
                "tag_name": "v0.0.28-beta.1",
                "draft": false,
                "prerelease": true,
                "html_url": "https://example.com/28b1",
                "body": "- beta fix",
                "assets": [{ "name": "Fastab-0.0.28-beta.1-arm64.dmg", "browser_download_url": "https://example.com/28b1.dmg", "size": 200 }]
            }),
            json!({
                "tag_name": "v0.0.27",
                "draft": false,
                "prerelease": false,
                "html_url": "https://example.com/27",
                "body": "- stable",
                "assets": [{ "name": "Fastab-arm64.dmg", "browser_download_url": "https://example.com/27.dmg", "size": 300 }]
            }),
        ];

        let stable = select_highest_release(&list, false).expect("stable release");
        assert_eq!(stable.version, "0.0.27");
        assert_eq!(stable.asset_name, "Fastab-arm64.dmg");

        let beta = select_highest_release(&list, true).expect("beta release");
        assert_eq!(beta.version, "0.0.28-beta.1");
        assert_eq!(beta.asset_name, "Fastab-0.0.28-beta.1-arm64.dmg");
    }

    #[test]
    fn another_products_releases_are_never_offered() {
        let release = |tag: &str, asset: &str| {
            json!({
                "tag_name": tag,
                "draft": false,
                "prerelease": true,
                "html_url": "https://example.com",
                "assets": [{ "name": asset, "browser_download_url": "https://example.com/a.dmg", "size": 1 }]
            })
        };
        let list = [
            release("v3.0.0-beta.15", "Easy-Complete-3.0.0-beta.15-arm64.dmg"),
            release("v2.0.0-beta.1", "Fastab-2.0.0-beta.1-arm64.dmg"),
        ];
        let best = select_highest_release(&list, true).expect("a Fastab release");
        assert_eq!(best.version, "2.0.0-beta.1");
    }

    #[test]
    fn release_notes_parser_supports_localized_and_changelog_formats() {
        let sniplite_style =
            "### What's new\n- Faster startup\n- Lower memory\n\n### 更新内容\n- 启动更快\n- 内存更低\n";
        assert_eq!(
            parse_release_notes(sniplite_style, false),
            vec!["Faster startup", "Lower memory"]
        );
        assert_eq!(parse_release_notes(sniplite_style, true), vec!["启动更快", "内存更低"]);

        let fastab_style =
            "- Reduced fterm memory under 2 MB\n- Faster shell init\n\n---\n\n### Install\n\n1. Download DMG\n";
        assert_eq!(
            parse_release_notes(fastab_style, false),
            vec!["Reduced fterm memory under 2 MB", "Faster shell init"]
        );
    }

    #[test]
    fn update_intervals_match_expected_durations() {
        assert_eq!(update_interval_seconds("daily"), 20 * 3600);
        assert_eq!(update_interval_seconds("weekly"), 6 * 86400 + 12 * 3600);
        assert_eq!(update_interval_seconds("monthly"), 29 * 86400);
        assert_eq!(update_interval_seconds("unknown"), 20 * 3600);
    }
}
