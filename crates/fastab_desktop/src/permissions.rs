//! Native permission checks used by the settings gate (replaces the dashboard WebView gate).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anstream::adapter::strip_str;
use fastab_integrations::Integration;
use fastab_integrations::input_method::InputMethod;
use fastab_integrations::shell::ShellExt;
use fastab_os_shim::Context;
use fastab_util::Shell;
use macos_utils::accessibility::{
    accessibility_is_enabled, current_os_supports_accessibility_drag, open_accessibility, prompt_for_accessibility,
    reset_stale_accessibility_row,
};
use macos_utils::applications::{quit_applications, running_application_pids};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, mpsc};
use tracing::warn;

use crate::EventLoopProxy;
use crate::event::Event;
use crate::settings_session::SessionEvent;

static NEXT_PERMISSION_GENERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PermId {
    Accessibility,
    Shell,
    InputMethod,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PermReady {
    #[default]
    Checking,
    Ready,
    Missing,
}

#[derive(Clone, Debug, Default)]
pub struct PermissionSnapshot {
    pub accessibility: PermReady,
    pub shell: PermReady,
    pub input_method: PermReady,
    pub error: Option<String>,
    /// Identifies one required check and its optional input-method enrichment.
    /// A newer generation supersedes every older snapshot, even when all
    /// readiness values happen to be identical.
    pub generation: u64,
    /// Set on the post-repair required snapshot so a late IME fill-in cannot
    /// clear an in-flight Grant / Fix All.
    pub completes_repair: bool,
}

impl PermissionSnapshot {
    pub fn checking() -> Self {
        Self {
            accessibility: PermReady::Checking,
            shell: PermReady::Checking,
            input_method: PermReady::Checking,
            error: None,
            generation: 0,
            completes_repair: false,
        }
    }

    /// Accessibility and Shell. Input Method is optional and does not block settings.
    pub fn all_ready(&self) -> bool {
        self.accessibility == PermReady::Ready && self.shell == PermReady::Ready
    }
}

/// Runs `work` on every shell integration and gathers what went wrong.
async fn shell_integrations(install: bool) -> Vec<String> {
    let ctx = Context::new();
    let mut errors = Vec::new();
    for shell in Shell::all() {
        let integrations = match shell.get_shell_integrations(ctx.env()) {
            Ok(integrations) => integrations,
            Err(err) => {
                errors.push(format!("{shell}: {}", strip_str(&err.verbose_message().to_string())));
                continue;
            },
        };
        for integration in integrations {
            let result = if install {
                integration.install().await
            } else {
                integration.is_installed().await
            };
            if let Err(err) = result {
                errors.push(format!(
                    "{integration}: {}",
                    strip_str(&err.verbose_message().to_string())
                ));
            }
        }
    }
    errors
}

async fn check(id: PermId) -> PermReady {
    let ready = match id {
        PermId::Accessibility => accessibility_is_enabled(),
        PermId::Shell => shell_integrations(false).await.is_empty(),
        PermId::InputMethod => InputMethod::default().is_installed().await.is_ok(),
    };
    if ready { PermReady::Ready } else { PermReady::Missing }
}

async fn check_required() -> PermissionSnapshot {
    PermissionSnapshot {
        accessibility: check(PermId::Accessibility).await,
        shell: check(PermId::Shell).await,
        input_method: PermReady::Checking,
        error: None,
        generation: 0,
        completes_repair: false,
    }
}

async fn with_input_method(mut snapshot: PermissionSnapshot) -> PermissionSnapshot {
    snapshot.input_method = check(PermId::InputMethod).await;
    snapshot
}

/// What the card beside System Settings tells the user to do. The Settings
/// window draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GuideKind {
    /// Drag Fastab.app into the list.
    Drag,
    /// Turn Fastab on there. macOS 27.3 and later take no dragged app.
    Toggle,
}

/// How a repair reaches the card in the window that asked for it.
#[derive(Clone)]
pub struct Guide {
    events: mpsc::UnboundedSender<SessionEvent>,
    closed: Arc<Notify>,
}

impl Guide {
    pub(crate) fn new(events: mpsc::UnboundedSender<SessionEvent>) -> Self {
        Self {
            events,
            closed: Arc::default(),
        }
    }

    /// The user closed the card or System Settings.
    pub(crate) fn close(&self) {
        self.closed.notify_waiters();
    }

    fn show(&self, kind: Option<GuideKind>) {
        self.events.send(SessionEvent::Guide(kind)).ok();
    }

    /// Returns once the permission is there or nobody is being guided any more.
    async fn wait_for_grant(&self) {
        let granted = async {
            while !accessibility_is_enabled() {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        };
        tokio::select! {
            () = granted => {},
            () = self.closed.notified() => {},
            // The window is gone, and the card with it.
            () = self.events.closed() => {},
            () = tokio::time::sleep(GUIDE_TIMEOUT) => {},
        }
    }
}

/// The window says "Working" meanwhile and takes no other request.
const GUIDE_TIMEOUT: Duration = Duration::from_secs(300);

const SYSTEM_SETTINGS: [&str; 2] = ["com.apple.systempreferences", "com.apple.Settings"];

pub async fn repair(id: PermId, guide: &Guide) -> Result<(), String> {
    match id {
        PermId::Accessibility => {
            repair_accessibility(guide).await;
            Ok(())
        },
        PermId::Shell => match &shell_integrations(true).await[..] {
            [] => Ok(()),
            errors => Err(errors.join("\n\n")),
        },
        PermId::InputMethod => InputMethod::default()
            .install()
            .await
            .map(|_| ())
            .map_err(|err| format!("Could not install input method: {err}")),
    }
}

/// Takes the user through System Settings. Only ever called for the Grant button.
async fn repair_accessibility(guide: &Guide) {
    if accessibility_is_enabled() {
        return;
    }
    blocking(reset_stale_accessibility_row).await;
    // One that is already open often stays on its page instead of following the
    // link, so it has to start afresh.
    if blocking(|| quit_applications(&SYSTEM_SETTINGS)).await {
        for _ in 0..20 {
            if SYSTEM_SETTINGS.iter().all(|id| running_application_pids(id).is_empty()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    let kind = if current_os_supports_accessibility_drag() {
        GuideKind::Drag
    } else {
        GuideKind::Toggle
    };
    blocking(move || ask_for_accessibility(kind == GuideKind::Toggle)).await;
    guide.show(Some(kind));
    guide.wait_for_grant().await;
    guide.show(None);
    if accessibility_is_enabled() {
        blocking(|| quit_applications(&SYSTEM_SETTINGS)).await;
    }
}

/// Opens the Accessibility list. `prompt` has macOS ask first, which is what
/// puts Fastab in the list where nothing can be dragged there.
fn ask_for_accessibility(prompt: bool) {
    if prompt {
        prompt_for_accessibility();
    }
    open_accessibility();
}

/// The card's "Prompt Again".
pub(crate) fn prompt_again() {
    tokio::spawn(blocking(|| ask_for_accessibility(true)));
}

/// AppKit and `tccutil` off the runtime's two workers, with the autorelease pool
/// its blocking threads do not have.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    match tokio::task::spawn_blocking(|| objc2::rc::autoreleasepool(|_| work())).await {
        Ok(value) => value,
        Err(err) => std::panic::resume_unwind(err.into_panic()),
    }
}

pub async fn repair_all(guide: &Guide) -> Result<(), String> {
    for id in [PermId::Accessibility, PermId::Shell] {
        if let Err(err) = repair(id, guide).await {
            warn!(?id, %err, "permission repair failed");
            return Err(err);
        }
    }
    Ok(())
}

pub fn spawn_check(proxy: &EventLoopProxy) {
    let proxy = proxy.clone();
    let generation = next_permission_generation();
    tokio::spawn(async move {
        publish_check(&proxy, false, generation, None).await;
    });
}

fn next_permission_generation() -> u64 {
    NEXT_PERMISSION_GENERATION.fetch_add(1, Ordering::Relaxed)
}

async fn publish_check(proxy: &EventLoopProxy, completes_repair: bool, generation: u64, repair_error: Option<String>) {
    let mut required = check_required().await;
    required.generation = generation;
    required.completes_repair = completes_repair;
    if !required.all_ready() {
        required.error = repair_error.or(required.error);
    }
    if proxy.send_event(Event::PermissionSnapshot(required.clone())).is_err() {
        warn!("failed to deliver permission snapshot");
        return;
    }
    let mut snapshot = with_input_method(required).await;
    snapshot.completes_repair = false;
    if proxy.send_event(Event::PermissionSnapshot(snapshot)).is_err() {
        warn!("failed to deliver permission snapshot");
    }
}

pub fn spawn_repair(proxy: &EventLoopProxy, id: PermId, guide: &Guide) -> u64 {
    let (proxy, guide) = (proxy.clone(), guide.clone());
    let generation = next_permission_generation();
    tokio::spawn(async move {
        let repair_error = repair(id, &guide).await.err();
        if let Some(err) = &repair_error {
            warn!(?id, %err, "permission repair failed");
        }
        publish_check(&proxy, true, generation, repair_error).await;
        proxy.send_event(Event::ReloadAccessibility).ok();
    });
    generation
}

pub fn spawn_repair_all(proxy: &EventLoopProxy, guide: &Guide) -> u64 {
    let (proxy, guide) = (proxy.clone(), guide.clone());
    let generation = next_permission_generation();
    tokio::spawn(async move {
        let repair_error = repair_all(&guide).await.err();
        if let Some(err) = &repair_error {
            warn!(%err, "permission repair-all failed");
        }
        publish_check(&proxy, true, generation, repair_error).await;
        proxy.send_event(Event::ReloadAccessibility).ok();
    });
    generation
}

pub fn accessibility_is_missing() -> bool {
    !accessibility_is_enabled()
}

/// What a settings window keeps to merge the checks and repairs that report to it.
#[derive(Default)]
pub(crate) struct PermissionMergeState {
    /// The repair task currently owned by this settings window. Completion
    /// snapshots from another window must not clear that task, even when all
    /// permission values happen to be identical.
    pub(crate) active_repair_generation: Option<u64>,
    /// The newest check generation accepted by this view.
    pub(crate) latest_generation: Option<u64>,
    /// Whether the newest accepted snapshot already includes the optional IME
    /// result. A required snapshot arriving after its enriched companion is a
    /// duplicate/out-of-order event and must not regress the IME state.
    pub(crate) latest_is_enriched: bool,
    /// A repair-complete required snapshot whose enriched companion is still
    /// allowed to fill in the optional IME state.
    pub(crate) pending_repair_generation: Option<u64>,
}

fn is_enriched_snapshot(snapshot: &PermissionSnapshot) -> bool {
    snapshot.input_method != PermReady::Checking
}

pub(crate) fn merge_permission_snapshot(
    gate: &mut PermissionSnapshot,
    repairing: &mut Option<PermId>,
    merge_state: &mut PermissionMergeState,
    snapshot: PermissionSnapshot,
) {
    let generation = snapshot.generation;
    let enriched = is_enriched_snapshot(&snapshot);

    if snapshot.completes_repair {
        if merge_state.active_repair_generation != Some(generation) {
            return;
        }
        *gate = snapshot;
        *repairing = None;
        merge_state.active_repair_generation = None;
        merge_state.latest_generation = Some(generation);
        merge_state.latest_is_enriched = enriched;
        merge_state.pending_repair_generation = (!enriched).then_some(generation);
        return;
    }

    if merge_state.latest_generation.is_some_and(|latest| generation < latest) {
        return;
    }
    if merge_state.latest_generation == Some(generation) && merge_state.latest_is_enriched && !enriched {
        return;
    }

    if let Some(pending) = merge_state.pending_repair_generation {
        if generation == pending {
            if enriched {
                gate.input_method = snapshot.input_method;
                gate.error = snapshot.error;
                gate.completes_repair = false;
                merge_state.latest_is_enriched = true;
                merge_state.pending_repair_generation = None;
            }
            return;
        }
        merge_state.pending_repair_generation = None;
    }

    if repairing.is_some() {
        if merge_state
            .active_repair_generation
            .is_some_and(|active| generation < active)
        {
            return;
        }
        gate.input_method = snapshot.input_method;
        return;
    }

    if enriched {
        match merge_state.latest_generation {
            Some(latest) if generation == latest => {
                gate.input_method = snapshot.input_method;
                gate.error = snapshot.error;
                merge_state.latest_is_enriched = true;
            },
            Some(latest) if generation > latest => {
                *gate = snapshot;
                merge_state.latest_generation = Some(generation);
                merge_state.latest_is_enriched = true;
            },
            None => {
                *gate = snapshot;
                merge_state.latest_generation = Some(generation);
                merge_state.latest_is_enriched = true;
            },
            Some(_) => {},
        }
        return;
    }

    *gate = snapshot;
    merge_state.latest_generation = Some(generation);
    merge_state.latest_is_enriched = false;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(accessibility: PermReady, shell: PermReady, input_method: PermReady) -> PermissionSnapshot {
        PermissionSnapshot {
            accessibility,
            shell,
            input_method,
            error: None,
            generation: 1,
            completes_repair: false,
        }
    }

    #[test]
    fn input_method_does_not_block_settings() {
        assert!(snapshot(PermReady::Ready, PermReady::Ready, PermReady::Missing).all_ready());
        assert!(snapshot(PermReady::Ready, PermReady::Ready, PermReady::Checking).all_ready());
        assert!(!snapshot(PermReady::Missing, PermReady::Ready, PermReady::Ready).all_ready());
        assert!(!snapshot(PermReady::Ready, PermReady::Missing, PermReady::Ready).all_ready());
    }

    #[test]
    fn repair_all_skips_optional_input_method() {
        let production = include_str!("permissions.rs")
            .rsplit_once("mod tests {")
            .map(|(src, _)| src)
            .expect("production source");
        let start = production.find("pub async fn repair_all").expect("repair_all");
        let body = production[start..]
            .split("pub fn spawn_check")
            .next()
            .expect("repair_all body");
        assert!(body.contains("PermId::Accessibility"));
        assert!(body.contains("PermId::Shell"));
        assert!(
            !body.contains("PermId::InputMethod"),
            "Fix All must not install the optional input method"
        );
    }

    #[test]
    fn accessibility_repair_checks_trust_before_it_touches_anything() {
        let production = include_str!("permissions.rs")
            .rsplit_once("mod tests {")
            .map(|(src, _)| src)
            .expect("production source");
        let start = production.find("async fn repair_accessibility(").expect("repair");
        let body = production[start..].split("\n}\n").next().expect("repair body");
        // A reset deletes a grant that works, and a Settings window left open
        // stays on its page.
        let order = [
            "accessibility_is_enabled()",
            "reset_stale_accessibility_row",
            "quit_applications",
            "ask_for_accessibility",
            "guide.show(Some",
            "guide.show(None",
        ]
        .map(|step| body.find(step).unwrap_or_else(|| panic!("{step} is missing")));
        assert!(order.is_sorted(), "{order:?}");
    }

    #[tokio::test]
    async fn the_guide_ends_when_the_card_or_the_window_is_closed() {
        let (events, mut inbox) = mpsc::unbounded_channel();
        let guide = Guide::new(events);
        let ended = tokio::time::timeout(Duration::from_secs(10), async {
            let (wait, closer) = (guide.wait_for_grant(), guide.clone());
            tokio::join!(wait, async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                closer.close();
            });
            inbox.close();
            guide.wait_for_grant().await;
        });
        ended.await.expect("the guide ended");
    }

    #[test]
    fn required_check_does_not_query_input_method() {
        let production = include_str!("permissions.rs")
            .rsplit_once("mod tests {")
            .map(|(src, _)| src)
            .expect("production source");
        let start = production.find("async fn check_required").expect("check_required");
        let body = production[start..]
            .split("async fn with_input_method")
            .next()
            .expect("check_required body");
        assert!(body.contains("PermId::Accessibility"));
        assert!(body.contains("PermId::Shell"));
        assert!(
            !body.contains("PermId::InputMethod"),
            "the settings spinner must not wait on optional IME status"
        );
    }

    #[test]
    fn spawn_check_publishes_required_permissions_before_input_method() {
        let production = include_str!("permissions.rs")
            .rsplit_once("mod tests {")
            .map(|(src, _)| src)
            .expect("production source");
        let start = production.find("async fn publish_check").expect("publish_check");
        let body = production[start..]
            .split("pub fn spawn_repair")
            .next()
            .expect("publish_check body");
        let first = body.find("send_event").expect("first snapshot");
        let ime = body.find("with_input_method").expect("IME fill-in");
        assert!(
            first < ime,
            "required Accessibility/Shell snapshot must reach the UI before the IME probe"
        );
    }
}
