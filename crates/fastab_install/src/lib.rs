#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(target_os = "macos")]
use macos as os;
#[cfg(target_os = "macos")]
pub use os::uninstall_terminal_integrations;
use thiserror::Error;

mod common;
pub use common::{InstallComponents, install, uninstall};

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("unsupported platform")]
    UnsupportedPlatform,
    #[error(transparent)]
    Util(#[from] fastab_util::Error),
    #[error(transparent)]
    Integration(#[from] fastab_integrations::Error),
    #[error(transparent)]
    Settings(#[from] fastab_settings::Error),
    #[error("error converting path")]
    PathConversionError(#[from] camino::FromPathBufError),
    #[error("failed to update: `{0}`")]
    UpdateFailed(String),
    #[error("could not convert path to cstring")]
    Nul(#[from] std::ffi::NulError),
}

impl From<fastab_util::directories::DirectoryError> for Error {
    fn from(err: fastab_util::directories::DirectoryError) -> Self {
        fastab_util::Error::Directory(err).into()
    }
}
