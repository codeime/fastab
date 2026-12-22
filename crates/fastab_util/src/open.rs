#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("Failed to open URL")]
    Failed,
}

/// Build the platform opener. This crate is linked into `fterm`, which
/// multiplies per tab, so the macOS path must stay a `/usr/bin/open` spawn.
/// An in-process workspace call pulled AppKit + Metal into every PTY.
fn open_command(url: impl AsRef<str>) -> std::process::Command {
    let mut command = std::process::Command::new("/usr/bin/open");
    command.arg(url.as_ref());
    command
}

fn status_from_output(output: std::process::Output) -> Result<(), Error> {
    tracing::trace!(?output, "open_url output");
    if output.status.success() {
        Ok(())
    } else {
        Err(Error::Failed)
    }
}

/// Returns bool indicating whether the URL was opened successfully
pub fn open_url(url: impl AsRef<str>) -> Result<(), Error> {
    status_from_output(open_command(url).output()?)
}

/// Returns bool indicating whether the URL was opened successfully
pub async fn open_url_async(url: impl AsRef<str>) -> Result<(), Error> {
    status_from_output(tokio::process::Command::from(open_command(url)).output().await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[ignore]
    #[test]
    fn test_open_url() {
        open_url("https://fastab.app").unwrap();
    }

    #[test]
    fn fastab_util_manifest_has_no_appkit() {
        let manifest = include_str!("../Cargo.toml");
        assert!(
            !manifest.contains("objc2-app-kit")
                && !manifest.contains("macos-utils")
                && !manifest.contains("appkit-nsworkspace"),
            "AppKit on fastab_util is linked into every fterm tab"
        );
    }

    #[test]
    fn macos_uses_the_open_binary() {
        let program = format!("{:?}", open_command("https://example.com"));
        assert!(
            program.contains("/usr/bin/open"),
            "macOS opener must stay a process spawn: {program}"
        );
    }
}
