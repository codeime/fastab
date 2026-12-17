use std::process::{Command, Stdio};

use accessibility_sys::{AXIsProcessTrusted, AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use core_foundation::base::TCFType;
use core_foundation::boolean::{CFBoolean, kCFBooleanTrue};
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;
use objc2::ClassType;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};
use tracing::debug;

static ACCESSIBILITY_SETTINGS_URL: &str =
    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Accessibility";
static ACCESSIBILITY_SETTINGS_URL_LEGACY: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

/// macOS 27 renamed the Privacy list that holds the Accessibility TCC toggle.
/// macOS 27.3 further renamed it to System & App Protection Override and
/// removed dragging an `.app` directly into the preference pane.
/// The deep-link query stays `Privacy_Accessibility` — that is the TCC service
/// id, not the sidebar label.
pub const ACCESSIBILITY_PANE_RENAME_MAJOR: isize = 27;
pub const ACCESSIBILITY_DRAG_REMOVED_MINOR: isize = 3;

/// Whether System Settings still accepts dragging an `.app` bundle into the
/// Accessibility / Device Control list. macOS 27.3 removed drag-and-drop
/// whitelisting in favor of the system prompt and explicit list selection.
pub const fn supports_accessibility_drag(major: isize, minor: isize) -> bool {
    major < ACCESSIBILITY_PANE_RENAME_MAJOR
        || (major == ACCESSIBILITY_PANE_RENAME_MAJOR && minor < ACCESSIBILITY_DRAG_REMOVED_MINOR)
}

pub fn current_os_supports_accessibility_drag() -> bool {
    let ver = crate::os::OperatingSystemVersion::get();
    supports_accessibility_drag(ver.major(), ver.minor())
}

pub fn open_accessibility() -> bool {
    let primary = accessibility_settings_url(crate::os::OperatingSystemVersion::get().major());
    let secondary = if primary == ACCESSIBILITY_SETTINGS_URL {
        ACCESSIBILITY_SETTINGS_URL_LEGACY
    } else {
        ACCESSIBILITY_SETTINGS_URL
    };
    open_settings_url(primary) || open_settings_url(secondary)
}

/// Ventura (13) introduced the PrivacySecurity Settings pane. On Monterey the
/// same `x-apple.systempreferences:` scheme still opens, so a successful
/// `openURL` on the new id is not proof the Accessibility list appeared.
pub(crate) fn accessibility_settings_url(major: isize) -> &'static str {
    if major >= 13 {
        ACCESSIBILITY_SETTINGS_URL
    } else {
        ACCESSIBILITY_SETTINGS_URL_LEGACY
    }
}

fn open_settings_url(url: &str) -> bool {
    let string = NSString::from_str(url);
    let Some(nsurl) = (unsafe { NSURL::initWithString(NSURL::alloc(), &string) }) else {
        return false;
    };
    let workspace = unsafe { NSWorkspace::sharedWorkspace() };
    unsafe { workspace.openURL(&nsurl) }
}

fn tccutil_reset_args(bundle_id: &str) -> Option<[&str; 3]> {
    let is_safe = !bundle_id.is_empty()
        && bundle_id.len() <= 128
        && bundle_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'));
    is_safe.then_some(["reset", "Accessibility", bundle_id])
}

/// Removes this app's own row from the Accessibility list. A grant given to an
/// earlier build stays there with its switch on and does nothing, and it keeps
/// the current build from being added. Only for an app known to be untrusted.
pub fn reset_stale_accessibility_row() {
    let Some(bundle_id) = crate::bundle::get_bundle_identifier() else {
        return;
    };
    let Some(args) = tccutil_reset_args(&bundle_id) else {
        return;
    };
    match Command::new("/usr/bin/tccutil")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => debug!("cleared stale Accessibility TCC row"),
        Ok(status) => debug!(?status, "tccutil reset Accessibility returned non-zero"),
        Err(err) => debug!(%err, "tccutil reset Accessibility failed"),
    }
}

/// Raises the system TCC sheet. Product flows must not call this on their
/// own — never on launch, install, the tray or a revoked-grant reconcile. Only
/// the settings Grant button leads here, and only on macOS 27.3+ (see
/// [`supports_accessibility_drag`]), where an `.app` can no longer be dragged
/// into the list and the prompt is how Fastab gets a row to switch on.
pub fn prompt_for_accessibility() -> bool {
    unsafe {
        let prompt_key = CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt);
        let prompt_value = CFBoolean::wrap_under_get_rule(kCFBooleanTrue);
        let options = CFDictionary::from_CFType_pairs(&[(prompt_key.as_CFType(), prompt_value.as_CFType())]);

        AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef())
    }
}

pub fn accessibility_is_enabled() -> bool {
    unsafe { AXIsProcessTrusted() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monterey_opens_the_legacy_accessibility_pane() {
        assert_eq!(accessibility_settings_url(12), ACCESSIBILITY_SETTINGS_URL_LEGACY);
        assert_eq!(accessibility_settings_url(13), ACCESSIBILITY_SETTINGS_URL);
        assert_eq!(accessibility_settings_url(26), ACCESSIBILITY_SETTINGS_URL);
        assert_eq!(accessibility_settings_url(27), ACCESSIBILITY_SETTINGS_URL);
    }

    #[test]
    fn macos_27_3_takes_no_dragged_app() {
        assert!(supports_accessibility_drag(26, 5));
        assert!(supports_accessibility_drag(27, 2));
        assert!(!supports_accessibility_drag(27, 3));
        assert!(!supports_accessibility_drag(28, 0));
    }

    #[test]
    fn tccutil_reset_requires_a_safe_bundle_id() {
        assert_eq!(
            tccutil_reset_args("app.fastab"),
            Some(["reset", "Accessibility", "app.fastab"])
        );
        assert_eq!(tccutil_reset_args(""), None);
        assert_eq!(tccutil_reset_args("foo;rm"), None);
        assert_eq!(tccutil_reset_args("a b"), None);
    }
}
