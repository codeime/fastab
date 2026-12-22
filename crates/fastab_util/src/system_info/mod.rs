use std::sync::OnceLock;

use fastab_os_shim::Env;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OSVersion {
    MacOS {
        major: i32,
        minor: i32,
        patch: Option<i32>,
        build: String,
    },
}

impl OSVersion {
    /// Whether the app runs here. `build-app.sh` sets the same minimum
    /// (`APP_MINIMUM_MACOS`).
    pub fn is_supported(&self) -> bool {
        let OSVersion::MacOS { major, .. } = self;
        *major >= 13
    }
}

impl std::fmt::Display for OSVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let OSVersion::MacOS {
            major,
            minor,
            patch,
            build,
        } = self;
        let patch = patch.unwrap_or(0);
        write!(f, "macOS {major}.{minor}.{patch} ({build})")
    }
}

pub fn os_version() -> Option<&'static OSVersion> {
    static OS_VERSION: OnceLock<Option<OSVersion>> = OnceLock::new();
    OS_VERSION
        .get_or_init(|| {
            use regex::Regex;
            use std::process::Command;

            let version_info = Command::new("sw_vers").output().ok()?;

            let version_info: String = String::from_utf8_lossy(&version_info.stdout).trim().into();

            let version_regex = Regex::new(r"ProductVersion:\s*(\S+)").unwrap();
            let build_regex = Regex::new(r"BuildVersion:\s*(\S+)").unwrap();

            let version: String = version_regex
                .captures(&version_info)
                .and_then(|c| c.get(1))
                .map(|v| v.as_str().into())?;

            let major = version.split('.').next()?.parse().ok()?;

            let minor = version.split('.').nth(1)?.parse().ok()?;

            let patch = version.split('.').nth(2).and_then(|p| p.parse().ok());

            let build = build_regex
                .captures(&version_info)
                .and_then(|c| c.get(1))?
                .as_str()
                .into();

            Some(OSVersion::MacOS {
                major,
                minor,
                patch,
                build,
            })
        })
        .as_ref()
}

pub fn in_ssh() -> bool {
    static IN_SSH: OnceLock<bool> = OnceLock::new();
    *IN_SSH.get_or_init(|| Env::new().in_ssh())
}

/// Is the calling binary running on a remote instance
pub fn is_remote() -> bool {
    // TODO(chay): Add detection for inside docker container
    in_ssh() || in_cloudshell() || fastab_os_shim::Env::new().q_fake_is_remote()
}

/// This true if the env var `AWS_EXECUTION_ENV=CloudShell`
pub fn in_cloudshell() -> bool {
    static IN_CLOUDSHELL: OnceLock<bool> = OnceLock::new();
    *IN_CLOUDSHELL.get_or_init(|| Env::new().in_cloudshell())
}

pub fn in_codespaces() -> bool {
    static IN_CODESPACES: OnceLock<bool> = OnceLock::new();
    *IN_CODESPACES.get_or_init(|| fastab_os_shim::Env::new().in_codespaces())
}

pub fn in_ci() -> bool {
    static IN_CI: OnceLock<bool> = OnceLock::new();
    *IN_CI.get_or_init(|| fastab_os_shim::Env::new().in_ci())
}

fn raw_system_id() -> Result<String, Error> {
    let output = std::process::Command::new("ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()?;

    let output = String::from_utf8_lossy(&output.stdout);

    let machine_id: String = output
        .lines()
        .find(|line| line.contains("IOPlatformUUID"))
        .ok_or(Error::HwidNotFound)?
        .split('=')
        .nth(1)
        .ok_or(Error::HwidNotFound)?
        .trim()
        .trim_start_matches('"')
        .trim_end_matches('"')
        .into();

    Ok(machine_id)
}

pub fn get_system_id() -> Option<&'static str> {
    static SYSTEM_ID: OnceLock<Option<String>> = OnceLock::new();
    SYSTEM_ID
        .get_or_init(|| {
            let hwid = raw_system_id().ok()?;
            let mut hasher = Sha256::new();
            hasher.update(hwid);
            Some(hex::encode(hasher.finalize()))
        })
        .as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_system_id() {
        let id = get_system_id();
        assert!(id.is_some());
        assert_eq!(id.unwrap().len(), 64);
    }
}
