use std::sync::Arc;

use fastab_integrations::Integration;
use fastab_integrations::ssh::SshIntegration;
use fastab_os_shim::Context;
#[cfg(target_os = "macos")]
use fastab_util::directories::fig_data_dir;
#[cfg(target_os = "macos")]
use macos_utils::bundle::get_bundle_path_for_executable;
use semver::Version;
use tracing::error;

#[allow(unused_imports)]
use crate::utils::is_cargo_debug_build;

const PREVIOUS_VERSION_KEY: &str = "desktop.versionAtPreviousLaunch";

#[cfg(target_os = "macos")]
const MIGRATED_KEY: &str = "desktop.migratedFromFig";

/// Tracks whether macOS has ever actually granted us Accessibility, so a grant that silently stops
/// working can be told apart from one that was never given.
#[cfg(target_os = "macos")]
const ACCESSIBILITY_GRANTED_KEY: &str = "desktop.accessibilityGranted";

/// Notes that macOS has actually granted Accessibility. Idempotent, and safe to call from the
/// runtime permission-change handler as well as at launch.
#[cfg(target_os = "macos")]
pub fn record_accessibility_grant() {
    use tracing::warn;

    if fastab_settings::state::get_bool_or(ACCESSIBILITY_GRANTED_KEY, false) {
        return;
    }

    if let Err(err) = fastab_settings::state::set_value(ACCESSIBILITY_GRANTED_KEY, true) {
        warn!(%err, "Failed to record Accessibility grant");
    }
}

/// Replacing the app bundle invalidates its TCC entry while leaving the checkbox in System Settings
/// ticked, so a reinstall can leave autocomplete inert with nothing to indicate why. The
/// once-per-version install script never re-runs for a same-version reinstall, so this check has to
/// live outside it and run on every launch.
///
/// A grant that silently stops working is surfaced in the tray. System Settings
/// is opened only when the user clicks Grant on the settings page.
#[cfg(target_os = "macos")]
fn reconcile_accessibility_permission() {
    use macos_utils::accessibility::accessibility_is_enabled;
    use tracing::{info, warn};

    let enabled = accessibility_is_enabled();
    let previously_granted = fastab_settings::state::get_bool_or(ACCESSIBILITY_GRANTED_KEY, false);

    if enabled {
        record_accessibility_grant();
        return;
    }

    if previously_granted {
        info!("Accessibility permission was granted before but is no longer in effect");
        if let Err(err) = fastab_settings::state::set_value(ACCESSIBILITY_GRANTED_KEY, false) {
            warn!(%err, "Failed to clear Accessibility grant");
        }
    }
}

/// Run items at launch
#[allow(unused_variables)]
pub async fn run_install(
    ctx: Arc<Context>,
    ignore_immediate_update: bool,
    prompt_for_permissions: bool,
    is_startup: bool,
) {
    #[cfg(target_os = "macos")]
    {
        initialize_fig_dir(&fastab_os_shim::Env::new()).await.ok();

        if fastab_util::directories::home_dir()
            .map(|home| home.join("Library/Application Support/fig/credentials.json"))
            .is_ok_and(|path| path.exists())
            && !fastab_settings::state::get_bool_or(MIGRATED_KEY, false)
        {
            fastab_settings::state::set_value(MIGRATED_KEY, true).ok();
            // fastab_telemetry removed
        }
    }

    #[cfg(target_os = "macos")]
    let should_run_macos_install = should_run_install_script();

    // Runs on every launch, unlike the once-per-version install script below.
    #[cfg(target_os = "macos")]
    reconcile_accessibility_permission();

    #[cfg(target_os = "macos")]
    if should_run_macos_install {
        // First run (no previous_version) = fresh install; otherwise = update.
        if previous_version().is_none() {
            fastab_telemetry::track("app_installed");
        } else {
            fastab_telemetry::track_with_props(
                "app_updated",
                serde_json::json!({
                    "previous_version": previous_version().map(|v| v.to_string()).unwrap_or_default(),
                }),
            );
        }
    }

    // is_startup distinguishes login-item/LaunchAgent launches from manual opens,
    // so crash-loop restarts don't inflate "user opened the app" numbers.
    fastab_telemetry::track_with_props("app_opened", serde_json::json!({ "is_startup": is_startup }));

    if let Err(err) = set_previous_version(current_version()) {
        error!(%err, "Failed to set previous version");
    }

    // App updates are handled by Sparkle on macOS release builds.

    // update ssh integration
    if let Ok(ssh_integration) = SshIntegration::new() {
        if let Err(err) = ssh_integration.reinstall().await {
            error!(%err, "Failed updating ssh integration");
        }
    }
}

/// Symlink, and overwrite if it already exists and is invalid or not a symlink
#[cfg(target_os = "macos")]
async fn symlink(src: impl AsRef<std::path::Path>, dst: impl AsRef<std::path::Path>) -> Result<(), std::io::Error> {
    use std::io::ErrorKind;

    let src = src.as_ref();
    let dst = dst.as_ref();

    // Check if the link already exists
    match tokio::fs::symlink_metadata(dst).await {
        Ok(metadata) => {
            // If it's a symlink, check if it points to the right place
            if metadata.file_type().is_symlink() {
                if let Ok(read_link) = tokio::fs::read_link(dst).await {
                    if read_link == src {
                        return Ok(());
                    }
                }
            }

            // If it's not a symlink or it points to the wrong place, delete it
            tokio::fs::remove_file(dst).await?;
        },
        Err(err) if err.kind() == ErrorKind::NotFound => {},
        Err(err) => return Err(err),
    }

    // Create the symlink
    tokio::fs::symlink(src, dst).await
}

/// Leave unrelated PTY executables and links intact when the short name collides.
#[cfg(target_os = "macos")]
async fn symlink_pty(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    match tokio::fs::symlink_metadata(dst).await {
        Ok(metadata) => {
            let owned = if metadata.file_type().is_symlink() {
                let target = tokio::fs::read_link(dst).await?;
                let target = if target.is_absolute() {
                    target
                } else {
                    dst.parent().unwrap_or_else(|| std::path::Path::new("")).join(target)
                };
                fastab_util::is_fastab_pty_path(&target)
            } else {
                metadata.is_file()
                    && fastab_util::Shell::all().iter().any(|shell| {
                        dst.file_name().is_some_and(|name| {
                            name == std::ffi::OsStr::new(&format!("{shell} ({})", fastab_util::LEGACY_PTY_BINARY_NAME))
                        })
                    })
            };
            if !owned {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "PTY path belongs to another executable",
                ));
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {},
        Err(err) => return Err(err),
    }
    let staged = dst.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
    tokio::fs::symlink(src, &staged).await?;
    if let Err(err) = tokio::fs::rename(&staged, dst).await {
        let _ = tokio::fs::remove_file(&staged).await;
        return Err(err);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn file_sha256(path: &std::path::Path) -> std::io::Result<[u8; 32]> {
    use std::io::Read;

    use sha2::{Digest, Sha256};

    let mut file = std::fs::File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 64 * 1024].into_boxed_slice();
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(digest.finalize().into());
        }
        digest.update(&buffer[..read]);
    }
}

#[cfg(target_os = "macos")]
pub async fn initialize_fig_dir(env: &fastab_os_shim::Env) -> anyhow::Result<()> {
    use std::fs;

    use fastab_integrations::shell::ShellExt;
    use fastab_util::Shell;
    use fastab_util::consts::{CLI_BINARY_NAME, LEGACY_PTY_BINARY_NAME, PTY_BINARY_NAME};

    let local_bin = fastab_util::directories::home_local_bin()?;
    if let Err(err) = fs::create_dir_all(&local_bin) {
        error!(%err, "Failed to create {local_bin:?}");
    }

    // Install figterm to ~/.local/bin
    match get_bundle_path_for_executable(PTY_BINARY_NAME) {
        Some(pty_path) => {
            for name in [PTY_BINARY_NAME, LEGACY_PTY_BINARY_NAME] {
                if let Err(err) = symlink_pty(&pty_path, &local_bin.join(name)).await {
                    error!(%err, "Failed to symlink for {name}: {pty_path:?}");
                }
            }

            let hash_path = pty_path.clone();
            let bundle_hash = tokio::task::spawn_blocking(move || file_sha256(&hash_path))
                .await
                .ok()
                .and_then(Result::ok);
            for shell in Shell::all() {
                // Atomic replacement preserves the old mapped copy and cached
                // Q_TERM_PATH values remain usable throughout the upgrade.
                let legacy_wrapper = local_bin.join(format!("{shell} ({LEGACY_PTY_BINARY_NAME})"));
                if let Err(err) = symlink_pty(&pty_path, &legacy_wrapper).await {
                    error!(%err, "Failed to symlink legacy PTY wrapper");
                }
                let pty_shell_cpy = local_bin.join(format!("{shell} ({PTY_BINARY_NAME})"));
                let pty_path = pty_path.clone();

                tokio::spawn(async move {
                    // Version numbers may be reused in development. Compare a
                    // fixed-buffer digest, with the bundled hash shared by all shells.
                    if let Some(bundled) = bundle_hash {
                        let hash_path = pty_shell_cpy.clone();
                        let installed = tokio::task::spawn_blocking(move || file_sha256(&hash_path))
                            .await
                            .ok()
                            .and_then(Result::ok);
                        if installed == Some(bundled) {
                            return;
                        }
                    }

                    let staged = pty_shell_cpy.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
                    let result = async {
                        tokio::fs::copy(&pty_path, &staged).await?;
                        tokio::fs::rename(&staged, &pty_shell_cpy).await
                    }
                    .await;
                    if let Err(err) = result {
                        let _ = tokio::fs::remove_file(&staged).await;
                        error!(%err, "Failed to copy {PTY_BINARY_NAME} to {}", pty_shell_cpy.display());
                    }
                });
            }
        },
        None => error!("Failed to find {PTY_BINARY_NAME} in bundle"),
    }

    // install the cli to ~/.local/bin
    match get_bundle_path_for_executable(CLI_BINARY_NAME) {
        Some(fastab_cli_path) => {
            let dest = local_bin.join(CLI_BINARY_NAME);
            if let Err(err) = symlink(&fastab_cli_path, dest).await {
                error!(%err, "Failed to symlink {CLI_BINARY_NAME}");
            }
        },
        None => error!("Failed to find {CLI_BINARY_NAME} in bundle"),
    }

    // Init the shell directory
    std::fs::create_dir(fig_data_dir()?.join("shell")).ok();
    for shell in fastab_util::Shell::all().iter() {
        for script_integration in shell.get_script_integrations().unwrap_or_default() {
            if let Err(err) = script_integration.install().await {
                error!(%err, "Failed installing shell integration {}", script_integration.describe());
            }
        }

        for shell_integration in shell.get_shell_integrations(env).unwrap_or_default() {
            if let Err(err) = shell_integration.migrate().await {
                error!(%err, "Failed installing shell integration {}", shell_integration.describe());
            }
        }
    }

    Ok(())
}

#[cfg(target_os = "macos")]
fn should_run_install_script() -> bool {
    let current_version = current_version();
    let previous_version = match previous_version() {
        Some(previous_version) => previous_version,
        None => return true,
    };

    !is_cargo_debug_build() && current_version > previous_version
}

/// The current version of the desktop app
fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap()
}

/// The previous version of the desktop app stored in local state
#[cfg(target_os = "macos")]
fn previous_version() -> Option<Version> {
    fastab_settings::state::get_string(PREVIOUS_VERSION_KEY)
        .ok()
        .flatten()
        .and_then(|ref v| Version::parse(v).ok())
}

fn set_previous_version(version: Version) -> anyhow::Result<()> {
    fastab_settings::state::set_value(PREVIOUS_VERSION_KEY, version.to_string())?;
    Ok(())
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_current_version() {
        current_version();
    }

    #[test]
    fn launch_does_not_open_the_accessibility_pane() {
        let production = include_str!("install.rs")
            .rsplit_once("mod test {")
            .map(|(src, _)| src)
            .expect("production source");
        assert!(
            !production.contains("prompt_for_accessibility"),
            "launch must not raise the system TCC sheet"
        );
        assert!(
            !production.contains("open_accessibility"),
            "launch must not open System Settings"
        );
        assert!(
            !production.contains("begin_accessibility_guide"),
            "launch must not start the Accessibility guide"
        );
        assert!(
            !production.contains("input_method.install"),
            "launch must not install the optional input method or open Keyboard settings"
        );
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn test_symlink() {
        use tempfile::tempdir;

        let tmp_dir = tempdir().unwrap();
        let tmp_dir = tmp_dir.path();

        // folders
        let src_dir_1 = tmp_dir.join("dir_1");
        let src_dir_2 = tmp_dir.join("dir_2");
        let dst_dir = tmp_dir.join("dst");

        std::fs::create_dir_all(&src_dir_1).unwrap();
        std::fs::create_dir_all(&src_dir_2).unwrap();

        // Check that a new symlink is created
        assert!(!dst_dir.exists());
        symlink(&src_dir_1, &dst_dir).await.unwrap();
        assert!(dst_dir.exists());
        assert_eq!(dst_dir.read_link().unwrap(), src_dir_1);

        // Check that the symlink is updated
        symlink(&src_dir_2, &dst_dir).await.unwrap();
        assert!(dst_dir.exists());
        assert_eq!(dst_dir.read_link().unwrap(), src_dir_2);

        // files
        let src_file_1 = src_dir_1.join("file_1");
        let src_file_2 = src_dir_2.join("file_2");
        let dst_file = dst_dir.join("file");

        std::fs::write(&src_file_1, "content 1").unwrap();
        std::fs::write(&src_file_2, "content 2").unwrap();

        // Check that a new symlink is created
        assert!(!dst_file.exists());
        symlink(&src_file_1, &dst_file).await.unwrap();
        assert!(dst_file.exists());
        assert_eq!(std::fs::read_to_string(&dst_file).unwrap(), "content 1");

        // Check that the symlink is updated
        symlink(&src_file_2, &dst_file).await.unwrap();
        assert!(dst_file.exists());
        assert_eq!(std::fs::read_to_string(&dst_file).unwrap(), "content 2");

        let pty = tmp_dir.join("Fastab.app/Contents/MacOS/fterm");
        std::fs::create_dir_all(pty.parent().unwrap()).unwrap();
        std::fs::write(&pty, "new PTY").unwrap();
        let pty_link = tmp_dir.join("fterm");
        std::fs::write(&pty_link, "foreign tool").unwrap();
        assert_eq!(
            symlink_pty(&pty, &pty_link).await.unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read_to_string(&pty_link).unwrap(), "foreign tool");
        std::fs::remove_file(&pty_link).unwrap();
        std::os::unix::fs::symlink(&src_file_1, &pty_link).unwrap();
        assert_eq!(
            symlink_pty(&pty, &pty_link).await.unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read_link(&pty_link).unwrap(), src_file_1);
        std::fs::remove_file(&pty_link).unwrap();
        let old_pty = tmp_dir.join("Fastab.app/Contents/MacOS/fastabterm");
        std::os::unix::fs::symlink(&old_pty, &pty_link).unwrap();
        symlink_pty(&pty, &pty_link).await.unwrap();
        assert_eq!(std::fs::read_link(&pty_link).unwrap(), pty);

        let old_wrapper = tmp_dir.join("zsh (fastabterm)");
        std::fs::write(&old_wrapper, "old PTY copy").unwrap();
        let mapped_copy = std::fs::File::open(&old_wrapper).unwrap();
        symlink_pty(&pty, &old_wrapper).await.unwrap();
        assert_eq!(std::fs::read_to_string(&old_wrapper).unwrap(), "new PTY");
        // Atomic replacement keeps an already-open old inode alive.
        assert_eq!(std::io::read_to_string(mapped_copy).unwrap(), "old PTY copy");
    }
}
