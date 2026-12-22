//! What the desktop app does for the native Settings app (`macos/`).
//!
//! `FastabSettings.app` draws a window and nothing else. It has its own bundle
//! id, so macOS gives it its own Accessibility answer, its own login item and
//! its own code identity: `AXIsProcessTrusted` or `SMAppService.mainApp` asked
//! there would describe the wrong application. Everything that has to be asked
//! as Fastab, and every write to `settings.json`, therefore happens here, in the
//! desktop app. The window sends requests and is sent whole [`State`]s back.
//!
//! The protocol is one JSON value per line, like the rest of
//! [`settings_process`](crate::settings_process). Both ends are pinned by
//! `testdata/settings-protocol.json`, which the Swift tests read too.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use fastab_settings::settings;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::mpsc;
use tracing::{error, info, warn};

use crate::EventLoopProxy;
use crate::event::Event;
use crate::permissions::{
    self, Guide, GuideKind, PermId, PermReady, PermissionMergeState, PermissionSnapshot, merge_permission_snapshot,
};
use crate::settings_theme::{THEMES, ThemeAppearance};
use crate::update::{self, ReleaseInfo, StagedApp, UpdateState};

/// Raised when a message changes in a way an older window could not read. Both
/// ends ship in one bundle, so a mismatch means a half-replaced install.
const PROTOCOL_VERSION: u32 = 2;

/// The latest change of the login item asked for, by this window or an earlier
/// one. Changes run on several threads; only the latest may have the last word.
static LOGIN_ITEM_CHANGE: AtomicU64 = AtomicU64::new(0);
/// Held while the login item is changed.
static LOGIN_ITEM: Mutex<()> = Mutex::new(());

/// A setting the window may read and write, with the value it has when unset.
enum Kind {
    Bool(bool),
    Int {
        default: i64,
        min: i64,
        max: i64,
    },
    Choice(&'static str, &'static [&'static str]),
    /// One of [`THEMES`].
    Theme(&'static str),
    /// This window's own look: the system's, light or dark.
    Appearance,
    /// Free text; empty removes the preference.
    Text,
}

/// Everything the window shows. A key that is not here cannot be written by it.
const SETTINGS: &[(&str, Kind)] = &[
    ("dashboard.theme", Kind::Appearance),
    ("dashboard.language", Kind::Choice("system", &["system", "en", "zh-CN"])),
    ("autocomplete.theme", Kind::Theme("github-dark")),
    ("autocomplete.fontFamily", Kind::Text),
    (
        "autocomplete.fontSize",
        Kind::Int {
            default: 13,
            min: 10,
            max: 24,
        },
    ),
    (
        "autocomplete.width",
        Kind::Int {
            default: 300,
            min: 150,
            max: 800,
        },
    ),
    (
        "autocomplete.height",
        Kind::Int {
            default: 140,
            min: 80,
            max: 600,
        },
    ),
    ("autocomplete.overflow", Kind::Choice("scroll", &["scroll", "ellipsis"])),
    ("app.silentLaunch", Kind::Bool(false)),
    ("app.hideMenubarIcon", Kind::Bool(false)),
    ("autocomplete.onlyShowOnTab", Kind::Bool(false)),
    ("autocomplete.fuzzySearch", Kind::Bool(true)),
    ("autocomplete.firstTokenCompletion", Kind::Bool(false)),
    (
        "autocomplete.sortMethod",
        Kind::Choice("default", &["default", "alphabetical"]),
    ),
    ("autocomplete.navigateToHistory", Kind::Bool(false)),
    ("autocomplete.insertSpaceAutomatically", Kind::Bool(true)),
    ("autocomplete.hideAutoExecuteSuggestion", Kind::Bool(false)),
    ("autocomplete.immediatelyExecuteAfterSpace", Kind::Bool(false)),
    ("autocomplete.immediatelyRunDangerousCommands", Kind::Bool(false)),
    (
        "beta.history.mode",
        Kind::Choice("show", &["show", "history_only", "off"]),
    ),
    ("beta.history.allShells", Kind::Bool(false)),
    (update::KEY_DISABLE_AUTO_UPDATES, Kind::Bool(false)),
    (
        update::KEY_UPDATE_INTERVAL,
        Kind::Choice("daily", &["daily", "weekly", "monthly"]),
    ),
];

impl Kind {
    fn read(&self, key: &str) -> Value {
        match self {
            Self::Bool(default) => settings::get_bool_or(key, *default).into(),
            Self::Int { default, min, max } => settings::get_int_or(key, *default).clamp(*min, *max).into(),
            Self::Choice(default, _) | Self::Theme(default) => {
                settings::get_string_or(key, (*default).to_owned()).into()
            },
            Self::Appearance => appearance_of(&settings::get_string_or(key, String::new()))
                .name()
                .into(),
            Self::Text => settings::get_string_or(key, String::new()).into(),
        }
    }

    /// What to store for `value`, or `None` when the window may not write it.
    fn accept(&self, value: &Value) -> Option<Value> {
        match self {
            Self::Bool(_) => value.is_boolean().then(|| value.clone()),
            Self::Int { min, max, .. } => value.as_i64().map(|number| number.clamp(*min, *max).into()),
            Self::Choice(_, choices) => choices.contains(&value.as_str()?).then(|| value.clone()),
            Self::Theme(_) => {
                let id = value.as_str()?;
                THEMES.iter().any(|theme| theme.id == id).then(|| value.clone())
            },
            Self::Appearance => (appearance_of(value.as_str()?).name() == value.as_str()?).then(|| value.clone()),
            Self::Text => value
                .as_str()
                .map(|text| if text.is_empty() { Value::Null } else { value.clone() }),
        }
    }
}

/// The window offered the named themes too until 2.0.0-beta.4; one of those that
/// is still stored leaves its light or dark look.
fn appearance_of(theme: &str) -> ThemeAppearance {
    THEMES
        .iter()
        .find(|known| known.id.eq_ignore_ascii_case(theme))
        .map_or(ThemeAppearance::System, |known| known.appearance)
}

fn read_settings() -> Map<String, Value> {
    SETTINGS
        .iter()
        .map(|(key, kind)| ((*key).to_owned(), kind.read(key)))
        .collect()
}

fn accepted_setting(key: &str, value: &Value) -> Option<Value> {
    let (_, kind) = SETTINGS.iter().find(|(known, _)| *known == key)?;
    kind.accept(value)
}

/// From the window to the desktop app, beside the messages every Settings
/// process sends.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) enum Request {
    Set {
        key: String,
        value: Value,
    },
    SetLaunchAtLogin {
        enabled: bool,
    },
    /// `reset` shows "Checking" meanwhile, as "Check Again" does during setup.
    CheckPermissions {
        reset: bool,
    },
    Repair {
        permission: PermId,
    },
    RepairAll,
    /// The card beside System Settings was closed, or System Settings was.
    CloseGuide,
    /// Have macOS ask for Accessibility once more.
    PromptAgain,
    CheckUpdate,
    InstallUpdate,
    CancelUpdate,
    SkipUpdate,
    OpenLicenses,
}

/// From the desktop app to the window, beside `Show` and `Close`.
#[derive(Debug, Serialize)]
enum Message<'a> {
    Hello(&'a Hello),
    State(&'a State),
}

/// What cannot change while the window is open. Sent once, first.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Hello {
    protocol: u32,
    version: String,
    cli: String,
    accessibility_hint: Localized,
    links: Links,
    themes: Vec<Theme>,
}

#[derive(Debug, Serialize)]
struct Localized {
    en: String,
    zh: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Links {
    homepage: String,
    releases: String,
    issues: String,
}

#[derive(Debug, Serialize)]
struct Theme {
    id: String,
    name: Localized,
    appearance: &'static str,
    /// The completion list's colors; the window picks light or dark for `system`.
    popup: Option<Popup>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct Popup {
    background: u32,
    border: u32,
    text: u32,
    muted: u32,
    selected: u32,
    selected_text: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct State {
    settings: Map<String, Value>,
    permissions: Permissions,
    login_item: LoginItem,
    update: Update,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Permissions {
    accessibility: PermReady,
    shell: PermReady,
    input_method: PermReady,
    error: Option<String>,
    repairing: Option<PermId>,
    /// Set while the window should show the card beside System Settings.
    guide: Option<GuideKind>,
}

#[derive(Debug, Clone, Default, Serialize)]
struct LoginItem {
    enabled: bool,
    /// Why the system refused the last change.
    error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Update {
    phase: &'static str,
    message: Option<String>,
    release: Option<Release>,
    received: u64,
    total: u64,
    /// Seconds since the epoch.
    last_check: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    version: String,
    page_url: String,
    notes_en: Vec<String>,
    notes_zh: Vec<String>,
}

impl Release {
    fn of(release: &ReleaseInfo) -> Self {
        Self {
            version: release.version.clone(),
            page_url: release.page_url.clone(),
            notes_en: release.notes(false),
            notes_zh: release.notes(true),
        }
    }
}

impl Update {
    fn of(state: &UpdateState, last_check: Option<i64>) -> Self {
        let mut update = Self {
            phase: "idle",
            message: None,
            release: None,
            received: 0,
            total: 0,
            last_check,
        };
        match state {
            UpdateState::Idle => {},
            UpdateState::Checking => update.phase = "checking",
            UpdateState::UpToDate => update.phase = "upToDate",
            UpdateState::Available(release) => {
                update.phase = "available";
                update.release = Some(Release::of(release));
            },
            UpdateState::Downloading {
                release,
                received,
                total,
            } => {
                update.phase = "downloading";
                update.release = Some(Release::of(release));
                update.received = *received;
                update.total = *total;
            },
            UpdateState::Installing(release) => {
                update.phase = "installing";
                update.release = Some(Release::of(release));
            },
            UpdateState::Failed { message, release } => {
                update.phase = "failed";
                update.message = Some(message.clone());
                update.release = release.as_ref().map(Release::of);
            },
        }
        update
    }
}

fn hello() -> Hello {
    Hello {
        protocol: PROTOCOL_VERSION,
        version: update::current_version().to_owned(),
        cli: fastab_util::CLI_BINARY_NAME.to_owned(),
        accessibility_hint: accessibility_hint(),
        links: Links {
            homepage: fastab_util::consts::url::USER_MANUAL.to_owned(),
            releases: fastab_util::consts::url::RELEASE_NOTES.to_owned(),
            issues: fastab_util::consts::url::ISSUE_TRACKER.to_owned(),
        },
        themes: THEMES
            .iter()
            .map(|theme| Theme {
                id: theme.id.to_owned(),
                name: Localized {
                    en: theme.label_en.to_owned(),
                    zh: theme.label_zh.to_owned(),
                },
                appearance: theme.appearance.name(),
                // Resolving `system` reads AppKit's appearance, which belongs to
                // the main thread. The window knows its own.
                popup: (theme.appearance != ThemeAppearance::System).then(|| popup(theme.id)),
            })
            .collect(),
    }
}

fn popup(theme: &str) -> Popup {
    let colors = crate::overlay::overlay_theme_by_name(theme);
    Popup {
        background: colors.background,
        border: colors.border,
        text: colors.text,
        muted: colors.muted,
        selected: colors.selected,
        selected_text: colors.selected_text,
    }
}

/// How to grant Accessibility on this macOS version, in one line.
fn accessibility_hint() -> Localized {
    let drag = macos_utils::accessibility::current_os_supports_accessibility_drag();
    let (en, zh) = if drag {
        (
            "For Accessibility, drag Fastab from the card into the System Settings list. This page updates on its own.",
            "授予辅助功能时，把系统设置旁卡片里的 Fastab 拖进列表。授权后这里会自动更新。",
        )
    } else {
        (
            "For Accessibility, turn Fastab on in the System Settings list (or add it with +). This page updates on its own.",
            "授予辅助功能时，在系统设置的列表里打开 Fastab 的开关（或点 + 添加）。授权后这里会自动更新。",
        )
    };
    Localized {
        en: en.to_owned(),
        zh: zh.to_owned(),
    }
}

/// What reaches a session from the rest of the desktop app and its own tasks.
pub(crate) enum SessionEvent {
    Permissions(PermissionSnapshot),
    Guide(Option<GuideKind>),
    /// `settings.json` changed, here or in another process.
    SettingsChanged,
    LoginItem {
        /// The change it follows; an earlier one's news is out of date.
        round: u64,
        enabled: bool,
        /// `None` for a plain read, which leaves an earlier refusal on show.
        change: Option<Result<(), String>>,
    },
    UpdateChecked(Result<ReleaseInfo, String>),
    UpdateProgress {
        round: u64,
        received: u64,
        total: u64,
    },
    UpdateStaged {
        round: u64,
        result: Result<StagedApp, String>,
    },
}

/// One connected window.
pub(crate) struct Session {
    proxy: EventLoopProxy,
    events: mpsc::UnboundedSender<SessionEvent>,
    gate: PermissionSnapshot,
    repairing: Option<PermId>,
    guide: Guide,
    guide_shown: Option<GuideKind>,
    merge: PermissionMergeState,
    login_item: LoginItem,
    /// This window's last change of it, and whether the system still works on it.
    login_item_round: u64,
    login_item_changing: bool,
    update: UpdateState,
    update_cancel: Option<Arc<AtomicBool>>,
    update_round: u64,
    /// An update that replaces the app once the window has been told.
    staged: Option<(StagedApp, ReleaseInfo)>,
    /// Set when a repair that took the user to System Settings is over.
    raise_window: bool,
    last_sent: Option<Vec<u8>>,
    /// Something may have changed since the last state was made.
    dirty: bool,
}

impl Session {
    /// Has to be called with the tokio runtime entered.
    pub(crate) fn start(proxy: EventLoopProxy, events: mpsc::UnboundedSender<SessionEvent>) -> Self {
        let session = Self {
            proxy,
            guide: Guide::new(events.clone()),
            guide_shown: None,
            events,
            // Cheap to ask, and it tells the window which size to open at. The
            // check still decides which page it shows.
            gate: PermissionSnapshot {
                accessibility: if permissions::accessibility_is_missing() {
                    PermReady::Missing
                } else {
                    PermReady::Ready
                },
                ..PermissionSnapshot::checking()
            },
            repairing: None,
            merge: PermissionMergeState::default(),
            login_item: LoginItem::default(),
            login_item_round: 0,
            login_item_changing: false,
            update: UpdateState::Idle,
            update_cancel: None,
            update_round: 0,
            staged: None,
            raise_window: false,
            last_sent: None,
            dirty: true,
        };
        permissions::spawn_check(&session.proxy);
        session.read_login_item();
        session
    }

    pub(crate) fn hello_line() -> Vec<u8> {
        line(&Message::Hello(&hello()))
    }

    /// The state as a line, or `None` when the window already has it.
    /// Called after everything that happens, the permission poll included, so a
    /// state is only made once something could have changed.
    pub(crate) fn changed_state_line(&mut self) -> Option<Vec<u8>> {
        if !std::mem::take(&mut self.dirty) {
            return None;
        }
        let line = line(&Message::State(&self.state()));
        if self.last_sent.as_ref() == Some(&line) {
            return None;
        }
        self.last_sent = Some(line.clone());
        Some(line)
    }

    fn state(&self) -> State {
        State {
            settings: read_settings(),
            permissions: Permissions {
                accessibility: self.gate.accessibility,
                shell: self.gate.shell,
                input_method: self.gate.input_method,
                error: self.gate.error.clone(),
                repairing: self.repairing,
                guide: self.guide_shown,
            },
            login_item: self.login_item.clone(),
            update: Update::of(&self.update, update::last_update_check()),
        }
    }

    pub(crate) fn handle(&mut self, request: Request) {
        // The window shows a change before it is confirmed. Answer every
        // request, so that a refused one is taken back there.
        self.last_sent = None;
        self.dirty = true;
        match request {
            Request::Set { key, value } => self.set(&key, &value),
            Request::SetLaunchAtLogin { enabled } => self.set_login_item(enabled),
            Request::CheckPermissions { reset } => {
                if reset && self.repairing.is_none() {
                    self.gate = PermissionSnapshot::checking();
                }
                self.check_permissions();
                self.read_login_item();
            },
            Request::Repair { permission } => {
                if self.repairing.is_none() {
                    self.repairing = Some(permission);
                    self.gate.error = None;
                    self.merge.active_repair_generation =
                        Some(permissions::spawn_repair(&self.proxy, permission, &self.guide));
                }
            },
            Request::RepairAll => {
                if self.repairing.is_none() {
                    // In the order they are repaired; the window assumes the same.
                    self.repairing = Some(match (self.gate.accessibility, self.gate.shell) {
                        (PermReady::Ready, PermReady::Missing) => PermId::Shell,
                        _ => PermId::Accessibility,
                    });
                    self.merge.active_repair_generation = Some(permissions::spawn_repair_all(&self.proxy, &self.guide));
                }
            },
            Request::CloseGuide => self.guide.close(),
            Request::PromptAgain => {
                if self.guide_shown.is_some() {
                    permissions::prompt_again();
                }
            },
            Request::CheckUpdate => self.check_update(),
            Request::InstallUpdate => self.install_update(),
            Request::CancelUpdate => self.cancel_update(),
            Request::SkipUpdate => {
                if let Some(release) = self.offered_release() {
                    update::set_skipped_version(Some(&release.version));
                    self.update = UpdateState::Idle;
                }
            },
            Request::OpenLicenses => open_licenses(),
        }
    }

    pub(crate) fn on_event(&mut self, event: SessionEvent) {
        self.dirty = true;
        match event {
            SessionEvent::Permissions(snapshot) => {
                let before = self.repairing;
                merge_permission_snapshot(&mut self.gate, &mut self.repairing, &mut self.merge, snapshot);
                if before == Some(PermId::Accessibility) && self.repairing.is_none() {
                    self.raise_window = true;
                }
            },
            SessionEvent::Guide(kind) => self.guide_shown = kind,
            SessionEvent::SettingsChanged => {},
            SessionEvent::LoginItem { round, .. } if round != self.login_item_round => {},
            SessionEvent::LoginItem { enabled, change, .. } => {
                self.login_item.enabled = enabled;
                self.login_item_changing = false;
                match change {
                    Some(Ok(())) => self.login_item.error = None,
                    Some(Err(message)) => self.login_item.error = Some(message),
                    None => {},
                }
            },
            SessionEvent::UpdateChecked(result) => self.update_checked(result),
            SessionEvent::UpdateProgress { round, received, total } => {
                if round == self.update_round {
                    if let UpdateState::Downloading {
                        received: shown_received,
                        total: shown_total,
                        ..
                    } = &mut self.update
                    {
                        (*shown_received, *shown_total) = (received, total);
                    }
                }
            },
            SessionEvent::UpdateStaged { round, result } => self.update_staged(round, result),
        }
    }

    /// Whether the window should come forward again. Answers once.
    pub(crate) fn take_raise_window(&mut self) -> bool {
        std::mem::take(&mut self.raise_window)
    }

    /// A page was asked for; `/updates?check=1` also starts the check.
    pub(crate) fn on_show(&mut self, path: Option<&str>) {
        if path.is_some_and(|path| path.contains("update") && path.contains("check=1")) {
            self.check_update();
        }
    }

    pub(crate) fn check_permissions(&self) {
        // A repair owns the next snapshot. Another check would advance the
        // generation and make the repair's result look stale.
        if self.repairing.is_none() {
            permissions::spawn_check(&self.proxy);
        }
    }

    /// A grant changed in System Settings shows without reopening the window,
    /// and a revoked one too.
    pub(crate) fn poll_accessibility(&self) {
        if self.repairing.is_some() || self.gate.accessibility == PermReady::Checking {
            return;
        }
        let ready = !permissions::accessibility_is_missing();
        if ready != (self.gate.accessibility == PermReady::Ready) {
            // Also asks this session to check again.
            self.proxy.send_event(Event::ReloadAccessibility).ok();
        }
    }

    fn set(&self, key: &str, value: &Value) {
        match accepted_setting(key, value) {
            Some(value) => store(&self.proxy, key, value),
            None => warn!(key, "Refusing a setting the Settings window may not write"),
        }
    }

    fn read_login_item(&self) {
        // The change under way reports the result.
        if self.login_item_changing {
            return;
        }
        let round = self.login_item_round;
        let events = self.events.clone();
        tokio::task::spawn_blocking(move || {
            let enabled = pooled(login_item_enabled);
            events
                .send(SessionEvent::LoginItem {
                    round,
                    enabled,
                    change: None,
                })
                .ok();
        });
    }

    /// Shows the change before the system has made it: the answer to the request
    /// goes out at once, and the old value in it would turn the switch back.
    fn expect_login_item(&mut self, enabled: bool) -> u64 {
        self.login_item_round = LOGIN_ITEM_CHANGE.fetch_add(1, Ordering::SeqCst) + 1;
        self.login_item_changing = true;
        self.login_item.enabled = enabled;
        self.login_item_round
    }

    fn set_login_item(&mut self, enabled: bool) {
        let round = self.expect_login_item(enabled);
        let events = self.events.clone();
        let proxy = self.proxy.clone();
        tokio::task::spawn_blocking(move || {
            let _one_at_a_time = LOGIN_ITEM.lock().unwrap_or_else(|err| err.into_inner());
            if LOGIN_ITEM_CHANGE.load(Ordering::SeqCst) != round {
                return;
            }
            let (enabled, change) = pooled(|| {
                let change = fastab_integrations::login_item::set_enabled(enabled).map_err(|err| {
                    error!(%err, "Failed to update login item");
                    err.to_string()
                });
                (login_item_enabled(), change)
            });
            if change.is_ok() {
                // The desktop app reads this at launch; keep it in step, also
                // when the window has closed meanwhile.
                store(&proxy, "app.launchOnStartup", enabled.into());
            }
            events
                .send(SessionEvent::LoginItem {
                    round,
                    enabled,
                    change: Some(change),
                })
                .ok();
        });
    }

    fn offered_release(&self) -> Option<ReleaseInfo> {
        match &self.update {
            UpdateState::Available(release)
            | UpdateState::Failed {
                release: Some(release), ..
            } => Some(release.clone()),
            _ => None,
        }
    }

    fn check_update(&mut self) {
        if matches!(
            self.update,
            UpdateState::Checking | UpdateState::Downloading { .. } | UpdateState::Installing(_)
        ) {
            return;
        }
        self.update = UpdateState::Checking;
        self.dirty = true;
        let events = self.events.clone();
        tokio::spawn(async move {
            let result = update::fetch_latest_release().await;
            events.send(SessionEvent::UpdateChecked(result)).ok();
        });
    }

    fn update_checked(&mut self, result: Result<ReleaseInfo, String>) {
        if !matches!(self.update, UpdateState::Checking) {
            return;
        }
        self.update = match result {
            Ok(release) => {
                update::record_last_check();
                if update::is_newer(&release.version, update::current_version()) {
                    UpdateState::Available(release)
                } else {
                    UpdateState::UpToDate
                }
            },
            Err(message) => UpdateState::Failed { message, release: None },
        };
    }

    fn install_update(&mut self) {
        let Some(release) = self.offered_release() else {
            return;
        };
        let Some(target) = update::can_replace_current_app() else {
            // A development build, or a volume that cannot be written.
            if let Err(err) = fastab_util::open_url(&release.page_url) {
                error!(%err, "Failed to open release page");
            }
            return;
        };

        self.update_round = self.update_round.wrapping_add(1);
        let round = self.update_round;
        let cancel = Arc::new(AtomicBool::new(false));
        self.update_cancel = Some(cancel.clone());
        self.update = UpdateState::Downloading {
            release: release.clone(),
            received: 0,
            total: release.size,
        };

        let events = self.events.clone();
        tokio::spawn(async move {
            let progress = events.clone();
            let mut last_sent = 0u64;
            let result = update::download_and_stage(&release, target, cancel, move |received, total| {
                if received == total || received.saturating_sub(last_sent) >= 128 * 1024 {
                    last_sent = received;
                    progress
                        .send(SessionEvent::UpdateProgress { round, received, total })
                        .ok();
                }
            })
            .await;
            if let Err(undelivered) = events.send(SessionEvent::UpdateStaged { round, result }) {
                discard(undelivered.0);
            }
        });
    }

    fn update_staged(&mut self, round: u64, result: Result<StagedApp, String>) {
        let release = match &self.update {
            UpdateState::Downloading { release, .. } if round == self.update_round => release.clone(),
            // Cancelled meanwhile.
            _ => {
                discard(SessionEvent::UpdateStaged { round, result });
                return;
            },
        };
        self.update_cancel = None;
        self.update = match result {
            Ok(staged) => {
                self.staged = Some((staged, release.clone()));
                UpdateState::Installing(release)
            },
            Err(message) if message == "cancelled" => UpdateState::Available(release),
            Err(message) => UpdateState::Failed {
                message,
                release: Some(release),
            },
        };
    }

    /// Hands a verified update to the installer and quits. Returns true when the
    /// state changed because that failed. `window` is the Settings process,
    /// which runs from the bundle about to be replaced.
    pub(crate) fn install_staged(&mut self, window: Option<u32>) -> bool {
        let Some((staged, release)) = self.staged.take() else {
            return false;
        };
        let wait_for: Vec<u32> = std::iter::once(std::process::id()).chain(window).collect();
        match update::spawn_swap_and_relaunch(&staged, &wait_for) {
            Ok(()) => {
                info!(version = %release.version, "Update staged; quitting to swap and relaunch");
                self.proxy.send_event(Event::Quit).ok();
                false
            },
            Err(message) => {
                staged.cleanup();
                self.dirty = true;
                self.update = UpdateState::Failed {
                    message,
                    release: Some(release),
                };
                true
            },
        }
    }

    fn cancel_update(&mut self) {
        if matches!(self.update, UpdateState::Installing(_)) {
            return;
        }
        if let Some(cancel) = self.update_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.update_round = self.update_round.wrapping_add(1);
        let release = match &self.update {
            UpdateState::Downloading { release, .. } => Some(release.clone()),
            _ => self.offered_release(),
        };
        if let Some(release) = release {
            self.update = UpdateState::Available(release);
        }
    }

    /// The window is gone: a download nobody watches stops, and one that just
    /// finished leaves no files. A repair goes on, as it always has.
    pub(crate) fn finish(mut self, mut events: mpsc::UnboundedReceiver<SessionEvent>) {
        self.cancel_update();
        events.close();
        while let Ok(event) = events.try_recv() {
            discard(event);
        }
    }
}

fn store(proxy: &EventLoopProxy, key: &str, value: Value) {
    match settings::set_value(key, value) {
        // The file watcher says so too, but only after the file system does.
        Ok(()) => {
            proxy.send_event(Event::ReloadCredentials).ok();
        },
        Err(err) => error!(%err, key, "Failed to write setting"),
    }
}

fn discard(event: SessionEvent) {
    if let SessionEvent::UpdateStaged { result: Ok(staged), .. } = event {
        staged.cleanup();
    }
}

fn line(message: &Message<'_>) -> Vec<u8> {
    let mut line = serde_json::to_vec(message).expect("a message is plain data");
    line.push(b'\n');
    line
}

/// The system's own answer, falling back to the saved preference when it cannot
/// be read.
fn login_item_enabled() -> bool {
    fastab_integrations::login_item::is_enabled()
        .unwrap_or_else(|_| settings::get_bool_or("app.launchOnStartup", false))
}

/// These run on tokio's blocking threads, which have no autorelease pool.
fn pooled<T>(work: impl FnOnce() -> T) -> T {
    objc2::rc::autoreleasepool(|_| work())
}

fn open_licenses() {
    let Ok(resources) = fastab_util::directories::resources_path() else {
        return;
    };
    let notices = resources.join("Licenses/THIRD_PARTY_NOTICES.txt");
    match tokio::process::Command::new("/usr/bin/open").arg(notices).spawn() {
        // tokio reaps it.
        Ok(_child) => {},
        Err(err) => error!(%err, "Failed to open the license notices"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const FIXTURE: &str = include_str!("../testdata/settings-protocol.json");

    fn fixture() -> Value {
        serde_json::from_str(FIXTURE).expect("the fixture is JSON")
    }

    fn release() -> ReleaseInfo {
        ReleaseInfo {
            version: "2.0.0".into(),
            download_url: "https://example.com/a.dmg".into(),
            asset_name: "a.dmg".into(),
            page_url: "https://example.com/v2.0.0".into(),
            size: 200,
            body: "- Faster\n- Smaller\n".into(),
        }
    }

    fn session() -> (
        Session,
        mpsc::UnboundedReceiver<SessionEvent>,
        crate::event_loop::EventLoopReceiver,
    ) {
        let (proxy, app_events) = crate::event_loop::channel();
        let (events, inbox) = mpsc::unbounded_channel();
        let session = Session {
            proxy,
            guide: Guide::new(events.clone()),
            guide_shown: None,
            events,
            gate: PermissionSnapshot::checking(),
            repairing: None,
            merge: PermissionMergeState::default(),
            login_item: LoginItem::default(),
            login_item_round: 0,
            login_item_changing: false,
            update: UpdateState::Idle,
            update_cancel: None,
            update_round: 0,
            staged: None,
            raise_window: false,
            last_sent: None,
            dirty: true,
        };
        (session, inbox, app_events)
    }

    /// `macos/Tests` decodes the same file.
    #[test]
    fn hello_is_written_as_the_fixture_has_it() {
        let hello = Hello {
            protocol: PROTOCOL_VERSION,
            version: "2.0.0-beta.2".into(),
            cli: "ftab".into(),
            accessibility_hint: Localized {
                en: "hint".into(),
                zh: "提示".into(),
            },
            links: Links {
                homepage: "https://example.com/home".into(),
                releases: "https://example.com/releases".into(),
                issues: "https://example.com/issues".into(),
            },
            themes: vec![
                Theme {
                    id: "system".into(),
                    name: Localized {
                        en: "System".into(),
                        zh: "跟随系统".into(),
                    },
                    appearance: "system",
                    popup: None,
                },
                Theme {
                    id: "nord".into(),
                    name: Localized {
                        en: "Nord".into(),
                        zh: "Nord".into(),
                    },
                    appearance: "dark",
                    popup: Some(Popup {
                        background: 1,
                        border: 2,
                        text: 3,
                        muted: 4,
                        selected: 5,
                        selected_text: 6,
                    }),
                },
            ],
        };
        assert_eq!(
            serde_json::to_value(Message::Hello(&hello)).unwrap(),
            fixture()["hello"]
        );
    }

    #[test]
    fn state_is_written_as_the_fixture_has_it() {
        let state = State {
            settings: Map::from_iter([
                ("autocomplete.fuzzySearch".to_owned(), json!(true)),
                ("autocomplete.fontSize".to_owned(), json!(13)),
                ("dashboard.language".to_owned(), json!("zh-CN")),
            ]),
            permissions: Permissions {
                accessibility: PermReady::Missing,
                shell: PermReady::Ready,
                input_method: PermReady::Checking,
                error: Some("refused".into()),
                repairing: Some(PermId::InputMethod),
                guide: Some(GuideKind::Toggle),
            },
            login_item: LoginItem {
                enabled: true,
                error: None,
            },
            update: Update::of(
                &UpdateState::Downloading {
                    release: release(),
                    received: 50,
                    total: 200,
                },
                Some(1_700_000_000),
            ),
        };
        assert_eq!(
            serde_json::to_value(Message::State(&state)).unwrap(),
            fixture()["state"]
        );
    }

    #[test]
    fn every_request_in_the_fixture_is_understood() {
        let requests: Vec<Request> = serde_json::from_value(fixture()["requests"].clone()).unwrap();
        assert_eq!(
            requests,
            vec![
                Request::Set {
                    key: "autocomplete.fontSize".into(),
                    value: json!(14),
                },
                Request::Set {
                    key: "autocomplete.fuzzySearch".into(),
                    value: json!(false),
                },
                Request::Set {
                    key: "autocomplete.theme".into(),
                    value: json!("nord"),
                },
                Request::SetLaunchAtLogin { enabled: true },
                Request::CheckPermissions { reset: true },
                Request::Repair {
                    permission: PermId::InputMethod,
                },
                Request::RepairAll,
                Request::CloseGuide,
                Request::PromptAgain,
                Request::CheckUpdate,
                Request::InstallUpdate,
                Request::CancelUpdate,
                Request::SkipUpdate,
                Request::OpenLicenses,
            ]
        );
    }

    #[test]
    fn this_window_is_light_dark_or_as_the_system() {
        for look in ["system", "light", "dark"] {
            assert_eq!(accepted_setting("dashboard.theme", &json!(look)), Some(json!(look)));
        }
        assert_eq!(accepted_setting("dashboard.theme", &json!("nord")), None);
        assert_eq!(appearance_of("nord"), ThemeAppearance::Dark);
        assert_eq!(appearance_of("claude-light"), ThemeAppearance::Light);
        assert_eq!(appearance_of(""), ThemeAppearance::System);
        assert_eq!(appearance_of("gone"), ThemeAppearance::System);
    }

    #[test]
    fn only_listed_settings_with_the_right_type_can_be_written() {
        assert_eq!(
            accepted_setting("autocomplete.fuzzySearch", &json!(false)),
            Some(json!(false))
        );
        assert_eq!(accepted_setting("autocomplete.fuzzySearch", &json!("no")), None);
        assert_eq!(accepted_setting("autocomplete.fontSize", &json!(99)), Some(json!(24)));
        assert_eq!(accepted_setting("autocomplete.fontSize", &json!(1.5)), None);
        assert_eq!(
            accepted_setting("autocomplete.theme", &json!("nord")),
            Some(json!("nord"))
        );
        assert_eq!(accepted_setting("autocomplete.theme", &json!("../x")), None);
        assert_eq!(accepted_setting("beta.history.mode", &json!("sometimes")), None);
        // "System Default" removes the font.
        assert_eq!(
            accepted_setting("autocomplete.fontFamily", &json!("")),
            Some(Value::Null)
        );
        // A history command is run by a shell; the window has no field for it.
        assert_eq!(accepted_setting("beta.history.customCommand", &json!("x")), None);
        // Only the login item request may change this one.
        assert_eq!(accepted_setting("app.launchOnStartup", &json!(true)), None);
    }

    #[test]
    fn every_default_is_a_value_the_window_could_write_back() {
        for (key, kind) in SETTINGS {
            let default = match kind {
                Kind::Bool(value) => json!(value),
                Kind::Int { default, min, max } => {
                    assert!(min <= default && default <= max, "{key}");
                    json!(default)
                },
                Kind::Choice(value, _) | Kind::Theme(value) => json!(value),
                Kind::Appearance => json!("light"),
                Kind::Text => json!("Menlo"),
            };
            assert_eq!(kind.accept(&default), Some(default), "{key}");
        }
    }

    #[test]
    fn an_unchanged_state_is_not_sent_twice_but_every_request_is_answered() {
        let (mut session, _inbox, _app) = session();
        assert!(session.changed_state_line().is_some());
        assert!(session.changed_state_line().is_none());
        // Refused, so the state is the same, and the window has to hear it.
        session.handle(Request::Set {
            key: "unknown".into(),
            value: json!(true),
        });
        assert!(session.changed_state_line().is_some());
    }

    #[test]
    fn the_login_item_switch_follows_the_last_change_only() {
        let (mut session, _inbox, _app) = session();
        let first = session.expect_login_item(true);
        assert!(session.login_item.enabled, "the answer to the request shows the change");
        let second = session.expect_login_item(false);
        session.on_event(SessionEvent::LoginItem {
            round: first,
            enabled: true,
            change: Some(Ok(())),
        });
        assert!(!session.login_item.enabled);
        assert!(session.login_item_changing);
        // The system refused, so the switch goes back.
        session.on_event(SessionEvent::LoginItem {
            round: second,
            enabled: true,
            change: Some(Err("refused".into())),
        });
        assert!(session.login_item.enabled);
        assert!(!session.login_item_changing);
        assert_eq!(session.login_item.error.as_deref(), Some("refused"));
    }

    #[test]
    fn a_cancelled_download_goes_back_to_the_offer_and_its_late_result_is_dropped() {
        let (mut session, _inbox, _app) = session();
        let cancel = Arc::new(AtomicBool::new(false));
        session.update_round = 7;
        session.update_cancel = Some(cancel.clone());
        session.update = UpdateState::Downloading {
            release: release(),
            received: 0,
            total: 200,
        };
        session.on_event(SessionEvent::UpdateProgress {
            round: 7,
            received: 100,
            total: 200,
        });
        assert!(matches!(session.update, UpdateState::Downloading { received: 100, .. }));

        session.handle(Request::CancelUpdate);
        assert!(cancel.load(Ordering::Relaxed));
        assert_eq!(session.update, UpdateState::Available(release()));
        session.on_event(SessionEvent::UpdateStaged {
            round: 7,
            result: Err("cancelled".into()),
        });
        assert_eq!(session.update, UpdateState::Available(release()));
        assert!(!session.install_staged(None));
    }

    #[test]
    fn a_failed_download_keeps_the_release_to_retry() {
        let (mut session, _inbox, _app) = session();
        session.update = UpdateState::Downloading {
            release: release(),
            received: 0,
            total: 200,
        };
        session.on_event(SessionEvent::UpdateStaged {
            round: 0,
            result: Err("offline".into()),
        });
        assert_eq!(
            session.update,
            UpdateState::Failed {
                message: "offline".into(),
                release: Some(release()),
            }
        );
        assert_eq!(session.offered_release(), Some(release()));
    }

    #[test]
    fn the_window_comes_forward_once_after_an_accessibility_repair() {
        let (mut session, _inbox, _app) = session();
        session.repairing = Some(PermId::Accessibility);
        session.merge.active_repair_generation = Some(3);
        session.on_event(SessionEvent::Permissions(PermissionSnapshot {
            accessibility: PermReady::Ready,
            shell: PermReady::Ready,
            input_method: PermReady::Checking,
            error: None,
            generation: 3,
            completes_repair: true,
        }));
        assert_eq!(session.repairing, None);
        assert!(session.take_raise_window());
        assert!(!session.take_raise_window());
    }
}
