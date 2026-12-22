use std::convert::TryInto;
use std::fmt::Display;
use std::path::PathBuf;

use camino::Utf8PathBuf;
use fastab_os_shim::{Context, EnvProvider, FsProvider, Os, PlatformProvider};
use thiserror::Error;
use time::OffsetDateTime;

use crate::RUNTIME_DIR_NAME;
use crate::env_var::{Q_BUNDLE_METADATA_PATH, Q_PARENT};
use crate::system_info::{in_cloudshell, is_remote};
use crate::{BACKUP_DIR_NAME, DATA_DIR_NAME, TAURI_PRODUCT_NAME};

macro_rules! utf8_dir {
    ($name:ident, $($arg:ident: $type:ty),*) => {
        paste::paste! {
            pub fn [<$name _utf8>]($($arg: $type),*) -> Result<Utf8PathBuf> {
                Ok($name($($arg),*)?.try_into()?)
            }
        }
    };
    ($name:ident) => {
        utf8_dir!($name,);
    };
}

#[derive(Debug, Error)]
pub enum DirectoryError {
    #[error("home directory not found")]
    NoHomeDirectory,
    #[error("runtime directory not found: neither XDG_RUNTIME_DIR nor TMPDIR were found")]
    NoRuntimeDirectory,
    #[error("non absolute path: {0:?}")]
    NonAbsolutePath(PathBuf),
    #[error("unsupported platform: {0:?}")]
    UnsupportedOs(Os),
    #[error("IO Error: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    TimeFormat(#[from] time::error::Format),
    #[error(transparent)]
    Utf8FromPath(#[from] camino::FromPathError),
    #[error(transparent)]
    Utf8FromPathBuf(#[from] camino::FromPathBufError),
    #[error(transparent)]
    FromVecWithNul(#[from] std::ffi::FromVecWithNulError),
    #[error(transparent)]
    IntoString(#[from] std::ffi::IntoStringError),
    #[error("{Q_PARENT} env variable not set")]
    QParentNotSet,
}

type Result<T, E = DirectoryError> = std::result::Result<T, E>;

/// The directory of the users home
///
/// - Linux: /home/Alice
/// - MacOS: /Users/Alice
/// - Windows: C:\Users\Alice
pub fn home_dir() -> Result<PathBuf> {
    dirs::home_dir().ok_or(DirectoryError::NoHomeDirectory)
}

/// The directory of the users `$HOME/.local/bin` directory
///
/// MacOS and Linux path: `$HOME/.local/bin``
pub fn home_local_bin() -> Result<PathBuf> {
    let mut path = home_dir()?;
    path.push(".local/bin");
    Ok(path)
}

/// The config directory
///
/// - Linux: `$XDG_CONFIG_HOME` or `$HOME/.config`
/// - MacOS: `$HOME/Library/Application Support`
/// - Windows: `{FOLDERID_RoamingAppData}`
pub fn config_dir() -> Result<PathBuf> {
    dirs::config_dir().ok_or(DirectoryError::NoHomeDirectory)
}

/// Amazon Q / CodeWhisperer's data directory. Fastab is a sibling product and
/// never reads, writes, migrates, or deletes this tree.
///
/// - MacOS: `$HOME/Library/Application Support/codewhisperer`
pub fn old_fig_data_dir() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .ok_or(DirectoryError::NoHomeDirectory)?
        .join("codewhisperer"))
}

/// Easy Complete's data directory. Fastab is a sibling product and never
/// reads, writes, or migrates this tree.
pub fn previous_product_data_dir() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .ok_or(DirectoryError::NoHomeDirectory)?
        .join("easy-complete"))
}

/// The q data directory
///
/// - Linux: `$XDG_DATA_HOME/{data_dir}` or `$HOME/.local/share/{data_dir}`
/// - MacOS: `$HOME/Library/Application Support/{data_dir}`
/// - Windows: `%LOCALAPPDATA%\{data_dir}`
pub fn fig_data_dir() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .ok_or(DirectoryError::NoHomeDirectory)?
        .join(DATA_DIR_NAME))
}

pub fn fig_data_dir_ctx(fs: &impl FsProvider) -> Result<PathBuf> {
    Ok(fs.fs().chroot_path(fig_data_dir()?))
}

/// The q cache directory
///
/// - Linux: `$XDG_CACHE_HOME/{data_dir}` or `$HOME/.cache/{data_dir}`
/// - MacOS: `$HOME/Library/Caches/{data_dir}`
/// - Windows: `%LOCALAPPDATA%\{data_dir}\cache`
pub fn cache_dir() -> Result<PathBuf> {
    Ok(dirs::cache_dir()
        .ok_or(DirectoryError::NoHomeDirectory)?
        .join(DATA_DIR_NAME))
}

/// Get the macos tempdir from the `confstr` function
///
/// See: <https://man7.org/linux/man-pages/man3/confstr.3.html>
fn macos_tempdir() -> Result<PathBuf> {
    let len = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, std::ptr::null::<i8>().cast_mut(), 0) };
    let mut buf: Vec<u8> = vec![0; len];
    unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, buf.as_mut_ptr().cast(), buf.len()) };
    let c_string = std::ffi::CString::from_vec_with_nul(buf)?;
    let str = c_string.into_string()?;
    Ok(PathBuf::from(str))
}

/// Runtime dir is used for runtime data that should not be persisted for a long time, e.g. socket
/// files and logs
///
/// The XDG_RUNTIME_DIR is set by systemd <https://www.freedesktop.org/software/systemd/man/latest/file-hierarchy.html#/run/user/>,
/// if this is not set such as on macOS it will fallback to TMPDIR which is secure on macOS
/// On Windows, it uses the TEMP directory
pub fn runtime_dir() -> Result<PathBuf> {
    let mut dir = dirs::runtime_dir();
    dir = dir.or_else(|| std::env::var_os("TMPDIR").map(PathBuf::from));

    if dir.is_none() {
        dir = Some(macos_tempdir()?);
    }

    dir.ok_or(DirectoryError::NoRuntimeDirectory)
}

/// The q sockets directory of the local q installation
///
/// - Linux: $XDG_RUNTIME_DIR/fastabrun
/// - MacOS: $TMPDIR/fastabrun
/// - Windows: %TEMP%\{data_dir}\sockets
pub fn sockets_dir() -> Result<PathBuf> {
    Ok(runtime_dir()?.join(RUNTIME_DIR_NAME))
}

/// The directory on the host machine where socket files are stored
///
/// In WSL, this will correctly return the host machine socket path.
/// In other remote environments, it returns the same as `sockets_dir`
///
/// - Linux: $XDG_RUNTIME_DIR/fastabrun
/// - MacOS: $TMPDIR/fastabrun
/// - Windows: %TEMP%\sockets
pub fn host_sockets_dir() -> Result<PathBuf> {
    // TODO: make this work again
    // #[cfg(target_os = "linux")]
    // if crate::system_info::in_wsl() {
    //     use std::ffi::OsStr;
    //     use std::os::unix::prelude::OsStrExt;
    //     use std::process::Command;

    //     use bstr::ByteSlice;

    //     let socket_dir = Command::new("fig.exe").args(["_", "sockets-dir"]).output()?;
    //     let wsl_socket = Command::new("wslpath")
    //         .arg(OsStr::from_bytes(socket_dir.stdout.trim()))
    //         .output()?;
    //     return Ok(PathBuf::from(OsStr::from_bytes(wsl_socket.stdout.trim())));
    // }

    sockets_dir()
}

/// The path to all of the themes
pub fn themes_dir(ctx: &Context) -> Result<PathBuf> {
    Ok(resources_path_ctx(ctx)?.join("themes"))
}

/// The directory to all the fig logs
/// - Linux: `/tmp/fig/$USER/logs`
/// - MacOS: `$TMPDIR/logs`
/// - Windows: `%TEMP%\{data_dir}\logs`
pub fn logs_dir() -> Result<PathBuf> {
    use crate::CLI_BINARY_NAME;
    Ok(runtime_dir()?.join(format!("{CLI_BINARY_NAME}log")))
}

/// The directory where fig places all data-sensitive backups
///
/// - Linux/MacOS: `$HOME/{backup_dir}`
/// - Windows: `%USERPROFILE%\{backup_dir}`
pub fn backups_dir() -> Result<PathBuf> {
    Ok(home_dir()?.join(BACKUP_DIR_NAME))
}

/// The directory for time based data-sensitive backups
///
/// NOTE: This changes every second and cannot be cached
pub fn utc_backup_dir() -> Result<PathBuf> {
    let now = OffsetDateTime::now_utc().format(time::macros::format_description!(
        "[year]-[month]-[day]_[hour]-[minute]-[second]"
    ))?;

    Ok(backups_dir()?.join(now))
}

/// Marker file created while the desktop app is running so shell shims can
/// skip launching `ftab init` in pure shell when the app is closed.
pub fn desktop_running_marker_path() -> Result<PathBuf> {
    Ok(fig_data_dir()?.join("desktop.running"))
}

/// The desktop app socket path
///
/// - MacOS: `$TMPDIR/fastabrun/desktop.sock`
/// - Linux: `$XDG_RUNTIME_DIR/fastabrun/desktop.sock`
/// - Windows: `%TEMP%\sockets\desktop.sock`
pub fn desktop_socket_path() -> Result<PathBuf> {
    Ok(host_sockets_dir()?.join("desktop.sock"))
}

/// The path to remote socket
// - Linux/MacOS on ssh: At the value of `Q_PARENT`
// - Linux/MacOS not on ssh:
/// - MacOS: `$TMPDIR/fastabrun/remote.sock`
/// - Linux: `$XDG_RUNTIME_DIR/fastabrun/remote.sock`
/// - Windows: `%TEMP%\sockets\remote.sock`
pub fn remote_socket_path() -> Result<PathBuf> {
    // Normal implementation for non-test code
    // TODO(grant): This is only enabled on Linux for now to prevent public dist
    if is_remote() && !in_cloudshell() && cfg!(target_os = "linux") {
        if let Some(parent_socket) = fastab_os_shim::Env::new().get_os(Q_PARENT) {
            Ok(PathBuf::from(parent_socket))
        } else {
            Err(DirectoryError::QParentNotSet)
        }
    } else {
        local_remote_socket_path()
    }
}

/// The path to local remote socket
///
/// - MacOS: `$TMPDIR/fastabrun/remote.sock`
/// - Linux: `$XDG_RUNTIME_DIR/fastabrun/remote.sock`
/// - Windows: `%TEMP%\sockets\remote.sock`
pub fn local_remote_socket_path() -> Result<PathBuf> {
    Ok(host_sockets_dir()?.join("remote.sock"))
}

/// Get path to a figterm socket
///
/// - Linux/Macos: `/var/tmp/fig/%USERNAME%/figterm/$SESSION_ID.sock`
/// - MacOS: `$TMPDIR/fastabrun/t/$SESSION_ID.sock`
/// - Linux: `$XDG_RUNTIME_DIR/fastabrun/t/$SESSION_ID.sock`
/// - Windows: `%TEMP%\sockets\t\$SESSION_ID.sock`
pub fn figterm_socket_path(session_id: impl Display) -> Result<PathBuf> {
    Ok(sockets_dir()?.join("t").join(format!("{session_id}.sock")))
}

/// Easy Complete's figterm socket for the same session id.
///
/// Dual-install: `Q_TERM` / `QTERM_SESSION_ID` are shared names. Doctor must
/// not treat an `ecterm` socket under `ecrun` as a live Fastab PTY.
pub fn previous_product_figterm_socket_path(session_id: impl Display) -> Result<PathBuf> {
    Ok(runtime_dir()?
        .join(crate::PREVIOUS_PRODUCT_RUNTIME_DIR_NAME)
        .join("t")
        .join(format!("{session_id}.sock")))
}

/// The path to the resources directory
///
/// - MacOS: "/Applications/{app_name}.app/Contents/Resources"
/// - Linux: "/usr/share/fig"
/// - Windows: "%LOCALAPPDATA%\{data_dir}\resources"
pub fn resources_path() -> Result<PathBuf> {
    Ok(crate::app_bundle_path().join(crate::macos::BUNDLE_CONTENTS_RESOURCE_PATH))
}

pub fn resources_path_ctx<Ctx: EnvProvider + PlatformProvider>(ctx: &Ctx) -> Result<PathBuf> {
    let os = ctx.platform().os();
    match os {
        fastab_os_shim::Os::Mac => Ok(crate::app_bundle_path().join(crate::macos::BUNDLE_CONTENTS_RESOURCE_PATH)),
        fastab_os_shim::Os::Linux => {
            if ctx.env().in_appimage() {
                Ok(ctx
                    .env()
                    .current_dir()?
                    .join(format!("lib/{}", TAURI_PRODUCT_NAME.replace("_", "-"))))
            } else {
                Ok(format!("/usr/share/{}", crate::DATA_DIR_NAME).into())
            }
        },
        fastab_os_shim::Os::Windows => Ok(fig_data_dir()?.join("resources")),
        _ => Err(DirectoryError::UnsupportedOs(os)),
    }
}

/// The path to the fig install manifest
///
/// - MacOS: "/Applications/{app_name}.app/Contents/Resources/manifest.json"
/// - Linux: "/usr/share/fig/manifest.json"
/// - Windows: "%LOCALAPPDATA%\{data_dir}\resources\bin\manifest.json"
pub fn manifest_path() -> Result<PathBuf> {
    Ok(resources_path()?.join("manifest.json"))
}

/// The path to the metadata.json file included with a Linux desktop bundle.
///
/// This should only be called from the desktop binary since AppImage bundles can only access the
/// resources directory from the AppImage mount, known only by the AppImage itself (ie, the desktop
/// binary).
pub fn bundle_metadata_path<Ctx: EnvProvider + PlatformProvider>(ctx: &Ctx) -> Result<PathBuf> {
    if let Some(path) = ctx.env().get_os(Q_BUNDLE_METADATA_PATH) {
        return Ok(path.into());
    }
    Ok(resources_path_ctx(ctx)?.join("bundle-metadata").join("metadata.json"))
}

/// The path to the fig settings file
///
/// - Linux: `$HOME/.local/share/{data_dir}/settings.json`
/// - MacOS: `$HOME/Library/Application Support/{data_dir}/settings.json`
/// - Windows: `%LOCALAPPDATA%\{data_dir}\settings.json`
pub fn settings_path() -> Result<PathBuf> {
    Ok(fig_data_dir()?.join("settings.json"))
}

/// The path to the lock file used to indicate that the app is updating
///
/// - Linux: `$HOME/.local/share/{data_dir}/update.lock`
/// - MacOS: `$HOME/Library/Application Support/{data_dir}/update.lock`
/// - Windows: `%LOCALAPPDATA%\{data_dir}\update.lock`
pub fn update_lock_path(ctx: &impl FsProvider) -> Result<PathBuf> {
    Ok(fig_data_dir_ctx(ctx)?.join("update.lock"))
}

utf8_dir!(home_dir);
utf8_dir!(home_local_bin);
utf8_dir!(fig_data_dir);
utf8_dir!(sockets_dir);
utf8_dir!(remote_socket_path);
utf8_dir!(figterm_socket_path, session_id: impl Display);
utf8_dir!(manifest_path);
utf8_dir!(backups_dir);
utf8_dir!(logs_dir);
utf8_dir!(settings_path);

#[cfg(test)]
mod linux_tests {
    use super::*;

    #[test]
    fn all_paths() {
        let ctx = Context::new();
        assert!(home_dir().is_ok());
        assert!(home_local_bin().is_ok());
        assert!(fig_data_dir().is_ok());
        assert!(sockets_dir().is_ok());
        assert!(remote_socket_path().is_ok());
        assert!(local_remote_socket_path().is_ok());
        assert!(figterm_socket_path("test").is_ok());
        assert!(previous_product_figterm_socket_path("test").is_ok());
        assert_ne!(
            figterm_socket_path("test").unwrap(),
            previous_product_figterm_socket_path("test").unwrap()
        );
        assert!(resources_path().is_ok());
        assert!(manifest_path().is_ok());
        assert!(backups_dir().is_ok());
        assert!(logs_dir().is_ok());
        assert!(previous_product_data_dir().is_ok());
        assert_ne!(fig_data_dir().unwrap(), previous_product_data_dir().unwrap());
        assert!(settings_path().is_ok());
        assert!(update_lock_path(&ctx).is_ok());
    }
}

// TODO(grant): Add back path tests on linux
#[cfg(all(test, not(target_os = "linux")))]
mod tests {
    use insta;

    use super::*;

    /// If this test fails then either of these paths were changed.
    ///
    /// Since we set the permissions of the parent of these paths, make sure they're in folders we
    /// own otherwise we will set permissions of directories we shouldn't
    #[test]
    fn test_socket_paths() {
        assert_eq!(
            host_sockets_dir().unwrap().file_name().unwrap().to_str().unwrap(),
            format!("fastabrun")
        );

        assert_eq!(
            figterm_socket_path("").unwrap().parent().unwrap().file_name().unwrap(),
            "t"
        );
    }

    macro_rules! assert_directory {
        ($value:expr, @$snapshot:literal) => {
            insta::assert_snapshot!(
                sanitized_directory_path($value),
                @$snapshot,
            )
        };
    }

    macro_rules! macos {
        ($value:expr, @$snapshot:literal) => {
            assert_directory!($value, @$snapshot)
        };
    }

    macro_rules! linux {
        ($value:expr, @$snapshot:literal) => {};
    }

    macro_rules! windows {
        ($value:expr, @$snapshot:literal) => {};
    }

    fn sanitized_directory_path(path: Result<PathBuf>) -> String {
        let mut path = path.unwrap().into_os_string().into_string().unwrap();

        if let Ok(home) = std::env::var("HOME") {
            let home = home.strip_suffix('/').unwrap_or(&home);
            path = path.replace(home, "$HOME");
        }

        if let Ok(user) = whoami::username() {
            path = path.replace(&user, "$USER");
        }

        if let Ok(tmpdir) = std::env::var("TMPDIR") {
            let tmpdir = tmpdir.strip_suffix('/').unwrap_or(&tmpdir);
            path = path.replace(tmpdir, "$TMPDIR");
        }

        {
            if let Ok(tmpdir) = macos_tempdir() {
                let tmpdir = tmpdir.to_str().unwrap();
                let tmpdir = tmpdir.strip_suffix('/').unwrap_or(tmpdir);
                path = path.replace(tmpdir, "$TMPDIR");
            };
        }

        if let Ok(xdg_runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
            let xdg_runtime_dir = xdg_runtime_dir.strip_suffix('/').unwrap_or(&xdg_runtime_dir);
            path = path.replace(xdg_runtime_dir, "$XDG_RUNTIME_DIR");
        }

        path
    }

    #[test]
    fn snapshot_home_local_bin() {
        macos!(home_local_bin(), @"$HOME/.local/bin");
    }

    #[test]
    fn snapshot_fig_data_dir() {
        linux!(fig_data_dir(), @"$HOME/.local/share/fastab");
        macos!(fig_data_dir(), @"$HOME/Library/Application Support/fastab");
        windows!(fig_data_dir(), @r"C:\Users\$USER\AppData\Local\AmazonQ");
    }

    #[test]
    fn snapshot_previous_product_data_dir() {
        linux!(previous_product_data_dir(), @"$HOME/.local/share/easy-complete");
        macos!(previous_product_data_dir(), @"$HOME/Library/Application Support/easy-complete");
        windows!(
            previous_product_data_dir(),
            @r"C:\Users\$USER\AppData\Local\easy-complete"
        );
    }

    #[test]
    fn snapshot_sockets_dir() {
        linux!(sockets_dir(), @"$XDG_RUNTIME_DIR/fastabrun");
        macos!(sockets_dir(), @"$TMPDIR/fastabrun");
        windows!(sockets_dir(), @r"C:\Users\$USER\AppData\Local\Temp\AmazonQ\sockets");
    }

    #[test]
    fn snapshot_themes_dir() {
        linux!(themes_dir(&Context::new()), @"/usr/share/fig/themes");
        macos!(themes_dir(&Context::new()), @"/Applications/Fastab.app/Contents/Resources/themes");
        windows!(themes_dir(&Context::new()), @r"C:\Users\$USER\AppData\Local\AmazonQ\resources\themes");
    }

    #[test]
    fn snapshot_backups_dir() {
        linux!(backups_dir(), @"$HOME/.fastab.dotfiles.bak");
        macos!(backups_dir(), @"$HOME/.fastab.dotfiles.bak");
        windows!(backups_dir(), @r"C:\Users\$USER\.fastab.dotfiles.bak");
    }

    #[test]
    fn snapshot_fig_socket_path() {
        linux!(desktop_socket_path(), @"$XDG_RUNTIME_DIR/fastabrun/desktop.sock");
        macos!(desktop_socket_path(), @"$TMPDIR/fastabrun/desktop.sock");
        windows!(desktop_socket_path(), @r"C:\Users\$USER\AppData\Local\Temp\AmazonQ\sockets\desktop.sock");
    }

    #[test]
    fn snapshot_remote_socket_path() {
        linux!(remote_socket_path(), @"$XDG_RUNTIME_DIR/fastabrun/remote.sock");
        macos!(remote_socket_path(), @"$TMPDIR/fastabrun/remote.sock");
        windows!(remote_socket_path(), @r"C:\Users\$USER\AppData\Local\Temp\AmazonQ\sockets\remote.sock");
    }

    #[test]
    fn snapshot_local_remote_socket_path() {
        linux!(local_remote_socket_path(), @"$XDG_RUNTIME_DIR/fastabrun/remote.sock");
        macos!(local_remote_socket_path(), @"$TMPDIR/fastabrun/remote.sock");
        windows!(local_remote_socket_path(), @r"C:\Users\$USER\AppData\Local\Temp\AmazonQ\sockets\remote.sock");
    }

    #[test]
    fn snapshot_figterm_socket_path() {
        linux!(figterm_socket_path("$SESSION_ID"), @"$XDG_RUNTIME_DIR/fastabrun/t/$SESSION_ID.sock");
        macos!(figterm_socket_path("$SESSION_ID"), @"$TMPDIR/fastabrun/t/$SESSION_ID.sock");
        windows!(figterm_socket_path("$SESSION_ID"), @r"C:\Users\$USER\AppData\Local\Temp\AmazonQ\sockets\t\$SESSION_ID.sock");
    }

    #[test]
    fn snapshot_previous_product_figterm_socket_path() {
        linux!(previous_product_figterm_socket_path("$SESSION_ID"), @"$XDG_RUNTIME_DIR/ecrun/t/$SESSION_ID.sock");
        macos!(previous_product_figterm_socket_path("$SESSION_ID"), @"$TMPDIR/ecrun/t/$SESSION_ID.sock");
        windows!(
            previous_product_figterm_socket_path("$SESSION_ID"),
            @r"C:\Users\$USER\AppData\Local\Temp\easy-complete\sockets\t\$SESSION_ID.sock"
        );
    }

    #[test]
    fn snapshot_settings_path() {
        linux!(settings_path(), @"$HOME/.local/share/fastab/settings.json");
        macos!(settings_path(), @"$HOME/Library/Application Support/fastab/settings.json");
        windows!(settings_path(), @r"C:\Users\$USER\AppData\Local\AmazonQ\settings.json");
    }

    #[test]
    fn snapshot_update_lock_path() {
        let ctx = Context::new();
        linux!(update_lock_path(&ctx), @"$HOME/.local/share/fastab/update.lock");
        macos!(update_lock_path(&ctx), @"$HOME/Library/Application Support/fastab/update.lock");
        windows!(update_lock_path(&ctx), @r"C:\Users\$USER\AppData\Local\AmazonQ\update.lock");
    }

    #[test]
    fn socket_path_length() {
        use std::os::unix::ffi::OsStrExt;
        /// Sockets are bounded at 100 bytes, why, because legacy compat
        const MAX_SOCKET_LEN: usize = 100;

        let uuid = uuid::Uuid::new_v4().simple().to_string();
        let qterm_socket = figterm_socket_path(uuid.clone()).unwrap();
        let qterm_socket_bytes = qterm_socket.as_os_str().as_bytes().len();
        assert!(qterm_socket_bytes <= MAX_SOCKET_LEN);

        let fig_socket = desktop_socket_path().unwrap();
        let fig_socket_bytes = fig_socket.as_os_str().as_bytes().len();
        assert!(fig_socket_bytes <= MAX_SOCKET_LEN);

        let secure_socket = remote_socket_path().unwrap();
        let secure_socket_bytes = secure_socket.as_os_str().as_bytes().len();
        assert!(secure_socket_bytes <= MAX_SOCKET_LEN);
    }

    #[test]
    fn macos_tempdir_test() {
        let tmpdir = macos_tempdir().unwrap();
        println!("{:?}", tmpdir);
    }
}
