use std::ffi::CStr;
use std::path::{Path, PathBuf};

use fastab_util::consts::{APP_BUNDLE_ID, APP_PROCESS_NAME};
use fastab_util::directories;
use fastab_util::macos::BUNDLE_CONTENTS_MACOS_PATH;
use tokio::fs;
use tracing::{error, warn};

use crate::Error;

async fn remove_in_dir_with_prefix_unless(dir: &Path, prefix: &str, unless: impl Fn(&str) -> bool) {
    if let Ok(mut entries) = fs::read_dir(dir).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            if let Some(name) = entry.file_name().to_str() {
                if name.starts_with(prefix) && !unless(name) {
                    fs::remove_file(entry.path()).await.ok();
                    fs::remove_dir_all(entry.path()).await.ok();
                }
            }
        }
    }
}

#[allow(unused_variables)]
pub(crate) async fn uninstall_desktop(ctx: &fastab_os_shim::Context) -> Result<(), Error> {
    // SMAppService.mainAppService belongs to Fastab.app. Unregister while the
    // bundle is still on disk — `scripts/uninstall.sh` already does this via
    // `fastab --unregister-login-item`. `ftab uninstall` and the tray used to
    // skip it, so login would relaunch a deleted app.
    unregister_fastab_login_item().await;

    // Remove Fastab's own leftover LaunchAgent only. Amazon Q / Easy Complete
    // / Fig agents stay on disk for dual-install.
    if let Ok(home) = directories::home_dir() {
        let launch_agents = home.join("Library").join("LaunchAgents");
        remove_in_dir_with_prefix_unless(&launch_agents, "app.fastab", |_| false).await;
    } else {
        warn!("Could not find home directory");
    }

    tokio::process::Command::new("defaults")
        .args(["delete", APP_BUNDLE_ID])
        .output()
        .await
        .map_err(|err| warn!("Failed to delete defaults: {err}"))
        .ok();
    tokio::process::Command::new("defaults")
        .args(["delete", &format!("{APP_BUNDLE_ID}.inputmethod")])
        .output()
        .await
        .ok();

    if let Ok(dir) = directories::sockets_dir() {
        fs::remove_dir_all(&dir).await.ok();
    }
    if let Ok(dir) = directories::logs_dir() {
        fs::remove_dir_all(&dir).await.ok();
    }

    tokio::process::Command::new("tccutil")
        .args(["reset", "Accessibility", APP_BUNDLE_ID])
        .output()
        .await
        .ok();

    uninstall_terminal_integrations().await;

    // Delete data dir
    if let Ok(fig_data_dir) = directories::fig_data_dir() {
        let state = fastab_settings::state::get_string("anonymousId").unwrap_or_default();

        for file in std::fs::read_dir(fig_data_dir).ok().into_iter().flatten().flatten() {
            if let Some(file_name) = file.file_name().to_str() {
                if file_name == "credentials.json" {
                } else if file_name == "state.json" {
                    std::fs::write(file.path(), serde_json::json!({ "anonymousId": state }).to_string())
                        .map_err(|err| warn!("Failed to write state.json: {err}"))
                        .ok();
                } else if let Ok(metadata) = file.metadata() {
                    if metadata.is_dir() {
                        fs::remove_dir_all(file.path())
                            .await
                            .map_err(|err| warn!("Failed to remove data dir: {err}"))
                            .ok();
                    } else {
                        fs::remove_file(file.path())
                            .await
                            .map_err(|err| warn!("Failed to remove data dir: {err}"))
                            .ok();
                    }
                }
            }
        }
    }

    let app_path = fastab_util::app_bundle_path();
    if app_path.exists() {
        fs::remove_dir_all(&app_path)
            .await
            .map_err(|err| warn!("Failed to remove {app_path:?}: {err}"))
            .ok();
    }

    Ok(())
}

async fn unregister_fastab_login_item() {
    if let Some(desktop) = login_item_unregister_binary(&fastab_util::app_bundle_path()) {
        match tokio::process::Command::new(&desktop)
            .arg("--unregister-login-item")
            .output()
            .await
        {
            Ok(out) if out.status.success() => {},
            Ok(out) => warn!(
                status = ?out.status,
                "desktop --unregister-login-item failed"
            ),
            Err(err) => warn!(%err, "failed to spawn desktop --unregister-login-item"),
        }
    }
    if let Err(err) = fastab_integrations::login_item::set_enabled(false) {
        warn!(%err, "failed to unregister Fastab login item in-process");
    }
}

fn login_item_unregister_binary(app_path: &Path) -> Option<PathBuf> {
    let desktop = app_path.join(BUNDLE_CONTENTS_MACOS_PATH).join(APP_PROCESS_NAME);
    desktop.is_file().then_some(desktop)
}

#[allow(clippy::unused_async)]
pub async fn uninstall_terminal_integrations() {
    // Fastab does not install iTerm / Hyper / Kitty / VS Code plugins, and
    // those shared Fig filenames belong to Easy Complete / Fig / Amazon Q.
}

pub fn install(src: impl AsRef<CStr>, dst: impl AsRef<CStr>, same_bundle_name: bool) -> Result<(), Error> {
    // We want to swap the app bundles, like sparkle does
    // https://github.com/sparkle-project/Sparkle/blob/863f85b5f5398c03553f2544668b95816b2860db/Sparkle/SUFileManager.m#L235
    let status = unsafe {
        libc::renamex_np(
            src.as_ref().as_ptr(),
            dst.as_ref().as_ptr(),
            if same_bundle_name { libc::RENAME_SWAP } else { 0 },
        )
    };

    if status != 0 {
        let err = std::io::Error::last_os_error();

        error!(%err, "failed to swap app bundle");

        if matches!(err.kind(), std::io::ErrorKind::PermissionDenied) {
            return Err(Error::UpdateFailed(
                "Failed to swap app bundle due to permission denied. Try restarting the app.".into(),
            ));
        } else {
            return Err(Error::UpdateFailed(format!("Failed to swap app bundle: {err}")));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_item_unregister_uses_the_fastab_desktop_binary() {
        assert_eq!(APP_PROCESS_NAME, "fastab");
        assert_eq!(APP_BUNDLE_ID, "app.fastab");
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join("Fastab.app");
        let macos = app.join(BUNDLE_CONTENTS_MACOS_PATH);
        std::fs::create_dir_all(&macos).unwrap();
        assert_eq!(login_item_unregister_binary(&app), None);
        let desktop = macos.join(APP_PROCESS_NAME);
        std::fs::write(&desktop, b"").unwrap();
        assert_eq!(login_item_unregister_binary(&app), Some(desktop));
    }
}
