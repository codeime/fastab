//! Native GPUI settings window styled after macOS System Settings & SnipLite:
//! top preference toolbar, colored icon tiles, grouped cards with inset
//! hairline separators, and an integrated GitHub Releases updater.

#![allow(unexpected_cfgs)]

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui::prelude::*;

use gpui::{
    AnchoredPositionMode, App, Bounds, ClipboardItem, Context, Entity, FocusHandle, Image, ImageFormat, MouseButton,
    ScrollHandle, SharedString, TitlebarOptions, WindowBounds, WindowHandle, WindowOptions, anchored, deferred, div,
    img, linear_color_stop, linear_gradient, point, px, rgb, size,
};
use tao::event_loop::ControlFlow;
use tracing::{error, info};

use crate::EventLoopProxy;
use crate::event::Event;
use crate::permissions::{self, PermId, PermReady, PermissionSnapshot};
use crate::update::{self, ReleaseInfo, UpdateState};
#[cfg(target_os = "macos")]
use crate::webview::menu::{Minimize, Zoom};

pub const SETTINGS_WINDOW_TITLE: &str = "Settings";

const SETTINGS_TITLEBAR_H: f32 = 34.0;
const SETTINGS_TRAFFIC_LIGHT_X: f32 = 12.0;
const SETTINGS_TRAFFIC_LIGHT_Y: f32 = 11.0;
// A sidebar beside ~500pt of content, as macOS System Settings lays itself
// out. The window keeps one size, so a page change never jumps it around, and
// a long page scrolls.
const SIDEBAR_W: f32 = 220.0;
const WIN_W: f32 = 760.0;
const WIN_H: f32 = 600.0;
/// The permission gate and "All set" pages hold a few rows, so the window
/// shrinks to this while they are on show and grows back for the settings.
const SETUP_W: f32 = 560.0;
const SETUP_H: f32 = 520.0;
/// Seconds the "All set" page stays before the window closes by itself.
const SETUP_DONE_SECONDS: u32 = 6;
// Temporarily hide the AI settings surface without changing saved AI consent
// or configuration. Avoid constructing its credential/save tasks while hidden.
const AI_SETTINGS_VISIBLE: bool = false;

// macOS System Settings icon tile colors (matching SnipLite's IconTile palette).
const TILE_BLUE: u32 = 0x007aff;
const TILE_INDIGO: u32 = 0x5856d6;
const TILE_PURPLE: u32 = 0xaf52de;
const TILE_PINK: u32 = 0xff2d55;
const TILE_RED: u32 = 0xff3b30;
const TILE_ORANGE: u32 = 0xff9500;
const TILE_GREEN: u32 = 0x34c759;
const TILE_TEAL: u32 = 0x30b0c7;
const TILE_GRAY: u32 = 0x8e8e93;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Appearance,
    General,
    Behavior,
    Permissions,
    Updates,
    Ai,
    About,
}

mod ai;
mod icons;
mod input;
mod theme;
pub(crate) use icons::SettingsAssets;
use icons::{Icon, icon};
#[cfg(test)]
use theme::ThemeAppearance;
use theme::{Chrome, THEMES};

/// Every pop-up menu in the window. At most one is open at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuId {
    InterfaceTheme,
    CompletionTheme,
    Language,
    Font,
    Overflow,
    Sort,
    HistoryMode,
    UpdateInterval,
}

impl MenuId {
    const COUNT: usize = 8;
}

/// One entry of a pop-up menu. `swatch` is a (fill, border) color dot shown
/// before the label, as the theme menus have.
#[derive(Clone)]
struct MenuOption {
    label: SharedString,
    value: SharedString,
    swatch: Option<(u32, u32)>,
}

impl MenuOption {
    fn new(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            swatch: None,
        }
    }
}

type MenuPick = Rc<dyn Fn(&mut SettingsWindow, SharedString, &mut Context<'_, SettingsWindow>)>;

#[derive(Clone, Copy)]
struct OpenMenu {
    id: MenuId,
    highlighted: usize,
}

#[derive(Clone)]
struct MenuControls {
    menu: Option<OpenMenu>,
    focus: Vec<FocusHandle>,
    scroll: ScrollHandle,
}

impl MenuControls {
    fn new(cx: &mut App) -> Self {
        Self {
            menu: None,
            focus: (0..MenuId::COUNT).map(|_| cx.focus_handle().tab_stop(true)).collect(),
            scroll: ScrollHandle::new(),
        }
    }

    fn open(&mut self, id: MenuId, highlighted: usize) {
        self.menu = Some(OpenMenu { id, highlighted });
        self.scroll.scroll_to_item(highlighted);
    }
}

/// Where the first-run permission flow stands. Settings open straight away
/// when nothing was ever missing; once the gate has been shown, granting the
/// last required permission shows an "All set" page that closes the window, as
/// SnipLite's permission window does, or opens the settings on request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SetupFlow {
    NotShown,
    Gate,
    Done { remaining: u32 },
    Finished,
}

/// The system's own answer, falling back to the saved preference when it
/// cannot be read.
fn launch_at_login_enabled() -> bool {
    fastab_integrations::login_item::is_enabled()
        .unwrap_or_else(|_| fastab_settings::settings::get_bool_or("app.launchOnStartup", false))
}

fn shows_permission_gate(gate: &PermissionSnapshot) -> bool {
    !gate.still_checking() && !gate.all_ready()
}

const FONTS: &[&str] = &["Menlo", "Monaco", "Hack", "SF Mono", "JetBrains Mono"];

pub struct SettingsWindow {
    section: Section,
    proxy: EventLoopProxy,
    gate: PermissionSnapshot,
    repairing: Option<PermId>,
    permission_merge: PermissionMergeState,
    copied_doctor: bool,
    copied_version: bool,
    menus: MenuControls,
    setup: SetupFlow,
    /// The last title given to the window, so it is set only when it changes.
    window_title: SharedString,
    /// Whether the system will open FasTab at login. Read from the system
    /// (System Settings → Login Items can change it), not from settings.json.
    login_enabled: bool,
    /// A "Launch at Login" change the system refused, shown under that card.
    login_error: Option<String>,
    /// Whether the window has the smaller setup size.
    compact: bool,
    /// Whether a page other than "Checking" has been shown. The first one only
    /// corrects the size the window opened with, so it must not animate.
    size_settled: bool,
    update_state: UpdateState,
    update_cancel: Option<Arc<AtomicBool>>,
    update_round: u64,
    ai: Option<Entity<ai::AiSettings>>,
}

pub type SettingsHandle = WindowHandle<SettingsWindow>;

impl SettingsWindow {
    fn clear_ai_draft(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(ai) = &self.ai {
            ai.update(cx, |ai, cx| ai.clear_draft(cx));
        }
    }

    fn zh() -> bool {
        locale_is_zh()
    }

    fn set_bool(&mut self, key: &str, value: bool, cx: &mut Context<'_, Self>) {
        if let Err(err) = fastab_settings::settings::set_value(key, value) {
            error!(%err, key, "Failed to write setting");
            return;
        }
        self.proxy.send_event(Event::ReloadCredentials).ok();
        cx.notify();
    }

    fn set_string(&mut self, key: &str, value: impl Into<serde_json::Value>, cx: &mut Context<'_, Self>) {
        if let Err(err) = fastab_settings::settings::set_value(key, value) {
            error!(%err, key, "Failed to write setting");
            return;
        }
        self.proxy.send_event(Event::ReloadCredentials).ok();
        cx.notify();
    }

    fn set_int(&mut self, key: &str, value: i64, cx: &mut Context<'_, Self>) {
        self.set_string(key, value, cx);
    }

    /// Registers or removes the login item, then shows what the system did.
    /// A refused change leaves the switch where the system has it and says why
    /// under the card, as SnipLite does, instead of saving a preference the
    /// system ignores.
    fn set_launch_at_login(&mut self, value: bool, cx: &mut Context<'_, Self>) {
        match fastab_integrations::login_item::set_enabled(value) {
            Ok(()) => {
                self.login_error = None;
                self.login_enabled = launch_at_login_enabled();
                // The desktop app reads this at launch; keep it in step.
                self.set_bool("app.launchOnStartup", self.login_enabled, cx);
            },
            Err(err) => {
                error!(%err, "Failed to update login item");
                self.login_error = Some(err.to_string());
                self.login_enabled = launch_at_login_enabled();
            },
        }
        cx.notify();
    }

    fn start_update_check(&mut self, cx: &mut Context<'_, Self>) {
        if matches!(
            self.update_state,
            UpdateState::Checking | UpdateState::Downloading { .. } | UpdateState::Installing(_)
        ) {
            return;
        }
        self.update_state = UpdateState::Checking;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = tokio::spawn(update::fetch_latest_release()).await;
            let outcome = match result {
                Ok(res) => res,
                Err(err) => Err(format!("Update check task failed: {err}")),
            };
            let _ = this.update(cx, |this, cx| {
                // Don't clobber an install started while this check was in flight.
                if matches!(
                    this.update_state,
                    UpdateState::Downloading { .. } | UpdateState::Installing(_)
                ) {
                    return;
                }
                match outcome {
                    Ok(release) => {
                        update::record_last_check();
                        if update::is_newer(&release.version, update::current_version()) {
                            this.update_state = UpdateState::Available(release);
                        } else {
                            this.update_state = UpdateState::UpToDate;
                        }
                    },
                    Err(message) => {
                        this.update_state = UpdateState::Failed { message, release: None };
                    },
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_update_install(&mut self, cx: &mut Context<'_, Self>) {
        let release = match &self.update_state {
            UpdateState::Available(r) => r.clone(),
            UpdateState::Failed { release: Some(r), .. } => r.clone(),
            _ => return,
        };

        let Some(target_app) = update::can_replace_current_app() else {
            // App cannot be replaced where it lives (e.g. dev build or read-only volume):
            // open the GitHub Release page instead, matching SnipLite.
            if let Err(err) = fastab_util::open_url(&release.page_url) {
                error!(%err, "Failed to open release page");
            }
            return;
        };

        self.update_round = self.update_round.wrapping_add(1);
        let round = self.update_round;
        let cancel = Arc::new(AtomicBool::new(false));
        self.update_cancel = Some(cancel.clone());
        self.update_state = UpdateState::Downloading {
            release: release.clone(),
            received: 0,
            total: release.size,
        };
        cx.notify();

        let (progress_tx, progress_rx) = flume::unbounded::<(u64, u64)>();
        let release_for_dl = release.clone();
        let cancel_for_dl = cancel.clone();

        // Pump download progress smoothly into GPUI without flooding re-renders.
        let progress_release = release.clone();
        cx.spawn(async move |this, cx| {
            while let Ok((received, total)) = progress_rx.recv_async().await {
                // Drain any newer queued progress values so we paint the latest percentage.
                let mut latest = (received, total);
                while let Ok(next) = progress_rx.try_recv() {
                    latest = next;
                }
                let keep_going = this
                    .update(cx, |this, cx| {
                        if this.update_round != round {
                            return false;
                        }
                        if matches!(this.update_state, UpdateState::Downloading { .. }) {
                            this.update_state = UpdateState::Downloading {
                                release: progress_release.clone(),
                                received: latest.0,
                                total: latest.1,
                            };
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(80)).await;
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let result = tokio::spawn(async move {
                let mut last_sent = 0u64;
                let staged = update::download_and_stage(&release_for_dl, target_app, cancel_for_dl, |rec, tot| {
                    if rec == tot || rec.saturating_sub(last_sent) >= 64 * 1024 {
                        last_sent = rec;
                        let _ = progress_tx.send((rec, tot));
                    }
                })
                .await;
                drop(progress_tx);
                staged
            })
            .await;

            let outcome = match result {
                Ok(res) => res,
                Err(err) => Err(format!("Download task failed: {err}")),
            };

            let _ = this.update(cx, |this, cx| {
                if this.update_round != round {
                    if let Ok(staged) = outcome {
                        staged.cleanup();
                    }
                    return;
                }
                this.update_cancel = None;
                match outcome {
                    Ok(staged) => {
                        this.update_state = UpdateState::Installing(release.clone());
                        cx.notify();
                        let mut wait_pids = vec![std::process::id()];
                        if let Some(desktop_pid) = update::desktop_running_pid() {
                            if desktop_pid != std::process::id() {
                                wait_pids.push(desktop_pid);
                            }
                        }
                        match update::spawn_swap_and_relaunch(&staged, &wait_pids) {
                            Ok(()) => {
                                info!(version = %release.version, "Update staged; quitting to swap and relaunch");
                                this.proxy.send_event(Event::ControlFlow(ControlFlow::Exit)).ok();
                            },
                            Err(message) => {
                                staged.cleanup();
                                this.update_state = UpdateState::Failed {
                                    message,
                                    release: Some(release),
                                };
                                cx.notify();
                            },
                        }
                    },
                    Err(message) if message == "cancelled" => {
                        this.update_state = UpdateState::Available(release);
                        cx.notify();
                    },
                    Err(message) => {
                        this.update_state = UpdateState::Failed {
                            message,
                            release: Some(release),
                        };
                        cx.notify();
                    },
                }
            });
        })
        .detach();
    }

    fn cancel_update(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(cancel) = self.update_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.update_round = self.update_round.wrapping_add(1);
        match &self.update_state {
            UpdateState::Downloading { release, .. } => {
                self.update_state = UpdateState::Available(release.clone());
            },
            UpdateState::Failed {
                release: Some(release), ..
            } => {
                self.update_state = UpdateState::Available(release.clone());
            },
            _ => {},
        }
        cx.notify();
    }

    fn skip_update(&mut self, cx: &mut Context<'_, Self>) {
        let version = match &self.update_state {
            UpdateState::Available(r) => Some(r.version.clone()),
            UpdateState::Failed { release: Some(r), .. } => Some(r.version.clone()),
            _ => None,
        };
        if let Some(v) = version {
            update::set_skipped_version(Some(&v));
            self.update_state = UpdateState::Idle;
            cx.notify();
        }
    }
}

fn section_title(section: Section, zh: bool) -> &'static str {
    match (section, zh) {
        (Section::Appearance, true) => "外观",
        (Section::Appearance, false) => "Appearance",
        (Section::General, true) => "通用",
        (Section::General, false) => "General",
        (Section::Behavior, true) => "补全",
        (Section::Behavior, false) => "Completion",
        (Section::Permissions, true) => "权限",
        (Section::Permissions, false) => "Permissions",
        (Section::Updates, true) => "更新",
        (Section::Updates, false) => "Updates",
        (Section::Ai, _) => "AI",
        (Section::About, true) => "关于",
        (Section::About, false) => "About",
    }
}

impl SettingsWindow {
    /// Starts the "All set" countdown; the window closes when it runs out.
    fn start_setup_countdown(&mut self, handle: Option<SettingsHandle>, cx: &mut Context<'_, Self>) {
        self.setup = SetupFlow::Done {
            remaining: SETUP_DONE_SECONDS,
        };
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                // `None`: "Open Settings" was chosen, a permission went missing
                // again, or the window is gone.
                let left = this
                    .update(cx, |this, cx| {
                        let SetupFlow::Done { remaining } = this.setup else {
                            return None;
                        };
                        let remaining = remaining.saturating_sub(1);
                        if remaining > 0 {
                            this.setup = SetupFlow::Done { remaining };
                            cx.notify();
                        }
                        Some(remaining)
                    })
                    .ok()
                    .flatten();
                match left {
                    Some(0) => {
                        if let Some(handle) = handle {
                            cx.update(|cx| close_after_setup(&handle, cx));
                        }
                        break;
                    },
                    Some(_) => {},
                    None => break,
                }
            }
        })
        .detach();
    }

    /// Leaves the setup pages for the settings.
    fn finish_setup(&mut self, cx: &mut Context<'_, Self>) {
        self.setup = SetupFlow::Finished;
        cx.notify();
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut gpui::Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let chrome = Chrome::current();
        let entity = cx.entity();
        let zh = Self::zh();
        let section = self.section;
        let menus = self.menus.clone();

        let handle = window.window_handle().downcast::<SettingsWindow>();

        // The page decides what the user sees; the permission pages come first.
        enum Page {
            Checking,
            Gate,
            Done(u32),
            Settings,
        }
        let page = if self.gate.still_checking() && !matches!(self.setup, SetupFlow::Done { .. }) {
            Page::Checking
        } else if shows_permission_gate(&self.gate) {
            self.setup = SetupFlow::Gate;
            Page::Gate
        } else {
            if self.setup == SetupFlow::Gate {
                self.start_setup_countdown(handle, cx);
            }
            match self.setup {
                SetupFlow::Done { remaining } => Page::Done(remaining),
                _ => Page::Settings,
            }
        };

        // Named after the page on show, as SnipLite's and System Settings' are.
        let title: SharedString = match page {
            Page::Settings => section_title(section, zh).into(),
            _ => (if zh { "FasTab 权限" } else { "FasTab Permissions" }).into(),
        };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }

        // A check in progress keeps whatever size the window has, so "Check
        // Again" on the gate does not grow and shrink it.
        let compact = match page {
            Page::Gate | Page::Done(_) => Some(true),
            Page::Settings => Some(false),
            Page::Checking => None,
        };
        if let Some(compact) = compact {
            let animate = std::mem::replace(&mut self.size_settled, true);
            if compact != self.compact {
                self.compact = compact;
                let (width, height) = window_size(compact);
                // Outside this frame: resizing calls back into the window.
                cx.spawn(async move |_, _| resize_settings_window(width, height, animate))
                    .detach();
            }
        }

        let root = div()
            .id("ec-settings")
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .overflow_hidden()
            .bg(rgb(chrome.bg))
            .text_color(rgb(chrome.text))
            .text_size(px(13.))
            .font_family(".AppleSystemUIFont")
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            });
        #[cfg(target_os = "macos")]
        let root = root
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window());

        match page {
            Page::Checking => return root.child(permission_checking_page(zh, chrome, &menus, entity)),
            Page::Gate => {
                return root.child(permission_gate_page(
                    zh,
                    chrome,
                    self.gate.clone(),
                    self.repairing,
                    &menus,
                    entity,
                ));
            },
            Page::Done(remaining) => return root.child(permission_done_page(zh, chrome, remaining, handle, entity)),
            Page::Settings => {},
        }

        let sidebar = settings_sidebar(section, zh, chrome, entity.clone());
        let content = div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(chrome.bg))
            .child(content_title_bar(section, zh, chrome))
            .child(
                div()
                    .id(("ec-settings-main", section as u32))
                    .flex_1()
                    .min_w(px(0.))
                    .min_h(px(0.))
                    .flex()
                    .flex_col()
                    .px(px(24.))
                    .pt(px(4.))
                    .pb(px(24.))
                    .overflow_y_scroll()
                    .child(
                        // A flex column stretches each page to the full width;
                        // in block layout a row was as wide as its own text.
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .child(match section {
                                Section::Appearance => {
                                    appearance_page(zh, chrome, entity.clone(), &menus).into_any_element()
                                },
                                Section::General => general_page(
                                    zh,
                                    chrome,
                                    entity,
                                    &menus,
                                    self.login_enabled,
                                    self.login_error.clone(),
                                )
                                .into_any_element(),
                                Section::Behavior => behavior_page(zh, chrome, entity, &menus).into_any_element(),
                                Section::Permissions => {
                                    permissions_page(zh, chrome, entity, self.gate.clone(), self.repairing)
                                        .into_any_element()
                                },
                                Section::Updates => {
                                    updates_page(zh, chrome, entity, &menus, &self.update_state).into_any_element()
                                },
                                Section::Ai => self
                                    .ai
                                    .as_ref()
                                    .map_or_else(|| div().into_any_element(), |ai| ai.clone().into_any_element()),
                                Section::About => {
                                    about_page(zh, chrome, entity, self.copied_doctor, self.copied_version)
                                        .into_any_element()
                                },
                            }),
                    ),
            );

        root.flex_row().child(sidebar).child(content)
    }
}

/// The left column of macOS System Settings: a "Settings" heading under the
/// traffic lights, then one row per page with its colored tile, the page on
/// show filled with the accent color.
fn settings_sidebar(section: Section, zh: bool, chrome: Chrome, entity: Entity<SettingsWindow>) -> impl IntoElement {
    let tabs: &[(Section, Icon, u32)] = &[
        (Section::Appearance, Icon::Appearance, TILE_INDIGO),
        (Section::General, Icon::Gear, TILE_GRAY),
        (Section::Behavior, Icon::Keyboard, TILE_BLUE),
        (Section::Permissions, Icon::ShieldCheck, TILE_GREEN),
        (Section::Updates, Icon::Download, TILE_TEAL),
        (Section::Ai, Icon::Sparkle, TILE_PURPLE),
        (Section::About, Icon::Info, TILE_GRAY),
    ];

    let mut list = div().w_full().flex().flex_col().gap(px(4.)).px(px(10.));
    for &(id, glyph, color) in tabs {
        if id == Section::Ai && !AI_SETTINGS_VISIBLE {
            continue;
        }
        let active = section == id;
        let entity = entity.clone();
        list = list.child(
            div()
                .id(("ec-settings-tab", id as u32))
                .w_full()
                .h(px(36.))
                .px(px(8.))
                .rounded(px(8.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .cursor_pointer()
                .when(active, |this| this.bg(rgb(chrome.accent)))
                .when(!active, |this| this.hover(|style| style.bg(rgb(chrome.selection))))
                .child(sized_icon_tile(glyph, color, 24., 14.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(14.))
                        .text_color(rgb(if active { 0xffffff } else { chrome.text }))
                        .child(section_title(id, zh)),
                )
                .on_mouse_down(MouseButton::Left, move |_e, _w, cx| {
                    entity.update(cx, |this, cx| {
                        if this.section != id {
                            this.clear_ai_draft(cx);
                        }
                        this.section = id;
                        this.menus.menu = None;
                        cx.notify();
                    });
                }),
        );
    }

    div()
        .id("ec-settings-sidebar")
        .w(px(SIDEBAR_W))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .bg(rgb(chrome.sidebar))
        .border_r_1()
        .border_color(rgb(chrome.sidebar_border))
        // The traffic lights sit in this strip.
        .child(div().h(px(SETTINGS_TITLEBAR_H + 8.)).flex_none())
        .child(
            div()
                .mx(px(18.))
                .mb(px(12.))
                .text_size(px(20.))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(chrome.text))
                .child(if zh { "设置" } else { "Settings" }),
        )
        .child(list)
}

/// The strip above a page: the window's drag area, holding the page title on
/// the left, as System Settings shows it in its toolbar.
fn content_title_bar(section: Section, zh: bool, chrome: Chrome) -> impl IntoElement {
    div()
        .w_full()
        .flex_none()
        .h(px(SETTINGS_TITLEBAR_H + 18.))
        .px(px(24.))
        .pt(px(10.))
        .flex()
        .flex_row()
        .items_center()
        .text_size(px(15.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(rgb(chrome.text))
        .child(section_title(section, zh))
}

/// SnipLite's `IconTile`: a rounded square of color, a little lighter at the
/// top, holding a white symbol.
fn icon_tile(glyph: Icon, color: u32) -> impl IntoElement {
    sized_icon_tile(glyph, color, 26., 15.)
}

fn sized_icon_tile(glyph: Icon, color: u32, side: f32, glyph_size: f32) -> impl IntoElement {
    div()
        .w(px(side))
        .h(px(side))
        .flex_none()
        .rounded(px(side * 0.24))
        .bg(linear_gradient(
            180.,
            linear_color_stop(rgb(lighten(color, 0.22)), 0.),
            linear_color_stop(rgb(color), 1.),
        ))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(glyph, glyph_size, 0xffffff))
}

/// `color` blended toward white by `amount` (0..=1).
fn lighten(color: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let value = ((color >> shift) & 0xff) as f32;
        ((value + (255. - value) * amount).round() as u32).min(255) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// The real application icon (the 256px rendition of the bundle's icon),
/// decoded once per process.
fn app_icon(side: f32) -> impl IntoElement {
    static IMAGE: OnceLock<Arc<Image>> = OnceLock::new();
    let image = IMAGE
        .get_or_init(|| {
            Arc::new(Image::from_bytes(
                ImageFormat::Png,
                include_bytes!("../icons/128x128@2x.png").to_vec(),
            ))
        })
        .clone();
    img(image).w(px(side)).h(px(side)).flex_none()
}

/// Grouped card with optional muted section title above and footnote below,
/// matching SnipLite's `section(_:_:_:)`.
fn section_card(
    title: Option<&str>,
    foot: Option<String>,
    chrome: Chrome,
    children: impl IntoElement,
) -> impl IntoElement {
    section_card_with_note(title, foot, false, chrome, children)
}

/// `section_card` whose note under the card can be an error, in red.
fn section_card_with_note(
    title: Option<&str>,
    foot: Option<String>,
    foot_is_error: bool,
    chrome: Chrome,
    children: impl IntoElement,
) -> impl IntoElement {
    div()
        .w_full()
        .min_w(px(0.))
        .flex_none()
        .flex()
        .flex_col()
        .mb(px(18.))
        .when_some(title.map(str::to_string), |this, heading| {
            this.child(
                div()
                    .pl(px(10.))
                    .mb(px(6.))
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(chrome.muted))
                    .child(heading),
            )
        })
        .child(
            div()
                .w_full()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .rounded(px(10.))
                .overflow_hidden()
                .bg(rgb(chrome.card))
                .border_1()
                .border_color(rgb(chrome.separator))
                .child(children),
        )
        .when_some(foot, |this, note| {
            this.child(
                div()
                    .px(px(10.))
                    .mt(px(6.))
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(rgb(if foot_is_error { chrome.danger } else { chrome.muted }))
                    .child(note),
            )
        })
}

/// Compatibility wrappers used by `settings_ui::ai`.
fn card(title: &str, chrome: Chrome, children: impl IntoElement) -> impl IntoElement {
    section_card(Some(title), None, chrome, children)
}

fn row(
    label: &str,
    description: Option<&str>,
    chrome: Chrome,
    last: bool,
    control: impl IntoElement,
) -> impl IntoElement {
    setting_row(None, label, description, chrome, last, false, control)
}

/// Inset hairline divider inside a grouped card: starts under the text column
/// (48px from left when rows have icon tiles), matching macOS System Settings.
fn inset_divider(chrome: Chrome, with_icon: bool) -> impl IntoElement {
    div()
        .w_full()
        .pl(px(if with_icon { 48. } else { 12. }))
        .pr(px(12.))
        .child(div().w_full().h(px(1.)).bg(rgb(chrome.separator)))
}

fn setting_row(
    icon: Option<(Icon, u32)>,
    label: &str,
    description: Option<&str>,
    chrome: Chrome,
    first: bool,
    dimmed: bool,
    control: impl IntoElement,
) -> impl IntoElement {
    let has_icon = icon.is_some();
    let mut left = div().flex().flex_col().flex_1().min_w(px(0.)).gap(px(2.));
    left = left.child(
        div()
            .text_size(px(13.))
            .text_color(rgb(chrome.text))
            .child(label.to_string()),
    );
    if let Some(description) = description {
        left = left.child(
            div()
                .text_size(px(11.))
                .line_height(px(15.))
                .whitespace_normal()
                .text_color(rgb(chrome.muted))
                .child(description.to_string()),
        );
    }

    let content = div()
        .w_full()
        .min_w(px(0.))
        .min_h(px(44.))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.))
        .px(px(12.))
        .py(px(8.))
        .when(dimmed, |this| this.opacity(0.45))
        .when_some(icon, |this, (glyph, color)| this.child(icon_tile(glyph, color)))
        .child(left)
        .child(div().flex_none().child(control));

    div()
        .w_full()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .when(!first, |this| this.child(inset_divider(chrome, has_icon)))
        .child(content)
}

fn toggle(id: SharedString, checked: bool, chrome: Chrome, on_click: impl Fn(&mut App) + 'static) -> impl IntoElement {
    switch(id, checked, true, chrome, on_click)
}

/// A switch; a disabled one keeps the arrow cursor and ignores clicks.
fn switch(
    id: SharedString,
    checked: bool,
    enabled: bool,
    chrome: Chrome,
    on_click: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w(px(36.))
        .flex_none()
        .h(px(20.))
        .rounded(px(10.))
        .bg(rgb(if checked { chrome.accent } else { chrome.track_off }))
        .flex()
        .flex_row()
        .items_center()
        .px(px(2.))
        .child(
            div()
                .w(px(16.))
                .flex_none()
                .h(px(16.))
                .rounded(px(8.))
                .bg(rgb(0xffffff))
                .shadow_sm()
                .when(checked, |this| this.ml(px(16.))),
        )
        .when(enabled, |this| {
            this.cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_e, _w, cx| on_click(cx))
        })
}

fn stepper(
    id: &'static str,
    value: i64,
    min: i64,
    max: i64,
    step: i64,
    chrome: Chrome,
    on_set: impl Fn(i64, &mut App) + 'static,
) -> impl IntoElement {
    let on_set = std::rc::Rc::new(on_set);
    let dec = {
        let on_set = on_set.clone();
        move |_e: &gpui::MouseDownEvent, _w: &mut gpui::Window, cx: &mut App| {
            on_set((value - step).clamp(min, max), cx);
        }
    };
    let inc = {
        let on_set = on_set;
        move |_e: &gpui::MouseDownEvent, _w: &mut gpui::Window, cx: &mut App| {
            on_set((value + step).clamp(min, max), cx);
        }
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .id((id, 0u32))
                .w(px(22.))
                .h(px(22.))
                .rounded(px(6.))
                .bg(rgb(chrome.separator))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child("−")
                .on_mouse_down(MouseButton::Left, dec),
        )
        .child(
            div()
                .min_w(px(34.))
                .flex()
                .justify_center()
                .text_size(px(12.))
                .child(value.to_string()),
        )
        .child(
            div()
                .id((id, 1u32))
                .w(px(22.))
                .h(px(22.))
                .rounded(px(6.))
                .bg(rgb(chrome.separator))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child("+")
                .on_mouse_down(MouseButton::Left, inc),
        )
}

fn action_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
    chrome: Chrome,
    on_click: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .px(px(11.))
        .py(px(5.))
        .rounded(px(6.))
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .bg(rgb(if enabled && primary {
            chrome.accent
        } else {
            chrome.separator
        }))
        .text_color(rgb(if !enabled {
            chrome.muted
        } else if primary {
            chrome.accent_text
        } else {
            chrome.text
        }))
        .when(enabled, |this| {
            this.cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_e, _w, cx| on_click(cx))
        })
        .child(label.into())
}

fn theme_color_dot(color: u32, border: u32) -> impl IntoElement {
    div()
        .size(px(11.))
        .flex_none()
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(border))
        .bg(rgb(color))
}

fn completion_theme_preview(current: &str, zh: bool) -> impl IntoElement {
    let palette = crate::overlay::overlay_theme_by_name(current);
    let mut list = div()
        .w_full()
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(palette.border))
        .bg(rgb(palette.background))
        .text_color(rgb(palette.text))
        .font_family("Menlo")
        .text_size(px(12.))
        .overflow_hidden()
        .child(
            div()
                .px(px(12.))
                .py(px(7.))
                .text_color(rgb(palette.muted))
                .border_b_1()
                .border_color(rgb(palette.border))
                .child("$ git ch"),
        );
    for (index, (command, description)) in [
        ("checkout", if zh { "切换分支" } else { "Switch branches" }),
        ("cherry-pick", if zh { "应用指定提交" } else { "Apply a commit" }),
        ("check-ref-format", if zh { "检查引用名称" } else { "Validate a ref" }),
    ]
    .iter()
    .enumerate()
    {
        let selected = index == 0;
        list = list.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .px(px(12.))
                .py(px(7.))
                .bg(rgb(if selected { palette.selected } else { palette.background }))
                .text_color(rgb(if selected { palette.selected_text } else { palette.text }))
                .child((*command).to_string())
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(if selected { palette.selected_text } else { palette.muted }))
                        .child((*description).to_string()),
                ),
        );
    }
    list
}

/// A pop-up button, as SnipLite's `NSPopUpButton` rows: the chosen value with
/// a chevron, opening a list under it. Arrow keys move, Return or Space picks,
/// Escape or Tab closes.
#[allow(clippy::too_many_arguments)]
fn dropdown(
    id: MenuId,
    options: Vec<MenuOption>,
    current: &str,
    width: f32,
    enabled: bool,
    chrome: Chrome,
    menus: &MenuControls,
    entity: Entity<SettingsWindow>,
    on_pick: MenuPick,
) -> impl IntoElement {
    let options = Rc::new(options);
    let selected = options
        .iter()
        .position(|option| option.value.eq_ignore_ascii_case(current));
    let opened = enabled && menus.menu.is_some_and(|menu| menu.id == id);
    let focus = menus.focus[id as usize].clone();
    let shown = selected.map(|index| options[index].clone());
    let label: SharedString = shown.as_ref().map_or_else(
        || SharedString::from(current.to_string()),
        |option| option.label.clone(),
    );
    let click_entity = entity.clone();
    let key_entity = entity.clone();
    let key_options = options.clone();
    let key_pick = on_pick.clone();
    let start = selected.unwrap_or(0);

    let mut trigger = div()
        .id(("ec-menu", id as u32))
        .track_focus(&focus)
        .tab_stop(enabled)
        .w_full()
        .h(px(26.))
        .pl(px(9.))
        .pr(px(6.))
        .flex()
        .items_center()
        .gap(px(7.))
        .rounded(px(6.))
        .text_size(px(12.))
        .border_1()
        .border_color(rgb(if opened { chrome.accent } else { chrome.separator }))
        .bg(rgb(chrome.card))
        .when_some(shown.and_then(|option| option.swatch), |this, (fill, border)| {
            this.child(theme_color_dot(fill, border))
        })
        .child(div().flex_1().min_w(px(0.)).truncate().child(label))
        .child(icon(Icon::ChevronDown, 12., chrome.muted));
    if enabled {
        trigger = trigger
            .cursor_pointer()
            .hover(|style| style.border_color(rgb(chrome.accent)))
            .focus(|style| style.border_color(rgb(chrome.accent)))
            .on_mouse_down(MouseButton::Left, move |_event, window, cx| {
                focus.focus(window, cx);
                click_entity.update(cx, |this, cx| {
                    if opened {
                        this.menus.menu = None;
                    } else {
                        this.menus.open(id, start);
                    }
                    cx.notify();
                });
                cx.stop_propagation();
            })
            .on_key_down(move |event, window, cx| {
                let key = event.keystroke.key.as_str();
                if !matches!(key, "up" | "down" | "enter" | "space" | "escape" | "tab") {
                    return;
                }
                key_entity.update(cx, |this, cx| {
                    match (key, this.menus.menu) {
                        ("escape" | "tab", _) => this.menus.menu = None,
                        ("enter" | "space", Some(menu)) if menu.id == id => {
                            this.menus.menu = None;
                            if let Some(option) = key_options.get(menu.highlighted) {
                                key_pick(this, option.value.clone(), cx);
                            }
                        },
                        ("up" | "down", Some(menu)) if menu.id == id => {
                            let next = if key == "up" {
                                menu.highlighted.saturating_sub(1)
                            } else {
                                (menu.highlighted + 1).min(key_options.len().saturating_sub(1))
                            };
                            this.menus.open(id, next);
                        },
                        ("up" | "down" | "enter" | "space", _) => this.menus.open(id, start),
                        _ => {},
                    }
                    cx.notify();
                });
                if key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                }
                cx.stop_propagation();
            });
    }

    let mut root = div().relative().w(px(width)).flex_none().child(trigger);
    if let Some(open) = menus.menu.filter(|menu| enabled && menu.id == id) {
        let outside_entity = entity.clone();
        let mut list = div()
            .id(("ec-menu-list", id as u32))
            .min_w(px(width))
            .max_h(px(300.))
            .p(px(4.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(chrome.separator))
            .bg(rgb(chrome.card))
            .shadow_lg()
            .occlude()
            .overflow_y_scroll()
            .track_scroll(&menus.scroll)
            .on_mouse_down_out(move |_event, _window, cx| {
                outside_entity.update(cx, |this, cx| {
                    if this.menus.menu.is_some_and(|menu| menu.id == id) {
                        this.menus.menu = None;
                        cx.notify();
                    }
                });
            });
        for (index, option) in options.iter().enumerate() {
            let entity = entity.clone();
            let on_pick = on_pick.clone();
            let value = option.value.clone();
            let is_selected = selected == Some(index);
            list = list.child(
                div()
                    .id(("ec-menu-option", index as u32))
                    .h(px(26.))
                    .flex_none()
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(5.))
                    .text_size(px(12.))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .bg(rgb(if index == open.highlighted {
                        chrome.selection
                    } else {
                        chrome.card
                    }))
                    .text_color(rgb(chrome.text))
                    .hover(|style| style.bg(rgb(chrome.selection)))
                    .child(
                        div()
                            .w(px(12.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .when(is_selected, |this| this.child(icon(Icon::Check, 12., chrome.accent))),
                    )
                    .when_some(option.swatch, |this, (fill, border)| {
                        this.child(theme_color_dot(fill, border))
                    })
                    .child(div().flex_1().child(option.label.clone()))
                    .on_mouse_down(MouseButton::Left, move |_event, _window, cx| {
                        let value = value.clone();
                        entity.update(cx, |this, cx| {
                            this.menus.menu = None;
                            on_pick(this, value, cx);
                            cx.notify();
                        });
                        cx.stop_propagation();
                    }),
            );
        }
        // `Local` counts from where layout would put the menu, which as the
        // trigger's sibling is already below it. This layer over the trigger
        // makes that the trigger's own top-left: 26pt of trigger, 4pt of gap.
        root = root.child(
            div().absolute().top_0().left_0().size_full().child(
                deferred(
                    anchored()
                        .position_mode(AnchoredPositionMode::Local)
                        .position(point(px(0.), px(30.)))
                        .snap_to_window_with_margin(px(12.))
                        .child(list),
                )
                .with_priority(1),
            ),
        );
    }
    root
}

/// A dropdown over fixed `(label, value)` pairs.
#[allow(clippy::too_many_arguments)]
fn static_dropdown(
    id: MenuId,
    options: &[(&'static str, &'static str)],
    current: &str,
    width: f32,
    enabled: bool,
    chrome: Chrome,
    menus: &MenuControls,
    entity: Entity<SettingsWindow>,
    on_pick: impl Fn(&mut SettingsWindow, SharedString, &mut Context<'_, SettingsWindow>) + 'static,
) -> impl IntoElement {
    let options = options
        .iter()
        .map(|(label, value)| MenuOption::new(*label, *value))
        .collect();
    dropdown(
        id,
        options,
        current,
        width,
        enabled,
        chrome,
        menus,
        entity,
        Rc::new(on_pick),
    )
}

/// One of the two theme menus: every catalog theme with its popup swatch.
fn theme_dropdown(
    id: MenuId,
    key: &'static str,
    current: &str,
    zh: bool,
    chrome: Chrome,
    menus: &MenuControls,
    entity: Entity<SettingsWindow>,
) -> impl IntoElement {
    let options = THEMES
        .iter()
        .map(|theme| {
            let palette = crate::overlay::overlay_theme_by_name(theme.id);
            MenuOption {
                label: (if zh { theme.label_zh } else { theme.label_en }).into(),
                value: theme.id.into(),
                swatch: Some((palette.background, palette.border)),
            }
        })
        .collect();
    dropdown(
        id,
        options,
        current,
        184.,
        true,
        chrome,
        menus,
        entity,
        Rc::new(
            move |this: &mut SettingsWindow, value: SharedString, cx: &mut Context<'_, SettingsWindow>| {
                this.set_string(key, value.to_string(), cx);
            },
        ),
    )
}

fn language_options(zh: bool) -> &'static [(&'static str, &'static str)] {
    if zh {
        &[("跟随系统", "system"), ("English", "en"), ("简体中文", "zh-CN")]
    } else {
        &[("Follow System", "system"), ("English", "en"), ("简体中文", "zh-CN")]
    }
}

fn language_select(
    id_prefix: &'static str,
    zh: bool,
    chrome: Chrome,
    menus: &MenuControls,
    entity: Entity<SettingsWindow>,
) -> impl IntoElement {
    let lang = fastab_settings::settings::get_string_or("dashboard.language", "system".into());
    // Older builds saved "zh"; it shows as Simplified Chinese.
    let current = match lang.as_str() {
        "en" => "en",
        "zh-CN" | "zh" => "zh-CN",
        _ => "system",
    };
    div().id(id_prefix).child(static_dropdown(
        MenuId::Language,
        language_options(zh),
        current,
        140.,
        true,
        chrome,
        menus,
        entity,
        |this, value, cx| this.set_string("dashboard.language", value.to_string(), cx),
    ))
}

/// The permission pages render before the toolbar, so this is the only language
/// control a first-run window can reach. The menu sits under the titlebar band:
/// that strip drags the window, and clicks there do not reach this view.
fn permission_language_bar(
    id_prefix: &'static str,
    zh: bool,
    chrome: Chrome,
    menus: &MenuControls,
    entity: Entity<SettingsWindow>,
) -> impl IntoElement {
    div()
        .w_full()
        .flex_none()
        .flex()
        .flex_col()
        .child(div().h(px(SETTINGS_TITLEBAR_H)).flex_none())
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(10.))
                .px(px(24.))
                .pt(px(6.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(chrome.muted))
                        .child(if zh { "显示语言" } else { "Display Language" }.to_string()),
                )
                .child(language_select(id_prefix, zh, chrome, menus, entity)),
        )
}

fn appearance_page(zh: bool, chrome: Chrome, entity: Entity<SettingsWindow>, menus: &MenuControls) -> impl IntoElement {
    let interface_theme = fastab_settings::settings::get_string_or("dashboard.theme", "system".into());
    let theme = fastab_settings::settings::get_string_or("autocomplete.theme", "github-dark".into());
    let font = fastab_settings::settings::get_string_or("autocomplete.fontFamily", String::new());
    let font_size = fastab_settings::settings::get_int_or("autocomplete.fontSize", 13);
    let width = fastab_settings::settings::get_int_or("autocomplete.width", 300);
    let height = fastab_settings::settings::get_int_or("autocomplete.height", 140);
    let overflow = fastab_settings::settings::get_string_or("autocomplete.overflow", "scroll".into());

    let mut font_options = vec![MenuOption::new(if zh { "系统默认" } else { "System Default" }, "")];
    if !font.is_empty() && !FONTS.contains(&font.as_str()) {
        font_options.push(MenuOption::new(font.clone(), font.clone()));
    }
    font_options.extend(FONTS.iter().map(|name| MenuOption::new(*name, *name)));
    let font_menu = dropdown(
        MenuId::Font,
        font_options,
        &font,
        184.,
        true,
        chrome,
        menus,
        entity.clone(),
        Rc::new(
            |this: &mut SettingsWindow, value: SharedString, cx: &mut Context<'_, SettingsWindow>| {
                let payload = if value.is_empty() {
                    serde_json::Value::Null
                } else {
                    serde_json::Value::String(value.to_string())
                };
                this.set_string("autocomplete.fontFamily", payload, cx);
            },
        ),
    );

    let size_entity = entity.clone();
    let width_entity = entity.clone();
    let height_entity = entity.clone();

    div()
        .w_full()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .child(section_card(
            Some(if zh { "外观" } else { "Theme" }),
            None,
            chrome,
            div()
                .child(setting_row(
                    Some((Icon::Appearance, TILE_GRAY)),
                    if zh { "界面主题" } else { "Interface Theme" },
                    None,
                    chrome,
                    true,
                    false,
                    theme_dropdown(
                        MenuId::InterfaceTheme,
                        "dashboard.theme",
                        &interface_theme,
                        zh,
                        chrome,
                        menus,
                        entity.clone(),
                    ),
                ))
                .child(setting_row(
                    Some((Icon::Sparkle, TILE_INDIGO)),
                    if zh { "补全主题" } else { "Completion Theme" },
                    Some(if zh {
                        "仅改变终端中补全弹窗的外观"
                    } else {
                        "Appearance of terminal suggestions"
                    }),
                    chrome,
                    false,
                    false,
                    theme_dropdown(
                        MenuId::CompletionTheme,
                        "autocomplete.theme",
                        &theme,
                        zh,
                        chrome,
                        menus,
                        entity.clone(),
                    ),
                ))
                .child(inset_divider(chrome, false))
                .child(
                    div()
                        .px(px(12.))
                        .py(px(12.))
                        .child(completion_theme_preview(&theme, zh)),
                ),
        ))
        .child(section_card(
            Some(if zh { "字体与尺寸" } else { "Typography & Size" }),
            None,
            chrome,
            div()
                .child(setting_row(
                    Some((Icon::Type, TILE_BLUE)),
                    if zh { "字体名称" } else { "Font Family" },
                    Some(if zh {
                        "补全弹窗使用的等宽字体"
                    } else {
                        "Font used in the autocomplete popup"
                    }),
                    chrome,
                    true,
                    false,
                    font_menu,
                ))
                .child(setting_row(
                    Some((Icon::TextSize, TILE_TEAL)),
                    if zh { "字体大小" } else { "Font Size" },
                    None,
                    chrome,
                    false,
                    false,
                    stepper(
                        "font-size",
                        font_size.clamp(10, 24),
                        10,
                        24,
                        1,
                        chrome,
                        move |value, cx| {
                            size_entity.update(cx, |this, cx| this.set_int("autocomplete.fontSize", value, cx));
                        },
                    ),
                ))
                .child(setting_row(
                    Some((Icon::ArrowsLeftRight, TILE_PURPLE)),
                    if zh { "最大宽度" } else { "Max Width" },
                    None,
                    chrome,
                    false,
                    false,
                    stepper(
                        "max-width",
                        width.clamp(150, 800),
                        150,
                        800,
                        10,
                        chrome,
                        move |value, cx| {
                            width_entity.update(cx, |this, cx| this.set_int("autocomplete.width", value, cx));
                        },
                    ),
                ))
                .child(setting_row(
                    Some((Icon::ArrowsUpDown, TILE_PURPLE)),
                    if zh { "最大高度" } else { "Max Height" },
                    None,
                    chrome,
                    false,
                    false,
                    stepper(
                        "max-height",
                        height.clamp(80, 600),
                        80,
                        600,
                        10,
                        chrome,
                        move |value, cx| {
                            height_entity.update(cx, |this, cx| this.set_int("autocomplete.height", value, cx));
                        },
                    ),
                ))
                .child(setting_row(
                    Some((Icon::Ellipsis, TILE_ORANGE)),
                    if zh { "超长文本" } else { "Long Text" },
                    Some(if zh {
                        "滚动选中项，或使用省略号截断"
                    } else {
                        "Scroll the selected item or ellipsize"
                    }),
                    chrome,
                    false,
                    false,
                    static_dropdown(
                        MenuId::Overflow,
                        if zh {
                            &[("滚动", "scroll"), ("省略", "ellipsis")]
                        } else {
                            &[("Scroll", "scroll"), ("Ellipsis", "ellipsis")]
                        },
                        overflow.as_str(),
                        120.,
                        true,
                        chrome,
                        menus,
                        entity,
                        |this, value, cx| this.set_string("autocomplete.overflow", value.to_string(), cx),
                    ),
                )),
        ))
}

fn general_page(
    zh: bool,
    chrome: Chrome,
    entity: Entity<SettingsWindow>,
    menus: &MenuControls,
    launch: bool,
    login_error: Option<String>,
) -> impl IntoElement {
    let silent = fastab_settings::settings::get_bool_or("app.silentLaunch", false);
    let show_menubar_icon = !fastab_settings::settings::get_bool_or("app.hideMenubarIcon", false);
    let e = |entity: &Entity<SettingsWindow>| entity.clone();

    let foot = login_error.map(|err| {
        if zh {
            format!("无法更改登录项：{err}")
        } else {
            format!("Could not change the login item: {err}")
        }
    });

    div()
        .w_full()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .child(section_card_with_note(
            Some(if zh { "应用" } else { "App" }),
            foot,
            true,
            chrome,
            div()
                .child(bool_row(
                    Some((Icon::Power, TILE_PINK)),
                    if zh { "登录时打开" } else { "Launch at Login" },
                    None,
                    launch,
                    chrome,
                    true,
                    false,
                    e(&entity),
                    |this, value, cx| this.set_launch_at_login(value, cx),
                ))
                .child(bool_row(
                    Some((Icon::Moon, TILE_INDIGO)),
                    if zh { "静默启动" } else { "Silent Launch" },
                    Some(if zh {
                        "启动时不打开设置窗口，直接在后台运行"
                    } else {
                        "Start in the background without opening this window"
                    }),
                    silent,
                    chrome,
                    false,
                    false,
                    e(&entity),
                    |this, value, cx| this.set_bool("app.silentLaunch", value, cx),
                ))
                .child(bool_row(
                    Some((Icon::MenuBar, TILE_TEAL)),
                    if zh {
                        "显示菜单栏图标"
                    } else {
                        "Show Menu Bar Icon"
                    },
                    Some(if zh {
                        "隐藏后，再次启动 FasTab 可打开设置"
                    } else {
                        "When hidden, launch FasTab again to open settings"
                    }),
                    show_menubar_icon,
                    chrome,
                    false,
                    false,
                    e(&entity),
                    |this, value, cx| this.set_bool("app.hideMenubarIcon", !value, cx),
                ))
                .child(setting_row(
                    Some((Icon::Globe, TILE_BLUE)),
                    if zh { "语言" } else { "Language" },
                    None,
                    chrome,
                    false,
                    false,
                    language_select("ec-lang", zh, chrome, menus, entity),
                )),
        ))
}

fn behavior_page(zh: bool, chrome: Chrome, entity: Entity<SettingsWindow>, menus: &MenuControls) -> impl IntoElement {
    let only_tab = fastab_settings::settings::get_bool_or("autocomplete.onlyShowOnTab", false);
    let fuzzy = fastab_settings::settings::get_bool_or("autocomplete.fuzzySearch", true);
    let first_token = fastab_settings::settings::get_bool_or("autocomplete.firstTokenCompletion", false);
    let sort = fastab_settings::settings::get_string_or("autocomplete.sortMethod", "default".into());
    let history_nav = fastab_settings::settings::get_bool_or("autocomplete.navigateToHistory", false);
    let trailing = fastab_settings::settings::get_bool_or("autocomplete.insertSpaceAutomatically", true);
    let hide_auto = fastab_settings::settings::get_bool_or("autocomplete.hideAutoExecuteSuggestion", false);
    let show_auto = !hide_auto;
    let exec_space = fastab_settings::settings::get_bool_or("autocomplete.immediatelyExecuteAfterSpace", false);
    let dangerous = fastab_settings::settings::get_bool_or("autocomplete.immediatelyRunDangerousCommands", false);
    let history_mode = fastab_settings::settings::get_string_or("beta.history.mode", "show".into());
    let merge = fastab_settings::settings::get_bool_or("beta.history.allShells", false);

    let e = |entity: &Entity<SettingsWindow>| entity.clone();

    div()
        .w_full()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .child(section_card(
            Some(if zh { "触发与建议" } else { "Trigger & Suggestions" }),
            None,
            chrome,
            div()
                .child(bool_row(
                    Some((Icon::TabKey, TILE_BLUE)),
                    if zh {
                        "按 Tab 后显示建议"
                    } else {
                        "Show Suggestions After Tab"
                    },
                    None,
                    only_tab,
                    chrome,
                    true,
                    false,
                    e(&entity),
                    |this, value, cx| this.set_bool("autocomplete.onlyShowOnTab", value, cx),
                ))
                .child(bool_row(
                    Some((Icon::Fuzzy, TILE_GREEN)),
                    if zh { "模糊匹配" } else { "Fuzzy Matching" },
                    Some(if zh {
                        "匹配相近字符序列，而非仅匹配前缀"
                    } else {
                        "Match close character sequences instead of exact prefixes"
                    }),
                    fuzzy,
                    chrome,
                    false,
                    false,
                    e(&entity),
                    |this, value, cx| this.set_bool("autocomplete.fuzzySearch", value, cx),
                ))
                .child(bool_row(
                    Some((Icon::Terminal, TILE_INDIGO)),
                    if zh {
                        "输入时提示命令名"
                    } else {
                        "Suggest Commands While Typing"
                    },
                    None,
                    first_token,
                    chrome,
                    false,
                    false,
                    e(&entity),
                    |this, value, cx| this.set_bool("autocomplete.firstTokenCompletion", value, cx),
                ))
                .child(setting_row(
                    Some((Icon::Sort, TILE_ORANGE)),
                    if zh { "排序方式" } else { "Sort Order" },
                    None,
                    chrome,
                    false,
                    false,
                    static_dropdown(
                        MenuId::Sort,
                        if zh {
                            &[("按相关性", "default"), ("按字母顺序", "alphabetical")]
                        } else {
                            &[("By Relevance", "default"), ("Alphabetical", "alphabetical")]
                        },
                        sort.as_str(),
                        140.,
                        true,
                        chrome,
                        menus,
                        e(&entity),
                        |this, value, cx| this.set_string("autocomplete.sortMethod", value.to_string(), cx),
                    ),
                )),
        ))
        .child(section_card(
            Some(if zh { "键盘与插入" } else { "Keyboard & Insertion" }),
            None,
            chrome,
            div()
                .child(bool_row(
                    Some((Icon::ArrowUp, TILE_TEAL)),
                    if zh {
                        "使用上方向键浏览历史"
                    } else {
                        "Use Up Arrow for History"
                    },
                    None,
                    history_nav,
                    chrome,
                    true,
                    false,
                    e(&entity),
                    |this, value, cx| this.set_bool("autocomplete.navigateToHistory", value, cx),
                ))
                .child(bool_row(
                    Some((Icon::Space, TILE_BLUE)),
                    if zh {
                        "自动插入尾随空格"
                    } else {
                        "Insert Trailing Space"
                    },
                    None,
                    trailing,
                    chrome,
                    false,
                    false,
                    e(&entity),
                    |this, value, cx| this.set_bool("autocomplete.insertSpaceAutomatically", value, cx),
                ))
                .child(bool_row(
                    Some((Icon::Bolt, TILE_ORANGE)),
                    if zh {
                        "显示立即执行"
                    } else {
                        "Show Immediately Execute"
                    },
                    None,
                    show_auto,
                    chrome,
                    false,
                    false,
                    e(&entity),
                    |this, value, cx| this.set_bool("autocomplete.hideAutoExecuteSuggestion", !value, cx),
                ))
                .child(bool_row(
                    Some((Icon::Pin, TILE_PURPLE)),
                    if zh {
                        "空格结尾时置顶"
                    } else {
                        "Pin After a Trailing Space"
                    },
                    None,
                    exec_space,
                    chrome,
                    false,
                    !show_auto,
                    e(&entity),
                    |this, value, cx| this.set_bool("autocomplete.immediatelyExecuteAfterSpace", value, cx),
                ))
                .child(bool_row(
                    Some((Icon::Warning, TILE_RED)),
                    if zh {
                        "包含危险命令"
                    } else {
                        "Include Dangerous Commands"
                    },
                    None,
                    dangerous,
                    chrome,
                    false,
                    !show_auto,
                    e(&entity),
                    |this, value, cx| this.set_bool("autocomplete.immediatelyRunDangerousCommands", value, cx),
                )),
        ))
        .child(section_card(
            Some(if zh { "历史记录" } else { "History" }),
            None,
            chrome,
            div()
                .child(setting_row(
                    Some((Icon::Clock, TILE_GREEN)),
                    if zh { "历史记录模式" } else { "History Mode" },
                    None,
                    chrome,
                    true,
                    false,
                    static_dropdown(
                        MenuId::HistoryMode,
                        if zh {
                            &[
                                ("与补全一起显示", "show"),
                                ("仅显示历史", "history_only"),
                                ("关闭", "off"),
                            ]
                        } else {
                            &[
                                ("With Completions", "show"),
                                ("History Only", "history_only"),
                                ("Off", "off"),
                            ]
                        },
                        history_mode.as_str(),
                        150.,
                        true,
                        chrome,
                        menus,
                        e(&entity),
                        |this, value, cx| this.set_string("beta.history.mode", value.to_string(), cx),
                    ),
                ))
                .child(bool_row(
                    Some((Icon::Layers, TILE_INDIGO)),
                    if zh { "合并所有 Shell" } else { "Merge All Shells" },
                    Some(if zh {
                        "包含 bash、zsh、fish 的历史记录"
                    } else {
                        "Include history from bash, zsh, and fish"
                    }),
                    merge,
                    chrome,
                    false,
                    false,
                    e(&entity),
                    |this, value, cx| this.set_bool("beta.history.allShells", value, cx),
                )),
        ))
}

fn permissions_page(
    zh: bool,
    chrome: Chrome,
    entity: Entity<SettingsWindow>,
    gate: PermissionSnapshot,
    repairing: Option<PermId>,
) -> impl IntoElement {
    let rows: &[(PermId, (Icon, u32), PermReady)] = &[
        (PermId::Accessibility, (Icon::Shield, TILE_BLUE), gate.accessibility),
        (PermId::Shell, (Icon::Terminal, TILE_PURPLE), gate.shell),
        (PermId::InputMethod, (Icon::Keyboard, TILE_GREEN), gate.input_method),
    ];
    let busy = repairing.is_some();

    let mut card_body = div().w_full().flex().flex_col();
    for (idx, &(id, tile, state)) in rows.iter().enumerate() {
        let (title, guide, repair_label) = perm_label(id, zh);
        // The how-to text matters only while there is something to do; a
        // check in progress keeps the short line so the row does not jump.
        let description = if matches!(state, PermReady::Missing | PermReady::Error) {
            guide
        } else {
            perm_short_description(id, zh)
        };
        let this_busy = repairing == Some(id);
        let can_repair = matches!(state, PermReady::Missing | PermReady::Error);
        let entity_btn = entity.clone();

        let right_control = if state == PermReady::Ready {
            status_pill(
                if zh { "已允许" } else { "Allowed" },
                Some(Icon::Check),
                chrome.success,
                chrome.success_bg,
            )
            .into_any_element()
        } else {
            let label = if this_busy {
                if zh { "处理中…" } else { "Working…" }
            } else if state == PermReady::Checking {
                if zh { "检查中…" } else { "Checking…" }
            } else {
                repair_label
            };
            action_button(
                ("ec-perm-tab-btn", idx as u32),
                label,
                can_repair && !busy,
                can_repair && !busy,
                chrome,
                move |cx| {
                    entity_btn.update(cx, |this, cx| {
                        this.repairing = Some(id);
                        this.permission_merge.active_repair_generation =
                            Some(permissions::spawn_repair(&this.proxy, id));
                        cx.notify();
                    });
                },
            )
            .into_any_element()
        };

        card_body = card_body.child(setting_row(
            Some(tile),
            title,
            Some(description),
            chrome,
            idx == 0,
            false,
            right_control,
        ));
    }

    let refresh_entity = entity.clone();
    let foot = if zh {
        "授权或安装完成后，这里会自动更新。"
    } else {
        "This page updates on its own once a permission is granted or installed."
    };

    div()
        .w_full()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .child(section_card(None, Some(foot.to_string()), chrome, card_body))
        .child(div().flex().flex_row().justify_end().child(action_button(
            "ec-perm-tab-refresh",
            if zh { "重新检查" } else { "Check Again" },
            false,
            !busy,
            chrome,
            move |cx| {
                refresh_entity.update(cx, |this, cx| {
                    if this.repairing.is_some() {
                        return;
                    }
                    permissions::spawn_check(&this.proxy);
                    cx.notify();
                });
            },
        )))
}

fn updates_page(
    zh: bool,
    chrome: Chrome,
    entity: Entity<SettingsWindow>,
    menus: &MenuControls,
    state: &UpdateState,
) -> impl IntoElement {
    let auto_check = update::auto_check_enabled();
    let interval = update::update_interval();
    let current_ver = update::current_version();

    // While a release is on offer its card below holds every action (install,
    // skip, cancel, retry), as SnipLite's update window does. The row then only
    // says where things stand, so no action appears twice.
    let (status_text, status_color, button): (String, u32, Option<(&str, bool)>) = match state {
        UpdateState::Idle => {
            let text = match update::last_update_check() {
                Some(ts) => {
                    let formatted = update::format_check_time(ts, zh);
                    if zh {
                        format!("上次检查：{formatted}")
                    } else {
                        format!("Last checked: {formatted}")
                    }
                },
                None => if zh { "尚未检查过更新" } else { "Never checked" }.to_string(),
            };
            (
                text,
                chrome.muted,
                Some((if zh { "检查更新" } else { "Check Now" }, true)),
            )
        },
        UpdateState::Checking => (
            if zh {
                "正在检查更新…"
            } else {
                "Checking for updates…"
            }
            .to_string(),
            chrome.muted,
            Some((if zh { "检查中…" } else { "Checking…" }, false)),
        ),
        UpdateState::UpToDate => (
            if zh {
                "已是最新版本"
            } else {
                "FasTab is up to date"
            }
            .to_string(),
            chrome.success,
            Some((if zh { "检查更新" } else { "Check Now" }, true)),
        ),
        UpdateState::Available(r) => (
            if zh {
                format!("有新版本可用：v{}", r.version)
            } else {
                format!("Version {} is available", r.version)
            },
            chrome.accent,
            None,
        ),
        UpdateState::Downloading { received, total, .. } => {
            let pct = if *total > 0 {
                ((*received as f64 / *total as f64) * 100.0).clamp(0.0, 100.0) as u32
            } else {
                0
            };
            (
                if zh {
                    format!("正在下载更新… {pct}%")
                } else {
                    format!("Downloading update… {pct}%")
                },
                chrome.accent,
                None,
            )
        },
        UpdateState::Installing(_) => (
            if zh {
                "正在验证并安装更新…"
            } else {
                "Verifying and installing…"
            }
            .to_string(),
            chrome.accent,
            None,
        ),
        // The card shows the full message under the release notes.
        UpdateState::Failed { release: Some(_), .. } => (
            if zh {
                "更新未完成"
            } else {
                "The update did not finish"
            }
            .to_string(),
            chrome.danger,
            None,
        ),
        UpdateState::Failed { message, release: None } => (
            message.clone(),
            chrome.danger,
            Some((if zh { "重试检查" } else { "Try Again" }, true)),
        ),
    };

    let btn_entity = entity.clone();
    let update_row = {
        let left = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .child(div().text_size(px(13.)).text_color(rgb(chrome.text)).child(if zh {
                "软件更新"
            } else {
                "Software Update"
            }))
            .child(
                div()
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .text_color(rgb(status_color))
                    .truncate()
                    .child(status_text),
            );
        div()
            .w_full()
            .min_h(px(48.))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .px(px(12.))
            .py(px(8.))
            .child(icon_tile(Icon::Download, TILE_BLUE))
            .child(left)
            .when_some(button, |this, (label, enabled)| {
                this.child(action_button(
                    "ec-update-primary-btn",
                    label,
                    false,
                    enabled,
                    chrome,
                    move |cx| {
                        btn_entity.update(cx, |this, cx| this.start_update_check(cx));
                    },
                ))
            })
    };

    let auto_entity = entity.clone();
    let version_foot = if zh {
        format!("当前版本：v{current_ver}")
    } else {
        format!("Current version: v{current_ver}")
    };

    let release_card = match state {
        UpdateState::Available(r) => Some(update_release_card(r, None, false, None, zh, chrome, entity.clone())),
        UpdateState::Downloading {
            release,
            received,
            total,
        } => Some(update_release_card(
            release,
            Some((*received, *total)),
            false,
            None,
            zh,
            chrome,
            entity.clone(),
        )),
        UpdateState::Installing(r) => Some(update_release_card(r, None, true, None, zh, chrome, entity.clone())),
        UpdateState::Failed {
            message,
            release: Some(r),
        } => Some(update_release_card(
            r,
            None,
            false,
            Some(message.as_str()),
            zh,
            chrome,
            entity.clone(),
        )),
        _ => None,
    };

    div()
        .w_full()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .child(section_card(
            None,
            Some(version_foot),
            chrome,
            div()
                .child(update_row)
                .child(bool_row(
                    Some((Icon::Refresh, TILE_GREEN)),
                    if zh {
                        "自动检查更新"
                    } else {
                        "Check Automatically"
                    },
                    Some(if zh {
                        "在后台定期检查新版本"
                    } else {
                        "Periodically check for new versions in the background"
                    }),
                    auto_check,
                    chrome,
                    false,
                    false,
                    auto_entity,
                    |this, value, cx| this.set_bool(update::KEY_DISABLE_AUTO_UPDATES, !value, cx),
                ))
                .child(setting_row(
                    Some((Icon::Calendar, TILE_ORANGE)),
                    if zh { "检查频率" } else { "Check Frequency" },
                    None,
                    chrome,
                    false,
                    !auto_check,
                    static_dropdown(
                        MenuId::UpdateInterval,
                        if zh {
                            &[("每天", "daily"), ("每周", "weekly"), ("每月", "monthly")]
                        } else {
                            &[("Daily", "daily"), ("Weekly", "weekly"), ("Monthly", "monthly")]
                        },
                        interval.as_str(),
                        120.,
                        auto_check,
                        chrome,
                        menus,
                        entity,
                        |this, value, cx| this.set_string(update::KEY_UPDATE_INTERVAL, value.to_string(), cx),
                    ),
                )),
        ))
        .when_some(release_card, |this, card| this.child(card))
}

/// SnipLite `UpdateWindow`-inspired release card: version header, scrollable
/// bulleted release notes, security note, and fixed-height action/progress bar.
fn update_release_card(
    release: &ReleaseInfo,
    download: Option<(u64, u64)>,
    installing: bool,
    error_msg: Option<&str>,
    zh: bool,
    chrome: Chrome,
    entity: Entity<SettingsWindow>,
) -> impl IntoElement {
    let notes = release.notes(zh);
    let page_url = release.page_url.clone();
    let is_working = download.is_some() || installing;

    let header = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.))
        .child(app_icon(44.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(chrome.text))
                        .child(if zh {
                            format!("发现新版本 FasTab v{}", release.version)
                        } else {
                            format!("FasTab v{} is available", release.version)
                        }),
                )
                .child(div().text_size(px(11.)).text_color(rgb(chrome.muted)).child(if zh {
                    format!("当前版本 v{} · 将自动替换并重启", update::current_version())
                } else {
                    format!(
                        "Currently on v{} · Replaces in place and relaunches",
                        update::current_version()
                    )
                })),
        );

    let notes_section = if notes.is_empty() {
        div()
            .id("ec-update-notes-link")
            .text_size(px(12.))
            .text_color(rgb(chrome.accent))
            .cursor_pointer()
            .child(if zh {
                "在 GitHub 查看更新说明 ↗"
            } else {
                "View Release Notes on GitHub ↗"
            })
            .on_mouse_down(MouseButton::Left, move |_e, _w, _cx| {
                let _ = fastab_util::open_url(&page_url);
            })
            .into_any_element()
    } else {
        let mut list = div()
            .id("ec-update-notes-box")
            .w_full()
            .max_h(px(160.))
            .overflow_y_scroll()
            .p(px(10.))
            .rounded(px(8.))
            .bg(rgb(chrome.sidebar))
            .border_1()
            .border_color(rgb(chrome.separator))
            .flex()
            .flex_col()
            .gap(px(5.));
        for item in notes {
            list = list.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(rgb(chrome.text))
                    .child(div().flex_none().text_color(rgb(chrome.muted)).child("•"))
                    .child(div().flex_1().min_w(px(0.)).whitespace_normal().child(item)),
            );
        }
        list.into_any_element()
    };

    let skip_entity = entity.clone();
    let install_entity = entity.clone();
    let cancel_entity = entity;

    let footer = if is_working {
        let (fraction, detail) = if let Some((received, total)) = download {
            let f = if total > 0 {
                (received as f32 / total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let text = if total > 0 {
                format!(
                    "{} / {}",
                    update::format_megabytes(received),
                    update::format_megabytes(total)
                )
            } else {
                update::format_megabytes(received)
            };
            (f, text)
        } else {
            (
                1.0,
                if zh {
                    "正在校验签名并安装…"
                } else {
                    "Verifying signature and installing…"
                }
                .to_string(),
            )
        };
        let bar_w: f32 = 360.0;
        let fill_w = (bar_w * fraction).round();
        div()
            .w_full()
            .h(px(34.))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .w(px(bar_w))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .w(px(bar_w))
                            .h(px(6.))
                            .rounded(px(3.))
                            .bg(rgb(chrome.separator))
                            .overflow_hidden()
                            .child(div().h_full().w(px(fill_w)).rounded(px(3.)).bg(rgb(chrome.accent))),
                    )
                    .child(div().text_size(px(11.)).text_color(rgb(chrome.muted)).child(detail)),
            )
            .child(action_button(
                "ec-update-cancel-btn",
                if zh { "取消" } else { "Cancel" },
                false,
                !installing,
                chrome,
                move |cx| {
                    cancel_entity.update(cx, |this, cx| this.cancel_update(cx));
                },
            ))
            .into_any_element()
    } else {
        div()
            .w_full()
            .h(px(34.))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(action_button(
                "ec-update-skip-btn",
                if zh { "跳过此版本" } else { "Skip This Version" },
                false,
                true,
                chrome,
                move |cx| {
                    skip_entity.update(cx, |this, cx| this.skip_update(cx));
                },
            ))
            .child(action_button(
                "ec-update-install-btn",
                if error_msg.is_some() {
                    if zh { "重试安装" } else { "Retry Install" }
                } else if zh {
                    "安装并重启"
                } else {
                    "Install & Relaunch"
                },
                true,
                true,
                chrome,
                move |cx| {
                    install_entity.update(cx, |this, cx| this.start_update_install(cx));
                },
            ))
            .into_any_element()
    };

    section_card(
        Some(if zh { "更新详情" } else { "Release Details" }),
        None,
        chrome,
        div()
            .w_full()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(header)
            .child(notes_section)
            .when_some(error_msg.map(str::to_string), |this, err| {
                this.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(chrome.danger))
                        .whitespace_normal()
                        .child(err),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .text_color(rgb(chrome.muted))
                    .child(icon(Icon::Shield, 13., chrome.muted))
                    .child(if zh {
                        "更新前会校验签名并保留现有配置；若输入法未变化，已打开的终端无需重连。"
                    } else {
                        "Signature-verified before replacing. Settings and unchanged IME sessions stay intact."
                    }),
            )
            .child(footer),
    )
}

#[allow(clippy::too_many_arguments)]
fn bool_row(
    icon: Option<(Icon, u32)>,
    label: &str,
    description: Option<&str>,
    checked: bool,
    chrome: Chrome,
    first: bool,
    dimmed: bool,
    entity: Entity<SettingsWindow>,
    on_change: impl Fn(&mut SettingsWindow, bool, &mut Context<'_, SettingsWindow>) + 'static,
) -> impl IntoElement {
    let next = !checked;
    setting_row(
        icon,
        label,
        description,
        chrome,
        first,
        dimmed,
        switch(
            SharedString::from(format!("toggle-{label}")),
            checked,
            !dimmed,
            chrome,
            move |cx| entity.update(cx, |this, cx| on_change(this, next, cx)),
        ),
    )
}

fn about_page(
    zh: bool,
    chrome: Chrome,
    entity: Entity<SettingsWindow>,
    copied_doctor: bool,
    copied_version: bool,
) -> impl IntoElement {
    let version = update::current_version();
    let entity_ver = entity.clone();

    // SnipLite-style compact app identity header above cards.
    let head = div()
        .w_full()
        .px(px(6.))
        .mb(px(18.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.))
        .child(app_icon(52.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(17.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(chrome.text))
                        .child("FasTab"),
                )
                .child(
                    div()
                        .id("ec-about-version")
                        .text_size(px(12.))
                        .text_color(rgb(chrome.muted))
                        .cursor_pointer()
                        .child(if copied_version {
                            if zh {
                                format!("已复制 · FasTab v{version}")
                            } else {
                                format!("Copied · FasTab v{version}")
                            }
                        } else {
                            format!("FasTab for Mac · v{version}")
                        })
                        .on_mouse_down(MouseButton::Left, move |_e, _w, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(format!("FasTab {version}")));
                            entity_ver.update(cx, |this, cx| {
                                this.copied_version = true;
                                cx.notify();
                            });
                            let reset = entity_ver.clone();
                            cx.spawn(async move |cx| {
                                cx.background_executor().timer(Duration::from_secs(2)).await;
                                let _ = cx.update(|cx| {
                                    reset.update(cx, |this, cx| {
                                        this.copied_version = false;
                                        cx.notify();
                                    });
                                });
                            })
                            .detach();
                        }),
                ),
        );

    let entity_cmd = entity.clone();
    let entity_btn = entity;

    let links_foot = if zh {
        "MIT 许可。Fork 自 Easy Complete，基于 Amazon Q Developer CLI 与 Fig。"
    } else {
        "MIT License. Forked from Easy Complete, based on Amazon Q Developer CLI and Fig."
    };

    div()
        .w_full()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .child(head)
        .child(section_card(
            Some(if zh { "故障排查" } else { "Troubleshooting" }),
            None,
            chrome,
            setting_row(
                Some((Icon::Pulse, TILE_TEAL)),
                if zh {
                    "内置诊断命令"
                } else {
                    "Built-in Diagnostic"
                },
                Some(if zh {
                    "在终端运行以检查权限、Shell 集成和补全引擎"
                } else {
                    "Run in your terminal to inspect permissions and engine status"
                }),
                chrome,
                true,
                false,
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .id("ec-doctor-cmd")
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .bg(rgb(chrome.sidebar))
                            .font_family("Menlo")
                            .text_size(px(11.))
                            .cursor_pointer()
                            .child(format!("{} doctor", fastab_util::CLI_BINARY_NAME))
                            .on_mouse_down(MouseButton::Left, move |_e, _w, cx| {
                                copy_doctor(&entity_cmd, cx);
                            }),
                    )
                    .child(action_button(
                        "ec-doctor-copy",
                        if copied_doctor {
                            if zh { "已复制" } else { "Copied" }
                        } else if zh {
                            "复制"
                        } else {
                            "Copy"
                        },
                        copied_doctor,
                        true,
                        chrome,
                        move |cx| copy_doctor(&entity_btn, cx),
                    )),
            ),
        ))
        .child(section_card(
            Some(if zh { "链接" } else { "Links" }),
            Some(links_foot.to_string()),
            chrome,
            div()
                .child(link_row(
                    Some((Icon::Home, TILE_BLUE)),
                    if zh { "项目主页" } else { "Homepage" },
                    "codeime/easy-complete ›",
                    fastab_util::consts::url::USER_MANUAL,
                    chrome,
                    true,
                ))
                .child(link_row(
                    Some((Icon::Star, TILE_PURPLE)),
                    if zh { "发行说明" } else { "Release Notes" },
                    "Releases ›",
                    fastab_util::consts::url::RELEASE_NOTES,
                    chrome,
                    false,
                ))
                .child(link_row(
                    Some((Icon::Feedback, TILE_ORANGE)),
                    if zh { "反馈问题" } else { "Feedback" },
                    "Issues ›",
                    fastab_util::consts::url::ISSUE_TRACKER,
                    chrome,
                    false,
                ))
                .child(link_row(
                    Some((Icon::Lock, TILE_GREEN)),
                    if zh { "隐私政策" } else { "Privacy Policy" },
                    "fastab.app ›",
                    "https://fastab.app/privacy-policy",
                    chrome,
                    false,
                ))
                .child(link_row(
                    Some((Icon::Document, TILE_GRAY)),
                    if zh { "开源许可证" } else { "Open Source Licenses" },
                    "MIT ›",
                    "file",
                    chrome,
                    false,
                )),
        ))
        .child(section_card(
            Some(if zh { "致谢" } else { "Acknowledgments" }),
            None,
            chrome,
            div()
                .child(link_row(
                    None,
                    "Easy Complete",
                    "chen86860/easy-complete ›",
                    "https://github.com/chen86860/easy-complete",
                    chrome,
                    true,
                ))
                .child(link_row(
                    None,
                    "Amazon Q Developer CLI",
                    "aws/amazon-q-developer-cli ›",
                    "https://github.com/aws/amazon-q-developer-cli",
                    chrome,
                    false,
                ))
                .child(link_row(
                    None,
                    "Fig",
                    "withfig/autocomplete ›",
                    "https://github.com/withfig/autocomplete",
                    chrome,
                    false,
                )),
        ))
}

fn copy_doctor(entity: &Entity<SettingsWindow>, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(format!(
        "{} doctor",
        fastab_util::CLI_BINARY_NAME
    )));
    entity.update(cx, |this, cx| {
        this.copied_doctor = true;
        cx.notify();
    });
    let entity = entity.clone();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(2)).await;
        let _ = cx.update(|cx| {
            entity.update(cx, |this, cx| {
                this.copied_doctor = false;
                cx.notify();
            });
        });
    })
    .detach();
}

fn accessibility_hint(zh: bool) -> &'static str {
    #[cfg(target_os = "macos")]
    {
        let ver = macos_utils::os::OperatingSystemVersion::get();
        macos_utils::accessibility::accessibility_permission_hint_for_version(ver.major(), ver.minor(), zh)
    }
    #[cfg(not(target_os = "macos"))]
    {
        if zh {
            "用于读取当前聚焦的终端窗口并定位补全弹窗。点击后打开系统设置；列表里失效的旧条目会先被移除，再把 FasTab 拖进旁边的列表。FasTab 有自己的 TCC 身份，可以和 Easy Complete 并排安装。"
        } else {
            "Required to read the focused terminal window and position completions. Click to open System Settings. A stale list row is removed first, then drag FasTab into the list beside the card. FasTab has its own TCC identity and can sit beside Easy Complete."
        }
    }
}

fn perm_label(id: PermId, zh: bool) -> (&'static str, &'static str, &'static str) {
    match (id, zh) {
        (PermId::Accessibility, true) => ("辅助功能权限", accessibility_hint(true), "授予权限"),
        (PermId::Accessibility, false) => ("Accessibility", accessibility_hint(false), "Grant"),
        (PermId::Shell, true) => (
            "Shell 集成",
            "向 .zshrc / .bashrc 注入钩子，使 FasTab 能够跟踪 Shell 状态。",
            "安装钩子",
        ),
        (PermId::Shell, false) => (
            "Shell Integration",
            "Injects hooks into .zshrc / .bashrc so FasTab can track your shell state.",
            "Install",
        ),
        (PermId::InputMethod, true) => (
            "输入法集成",
            "可选：用于 Kitty、Alacritty、Zed、Ghostty、WezTerm 和 Otty 的光标跟踪。",
            "启用",
        ),
        (PermId::InputMethod, false) => (
            "Input Method",
            "Optional cursor tracking in Kitty, Alacritty, Zed, Ghostty, WezTerm, and Otty.",
            "Enable",
        ),
    }
}

fn perm_status_label(id: PermId, state: PermReady, zh: bool) -> &'static str {
    if id == PermId::InputMethod {
        return match (state, zh) {
            (PermReady::Checking, true) => "检查中",
            (PermReady::Checking, false) => "Checking",
            (PermReady::Ready, true) => "已就绪",
            (PermReady::Ready, false) => "Ready",
            (PermReady::Missing, true) => "未就绪",
            (PermReady::Missing, false) => "Not ready",
            (PermReady::Error, true) => "检查失败",
            (PermReady::Error, false) => "Check failed",
        };
    }
    match (state, zh) {
        (PermReady::Checking, true) => "检查中",
        (PermReady::Checking, false) => "Checking",
        (PermReady::Ready, true) => "已就绪",
        (PermReady::Ready, false) => "Ready",
        (PermReady::Missing, true) => "需要设置",
        (PermReady::Missing, false) => "Needs setup",
        (PermReady::Error, true) => "需要处理",
        (PermReady::Error, false) => "Needs attention",
    }
}

fn permission_checking_page(
    zh: bool,
    chrome: Chrome,
    menus: &MenuControls,
    entity: Entity<SettingsWindow>,
) -> impl IntoElement {
    div()
        .id("ec-permission-checking")
        .flex()
        .flex_1()
        .flex_col()
        .child(permission_language_bar("ec-perm-check-lang", zh, chrome, menus, entity))
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(14.))
                .px(px(32.))
                .child(app_icon(64.))
                .child(div().text_size(px(14.)).text_color(rgb(chrome.muted)).child(if zh {
                    "正在检查权限…"
                } else {
                    "Checking permissions…"
                })),
        )
}

/// A quiet capsule beside a permission's name: "Required" on a soft fill,
/// "Optional" as an outline only (SnipLite's `Tag`).
fn requirement_tag(required: bool, zh: bool, chrome: Chrome) -> impl IntoElement {
    let label = match (required, zh) {
        (true, true) => "必需",
        (true, false) => "Required",
        (false, true) => "非必选",
        (false, false) => "Optional",
    };
    div()
        .flex_none()
        .h(px(17.))
        .px(px(7.))
        .flex()
        .items_center()
        .rounded(px(8.5))
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rgb(chrome.muted))
        .when(required, |this| this.bg(rgb(chrome.separator)))
        .when(!required, |this| this.border_1().border_color(rgb(chrome.separator)))
        .child(label)
}

/// A small colored label with rounded ends: "Allowed", "Needs attention".
fn status_pill(label: &'static str, glyph: Option<Icon>, color: u32, fill: u32) -> impl IntoElement {
    div()
        .flex_none()
        .h(px(20.))
        .pl(px(7.))
        .pr(px(8.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.))
        .rounded(px(10.))
        .bg(rgb(fill))
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .when_some(glyph, |this, glyph| this.child(icon(glyph, 10., color)))
        .child(label)
}

/// The first-run page, after SnipLite's permission window: the app, one card
/// per permission with why it is needed, and the way to grant each.
fn permission_gate_page(
    zh: bool,
    chrome: Chrome,
    gate: PermissionSnapshot,
    repairing: Option<PermId>,
    menus: &MenuControls,
    entity: Entity<SettingsWindow>,
) -> impl IntoElement {
    let rows = [
        (PermId::Accessibility, (Icon::Shield, TILE_BLUE), gate.accessibility),
        (PermId::Shell, (Icon::Terminal, TILE_PURPLE), gate.shell),
        (PermId::InputMethod, (Icon::Keyboard, TILE_GREEN), gate.input_method),
    ];
    let busy = repairing.is_some();
    // The button that matters next is the filled one, as Return's default is
    // in SnipLite: the first required permission still missing.
    let next = rows
        .iter()
        .find(|(id, _, state)| *id != PermId::InputMethod && matches!(state, PermReady::Missing | PermReady::Error))
        .map(|(id, _, _)| *id);

    // One grouped card with a row per permission keeps the page to a screen;
    // the long Accessibility guide text stays on the Permissions page.
    let mut cards = div()
        .w_full()
        .flex()
        .flex_col()
        .rounded(px(10.))
        .overflow_hidden()
        .bg(rgb(chrome.card))
        .border_1()
        .border_color(rgb(chrome.separator));
    for (i, (id, (glyph, color), state)) in rows.iter().enumerate() {
        let id = *id;
        let state = *state;
        let required = id != PermId::InputMethod;
        let (title, _, repair_label) = perm_label(id, zh);
        let description = perm_short_description(id, zh);
        let can_repair = matches!(state, PermReady::Missing | PermReady::Error);
        let this_busy = repairing == Some(id);
        let enabled = can_repair && !busy;
        let entity_row = entity.clone();

        let right = match state {
            PermReady::Ready => status_pill(
                if zh { "已允许" } else { "Allowed" },
                Some(Icon::Check),
                chrome.success,
                chrome.success_bg,
            )
            .into_any_element(),
            PermReady::Checking => div()
                .text_size(px(12.))
                .text_color(rgb(chrome.muted))
                .child(format!("{}…", perm_status_label(id, state, zh)))
                .into_any_element(),
            PermReady::Missing | PermReady::Error => div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .when(state == PermReady::Error, |this| {
                    this.child(status_pill(
                        perm_status_label(id, state, zh),
                        None,
                        chrome.warning,
                        chrome.warning_bg,
                    ))
                })
                .child(action_button(
                    ("ec-perm-repair", i as u32),
                    if this_busy {
                        if zh { "处理中…" } else { "Working…" }
                    } else {
                        repair_label
                    },
                    enabled && next == Some(id),
                    enabled,
                    chrome,
                    move |cx| {
                        entity_row.update(cx, |this, cx| {
                            this.repairing = Some(id);
                            // repair() owns starting the Accessibility guide. A second
                            // queued start here could reopen a card the user just closed.
                            this.permission_merge.active_repair_generation =
                                Some(permissions::spawn_repair(&this.proxy, id));
                            this.gate.error = None;
                            cx.notify();
                        });
                    },
                ))
                .into_any_element(),
        };

        if i > 0 {
            cards = cards.child(inset_divider(chrome, true));
        }
        cards = cards.child(
            div()
                .id(("ec-perm-row", i as u32))
                .w_full()
                .px(px(12.))
                .py(px(10.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .child(sized_icon_tile(*glyph, *color, 26., 15.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .child(title),
                                )
                                .child(requirement_tag(required, zh, chrome)),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(15.))
                                .truncate()
                                .text_color(rgb(chrome.muted))
                                .child(description),
                        ),
                )
                .child(div().flex_none().child(right)),
        );
    }

    let header = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(14.))
        .child(app_icon(52.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .text_size(px(18.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(if zh { "完成设置" } else { "Finish Setup" }),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .whitespace_normal()
                        .text_color(rgb(chrome.muted))
                        .child(if zh {
                            "授予以下权限后，FasTab 才能在终端里显示补全。"
                        } else {
                            "Grant these so FasTab can show completions in your terminal."
                        }),
                ),
        );

    let entity_refresh = entity.clone();
    let entity_all = entity.clone();
    let hint = (gate.accessibility != PermReady::Ready).then(|| accessibility_short_hint(zh));
    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .gap(px(8.))
        .child(action_button(
            "ec-perm-refresh",
            if zh { "重新检查" } else { "Check Again" },
            false,
            !busy,
            chrome,
            move |cx| {
                entity_refresh.update(cx, |this, cx| {
                    if this.repairing.is_some() {
                        return;
                    }
                    this.gate = PermissionSnapshot::checking();
                    cx.notify();
                    permissions::spawn_check(&this.proxy);
                });
            },
        ))
        .child(action_button(
            "ec-perm-fix-all",
            if repairing.is_some() {
                if zh { "处理中…" } else { "Working…" }
            } else if zh {
                "全部修复"
            } else {
                "Fix All"
            },
            next.is_none(),
            !busy,
            chrome,
            move |cx| {
                entity_all.update(cx, |this, cx| {
                    this.repairing = Some(PermId::Accessibility);
                    this.permission_merge.active_repair_generation = Some(permissions::spawn_repair_all(&this.proxy));
                    cx.notify();
                });
            },
        ));

    div()
        .id("ec-permission-gate")
        .flex()
        .flex_1()
        .flex_col()
        .min_h(px(0.))
        .child(permission_language_bar("ec-perm-lang", zh, chrome, menus, entity))
        .child(
            div()
                .id("ec-permission-gate-body")
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .px(px(28.))
                .pb(px(24.))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(14.))
                .child(header)
                .child(cards)
                .when_some(hint, |this, hint| {
                    this.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_start()
                            .gap(px(6.))
                            .px(px(4.))
                            .child(icon(Icon::Pointer, 13., chrome.muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(11.))
                                    .line_height(px(15.))
                                    .whitespace_normal()
                                    .text_color(rgb(chrome.muted))
                                    .child(hint),
                            ),
                    )
                })
                .when_some(gate.error.clone(), |this, err| {
                    this.child(
                        div()
                            .text_size(px(12.))
                            .whitespace_normal()
                            .text_color(rgb(chrome.danger))
                            .child(err),
                    )
                })
                .child(footer),
        )
}

/// One line per permission for the gate; the full text, with where macOS
/// keeps the setting, is on the Permissions page.
fn perm_short_description(id: PermId, zh: bool) -> &'static str {
    match (id, zh) {
        (PermId::Accessibility, true) => "读取聚焦的终端窗口，定位补全弹窗。",
        (PermId::Accessibility, false) => "Reads the focused terminal to place completions.",
        (PermId::Shell, true) => "在 .zshrc / .bashrc 中安装钩子。",
        (PermId::Shell, false) => "Adds hooks to .zshrc / .bashrc.",
        (PermId::InputMethod, true) => "Kitty、Ghostty 等终端的光标跟踪。",
        (PermId::InputMethod, false) => "Cursor tracking in Kitty, Ghostty and others.",
    }
}

/// What to do in System Settings once Grant opens it.
fn accessibility_short_hint(zh: bool) -> &'static str {
    #[cfg(target_os = "macos")]
    let drag = macos_utils::accessibility::current_os_supports_accessibility_drag();
    #[cfg(not(target_os = "macos"))]
    let drag = true;
    match (drag, zh) {
        (true, true) => "授予辅助功能时，把系统设置旁卡片里的 FasTab 拖进列表。授权后这里会自动更新。",
        (true, false) => {
            "For Accessibility, drag FasTab from the card into the System Settings list. This page updates on its own."
        },
        (false, true) => "授予辅助功能时，在系统设置的列表里打开 FasTab 的开关（或点 + 添加）。授权后这里会自动更新。",
        (false, false) => {
            "For Accessibility, turn FasTab on in the System Settings list (or add it with +). This page updates on its own."
        },
    }
}

/// Shown once the last required permission arrives: the user sees that setup
/// is finished, and the window closes by itself unless they open the settings.
fn permission_done_page(
    zh: bool,
    chrome: Chrome,
    remaining: u32,
    handle: Option<SettingsHandle>,
    entity: Entity<SettingsWindow>,
) -> impl IntoElement {
    // One centered card, so the short message does not float in the middle of
    // a window sized for the settings pages.
    let card = div()
        .w(px(420.))
        .flex_none()
        .px(px(36.))
        .pt(px(36.))
        .pb(px(28.))
        .rounded(px(16.))
        .bg(rgb(chrome.card))
        .border_1()
        .border_color(rgb(chrome.separator))
        .shadow_lg()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.))
        // The system green, as the mark carries no text that needs contrast.
        .child(icon(Icon::CheckSeal, 80., TILE_GREEN))
        .child(
            div()
                .mt(px(6.))
                .text_size(px(24.))
                .font_weight(gpui::FontWeight::BOLD)
                .child(if zh { "设置完成" } else { "All Set" }),
        )
        .child(
            div()
                .text_size(px(13.))
                .line_height(px(19.))
                .text_center()
                .whitespace_normal()
                .text_color(rgb(chrome.muted))
                .child(if zh {
                    "FasTab 已获得所需权限，打开一个新的终端窗口即可使用补全。"
                } else {
                    "FasTab has what it needs. Open a new terminal window to start using completions."
                }),
        )
        .child(
            div()
                .mt(px(16.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .child(action_button(
                    "ec-perm-open-settings",
                    if zh { "打开设置" } else { "Open Settings" },
                    false,
                    true,
                    chrome,
                    move |cx| entity.update(cx, |this, cx| this.finish_setup(cx)),
                ))
                .child(action_button(
                    "ec-perm-done",
                    if zh { "完成" } else { "Done" },
                    true,
                    true,
                    chrome,
                    move |cx| {
                        if let Some(handle) = handle {
                            // The window is busy with this click until it returns.
                            cx.defer(move |cx| close_after_setup(&handle, cx));
                        }
                    },
                )),
        )
        .child(div().text_size(px(11.)).text_color(rgb(chrome.muted)).child(if zh {
            format!("{remaining} 秒后自动关闭")
        } else {
            format!("Closes automatically in {remaining}s")
        }));

    div()
        .id("ec-permission-done")
        .flex()
        .flex_1()
        .flex_col()
        .items_center()
        .justify_center()
        .px(px(40.))
        .child(card)
}

fn link_row(
    icon: Option<(Icon, u32)>,
    label: &str,
    right_label: &str,
    url: &str,
    chrome: Chrome,
    first: bool,
) -> impl IntoElement {
    let url = url.to_string();
    setting_row(
        icon,
        label,
        None,
        chrome,
        first,
        false,
        div()
            .id(SharedString::from(format!("link-{label}")))
            .text_size(px(12.))
            .text_color(rgb(chrome.accent))
            .cursor_pointer()
            .child(right_label.to_string())
            .on_mouse_down(MouseButton::Left, move |_e, _w, _cx| {
                if url == "file" {
                    if let Some(path) = notices_path() {
                        let _ = std::process::Command::new("open").arg(path).spawn();
                    }
                } else if let Err(err) = fastab_util::open_url(&url) {
                    error!(%err, "Failed to open url");
                }
            }),
    )
}

fn notices_path() -> Option<PathBuf> {
    fastab_util::directories::resources_path()
        .ok()
        .map(|dir| dir.join("Licenses/THIRD_PARTY_NOTICES.txt"))
}

pub(crate) fn locale_is_zh() -> bool {
    let pref = fastab_settings::settings::get_string_or("dashboard.language", "system".into());
    match pref.as_str() {
        "zh-CN" | "zh" => true,
        "en" => false,
        _ => system_locale_is_zh(),
    }
}

/// The content size for the setup pages (`compact`) or the settings.
fn window_size(compact: bool) -> (f32, f32) {
    if compact { (SETUP_W, SETUP_H) } else { (WIN_W, WIN_H) }
}

/// Resizes the Settings window keeping its top edge and horizontal center, so
/// it grows or shrinks in place rather than from the bottom-left corner as
/// `Window::resize` (`setContentSize:`) does. The Settings process has one
/// GPUI window; the Accessibility guide card is not one.
fn resize_settings_window(width: f32, height: f32, animate: bool) {
    #[cfg(target_os = "macos")]
    unsafe {
        use cocoa::base::{YES, id, nil};
        use cocoa::foundation::{NSPoint, NSRect, NSSize};
        use objc::runtime::{BOOL, Class, NO};
        use objc::{class, msg_send, sel, sel_impl};

        let Some(gpui_window) = Class::get("GPUIWindow") else {
            return;
        };
        let app: id = msg_send![class!(NSApplication), sharedApplication];
        let windows: id = msg_send![app, windows];
        if windows == nil {
            return;
        }
        let count: usize = msg_send![windows, count];
        for index in 0..count {
            let window: id = msg_send![windows, objectAtIndex: index];
            let ours: BOOL = msg_send![window, isKindOfClass: gpui_window];
            if ours == NO {
                continue;
            }
            let frame: NSRect = msg_send![window, frame];
            let content: NSRect = msg_send![window, contentRectForFrameRect: frame];
            let wanted = NSRect::new(content.origin, NSSize::new(f64::from(width), f64::from(height)));
            let mut next: NSRect = msg_send![window, frameRectForContentRect: wanted];
            let top = frame.origin.y + frame.size.height;
            next.origin = NSPoint::new(
                frame.origin.x + (frame.size.width - next.size.width) / 2.0,
                top - next.size.height,
            );
            let animate: BOOL = if animate { YES } else { NO };
            let _: () = msg_send![window, setFrame: next display: YES animate: animate];
            return;
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (width, height, animate);
}

fn system_locale_is_zh() -> bool {
    #[cfg(target_os = "macos")]
    unsafe {
        use cocoa::base::{id, nil};
        use cocoa::foundation::NSString;
        use objc::runtime::{BOOL, NO};
        use objc::{class, msg_send, sel, sel_impl};
        let langs: id = msg_send![class!(NSLocale), preferredLanguages];
        if langs == nil {
            return false;
        }
        let first: id = msg_send![langs, firstObject];
        if first == nil {
            return false;
        }
        let prefix = NSString::alloc(nil).init_str("zh");
        let matched: BOOL = msg_send![first, hasPrefix: prefix];
        let _: () = msg_send![prefix, release];
        matched != NO
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

fn activate_app() {
    #[cfg(target_os = "macos")]
    unsafe {
        use cocoa::base::{YES, id};
        use objc::{class, msg_send, sel, sel_impl};
        let app: id = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, activateIgnoringOtherApps: YES];
    }
}

pub fn open_settings_window(cx: &mut App, proxy: EventLoopProxy) -> anyhow::Result<SettingsHandle> {
    // Without Accessibility the gate is certain, so open at its size. The Shell
    // check is asynchronous; if only that is missing, the first page corrects
    // the size without an animation.
    let compact = permissions::accessibility_is_missing();
    let (width, height) = window_size(compact);
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
    let handle = cx.open_window_sync(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(SETTINGS_WINDOW_TITLE.into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(SETTINGS_TRAFFIC_LIGHT_X), px(SETTINGS_TRAFFIC_LIGHT_Y))),
            }),
            focus: true,
            show: true,
            kind: gpui::WindowKind::Normal,
            is_movable: true,
            // Only the app changes the size (`window_size`); long pages scroll.
            is_resizable: false,
            ..Default::default()
        },
        move |window, cx| {
            window.set_window_title(SETTINGS_WINDOW_TITLE);
            let entity = cx.new(|cx| {
                // Coming back to the window (from System Settings, say) checks
                // again, as SnipLite does when its window becomes key: a
                // permission or login item changed elsewhere shows at once.
                cx.observe_window_activation(window, |this: &mut SettingsWindow, window, cx| {
                    if !window.is_window_active() {
                        return;
                    }
                    this.login_enabled = launch_at_login_enabled();
                    if this.repairing.is_none() {
                        permissions::spawn_check(&this.proxy);
                    }
                    cx.notify();
                })
                .detach();
                SettingsWindow {
                    section: Section::Appearance,
                    proxy: proxy.clone(),
                    gate: PermissionSnapshot::checking(),
                    repairing: None,
                    permission_merge: PermissionMergeState::default(),
                    copied_doctor: false,
                    copied_version: false,
                    menus: MenuControls::new(cx),
                    setup: SetupFlow::NotShown,
                    window_title: SETTINGS_WINDOW_TITLE.into(),
                    login_enabled: launch_at_login_enabled(),
                    login_error: None,
                    compact,
                    size_settled: false,
                    update_state: UpdateState::Idle,
                    update_cancel: None,
                    update_round: 0,
                    ai: AI_SETTINGS_VISIBLE.then(|| cx.new(|cx| ai::AiSettings::new(proxy.clone(), cx))),
                }
            });
            let weak = entity.downgrade();
            window.on_window_should_close(cx, move |_window, cx| {
                let mut allow_close = true;
                let _ = weak.update(cx, |this, cx| {
                    // Don't interrupt the final bundle-swap step.
                    if matches!(this.update_state, UpdateState::Installing(_)) {
                        allow_close = false;
                        return;
                    }
                    this.cancel_update(cx);
                    this.clear_ai_draft(cx);
                });
                allow_close
            });
            entity
        },
    )?;
    handle
        .update(cx, |_view, window, _cx| {
            window.activate_window();
        })
        .ok();
    activate_app();
    start_permission_poller(handle, cx);
    Ok(handle)
}

fn start_permission_poller(handle: SettingsHandle, cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_millis(800)).await;
            let keep_going = cx
                .update(|cx| {
                    handle.update(cx, |this, _window, _cx| {
                        // Kept running after everything is granted: a revoked
                        // Accessibility grant must show here too, not only after
                        // the window is opened again.
                        if this.repairing.is_some() {
                            // A repair owns the next permission snapshot. Starting
                            // another check here could advance its generation and
                            // make the repair-complete result look stale.
                            return true;
                        }
                        let ax_now_ready = !permissions::accessibility_is_missing();
                        let ax_marked_ready = this.gate.accessibility == PermReady::Ready;
                        if ax_now_ready != ax_marked_ready {
                            this.proxy.send_event(Event::ReloadAccessibility).ok();
                            permissions::spawn_check(&this.proxy);
                        }
                        true
                    })
                })
                .unwrap_or(false);
            if !keep_going {
                break;
            }
        }
    })
    .detach();
}

#[derive(Default)]
struct PermissionMergeState {
    /// The repair task currently owned by this settings window. Completion
    /// snapshots from another window must not clear that task, even when all
    /// permission values happen to be identical.
    active_repair_generation: Option<u64>,
    /// The newest check generation accepted by this view.
    latest_generation: Option<u64>,
    /// Whether the newest accepted snapshot already includes the optional IME
    /// result. A required snapshot arriving after its enriched companion is a
    /// duplicate/out-of-order event and must not regress the IME state.
    latest_is_enriched: bool,
    /// A repair-complete required snapshot whose enriched companion is still
    /// allowed to fill in the optional IME state.
    pending_repair_generation: Option<u64>,
}

fn is_enriched_snapshot(snapshot: &PermissionSnapshot) -> bool {
    snapshot.input_method != PermReady::Checking
}

fn merge_permission_snapshot(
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

pub fn apply_permission_snapshot(handle: &SettingsHandle, snapshot: PermissionSnapshot, cx: &mut App) {
    handle
        .update(cx, |view, _window, cx| {
            merge_permission_snapshot(
                &mut view.gate,
                &mut view.repairing,
                &mut view.permission_merge,
                snapshot,
            );
            cx.notify();
        })
        .ok();
}

pub fn refresh_permission_check(handle: &SettingsHandle, proxy: &EventLoopProxy, cx: &mut App) {
    let idle = handle
        .update(cx, |view, _window, _cx| view.repairing.is_none())
        .unwrap_or(false);
    if idle {
        permissions::spawn_check(proxy);
    }
}

pub fn focus_settings(handle: &SettingsHandle, cx: &mut App) -> bool {
    let ok = handle
        .update(cx, |_view, window, _cx| {
            window.activate_window();
        })
        .is_ok();
    if ok {
        activate_app();
    }
    ok
}

/// Closes the window from the "All set" page. A permission revoked and granted
/// again can bring that page up over a running update, which closing would
/// cancel; the settings come back instead.
fn close_after_setup(handle: &SettingsHandle, cx: &mut App) {
    let updating = handle
        .update(cx, |view, _window, cx| {
            let updating = matches!(
                view.update_state,
                UpdateState::Downloading { .. } | UpdateState::Installing(_)
            );
            if updating {
                view.finish_setup(cx);
            }
            updating
        })
        .unwrap_or(true);
    if !updating {
        close_settings(handle, cx);
    }
}

pub fn close_settings(handle: &SettingsHandle, cx: &mut App) {
    handle
        .update(cx, |view, window, cx| {
            view.cancel_update(cx);
            view.clear_ai_draft(cx);
            window.remove_window();
        })
        .ok();
}

fn settings_section_from_path(path: &str) -> Section {
    let path = path.to_ascii_lowercase();
    // Tray / CLI still send the WebView-era paths. Map them onto the
    // native pages that actually hold that content.
    if path.contains("update") {
        Section::Updates
    } else if path.contains("permission") {
        Section::Permissions
    } else if path.contains("general") {
        Section::General
    } else if path.contains("behavior") || path.contains("autocomplete") {
        Section::Behavior
    } else if path.contains("jev") || path.ends_with("/ai") || path == "ai" {
        if AI_SETTINGS_VISIBLE {
            Section::Ai
        } else {
            Section::Appearance
        }
    } else if path.contains("about") || path.contains("help") || path.contains("troubleshoot") {
        Section::About
    } else {
        Section::Appearance
    }
}

pub fn set_settings_section(handle: &SettingsHandle, path: &str, cx: &mut App) {
    let section = settings_section_from_path(path);
    let trigger_update_check = section == Section::Updates && path.contains("check=1");
    handle
        .update(cx, |view, _window, cx| {
            if view.section != section {
                view.clear_ai_draft(cx);
            }
            view.section = section;
            view.menus.menu = None;
            if trigger_update_check {
                view.start_update_check(cx);
            }
            cx.notify();
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::PermReady;

    fn snapshot(accessibility: PermReady, shell: PermReady, input_method: PermReady) -> PermissionSnapshot {
        snapshot_with_generation(1, accessibility, shell, input_method)
    }

    fn snapshot_with_generation(
        generation: u64,
        accessibility: PermReady,
        shell: PermReady,
        input_method: PermReady,
    ) -> PermissionSnapshot {
        PermissionSnapshot {
            accessibility,
            shell,
            input_method,
            error: None,
            generation,
            completes_repair: false,
        }
    }

    #[test]
    fn webview_deep_links_open_the_matching_native_page() {
        assert_eq!(settings_section_from_path("/"), Section::Appearance);
        assert_eq!(settings_section_from_path("/appearance"), Section::Appearance);
        assert_eq!(settings_section_from_path("/preferences"), Section::Appearance);
        assert_eq!(settings_section_from_path("/general"), Section::General);
        assert_eq!(settings_section_from_path("/behavior"), Section::Behavior);
        assert_eq!(settings_section_from_path("/autocomplete"), Section::Behavior);
        assert_eq!(settings_section_from_path("/permissions"), Section::Permissions);
        assert_eq!(settings_section_from_path("/updates"), Section::Updates);
        assert_eq!(settings_section_from_path("/updates?check=1"), Section::Updates);
        assert_eq!(settings_section_from_path("/ai"), Section::Appearance);
        assert_eq!(settings_section_from_path("/jev"), Section::Appearance);
        assert_eq!(settings_section_from_path("/about"), Section::About);
        assert_eq!(settings_section_from_path("/help"), Section::About);
        assert_eq!(settings_section_from_path("/troubleshooting"), Section::About);
    }

    #[test]
    fn settings_do_not_show_the_gate_while_permissions_are_checking() {
        assert!(PermissionSnapshot::checking().still_checking());
        assert!(!shows_permission_gate(&PermissionSnapshot::checking()));
        assert!(snapshot(PermReady::Ready, PermReady::Checking, PermReady::Ready).still_checking());
        assert!(!snapshot(PermReady::Ready, PermReady::Ready, PermReady::Checking).still_checking());
    }

    #[test]
    fn late_ime_snapshot_does_not_clear_in_flight_repair() {
        let mut gate = snapshot(PermReady::Missing, PermReady::Ready, PermReady::Checking);
        let mut repairing = Some(PermId::Accessibility);
        let mut merge_state = PermissionMergeState {
            active_repair_generation: Some(2),
            ..Default::default()
        };
        let mut ime_fill = snapshot_with_generation(1, PermReady::Missing, PermReady::Ready, PermReady::Missing);
        merge_permission_snapshot(&mut gate, &mut repairing, &mut merge_state, ime_fill.clone());
        assert_eq!(repairing, Some(PermId::Accessibility));
        assert_eq!(gate.input_method, PermReady::Checking);

        ime_fill.generation = 2;
        ime_fill.completes_repair = true;
        ime_fill.accessibility = PermReady::Ready;
        merge_permission_snapshot(&mut gate, &mut repairing, &mut merge_state, ime_fill);
        assert_eq!(repairing, None);
        assert_eq!(gate.accessibility, PermReady::Ready);
    }

    #[test]
    fn late_enriched_snapshot_cannot_overwrite_repair_complete_state() {
        let mut gate = snapshot_with_generation(1, PermReady::Missing, PermReady::Ready, PermReady::Checking);
        let mut repairing = Some(PermId::Accessibility);
        let mut merge_state = PermissionMergeState {
            active_repair_generation: Some(2),
            ..Default::default()
        };

        merge_permission_snapshot(
            &mut gate,
            &mut repairing,
            &mut merge_state,
            snapshot_with_generation(1, PermReady::Missing, PermReady::Ready, PermReady::Missing),
        );

        let mut repaired = snapshot_with_generation(2, PermReady::Ready, PermReady::Ready, PermReady::Checking);
        repaired.completes_repair = true;
        merge_permission_snapshot(&mut gate, &mut repairing, &mut merge_state, repaired);
        assert_eq!(repairing, None);
        assert_eq!(gate.accessibility, PermReady::Ready);
        assert_eq!(gate.shell, PermReady::Ready);
        assert_eq!(gate.input_method, PermReady::Checking);

        merge_permission_snapshot(
            &mut gate,
            &mut repairing,
            &mut merge_state,
            snapshot_with_generation(1, PermReady::Missing, PermReady::Ready, PermReady::Missing),
        );
        assert_eq!(gate.accessibility, PermReady::Ready);
        assert_eq!(gate.shell, PermReady::Ready);
        assert_eq!(gate.input_method, PermReady::Checking);

        merge_permission_snapshot(
            &mut gate,
            &mut repairing,
            &mut merge_state,
            snapshot_with_generation(2, PermReady::Ready, PermReady::Ready, PermReady::Ready),
        );
        assert_eq!(gate.accessibility, PermReady::Ready);
        assert_eq!(gate.shell, PermReady::Ready);
        assert_eq!(gate.input_method, PermReady::Ready);
        assert!(!gate.completes_repair);
    }

    #[test]
    fn stale_enriched_snapshot_is_ignored_after_a_new_required_snapshot() {
        let mut gate = snapshot_with_generation(1, PermReady::Ready, PermReady::Ready, PermReady::Checking);
        let mut repairing = None;
        let mut merge_state = PermissionMergeState::default();

        merge_permission_snapshot(
            &mut gate,
            &mut repairing,
            &mut merge_state,
            snapshot_with_generation(2, PermReady::Ready, PermReady::Ready, PermReady::Checking),
        );
        merge_permission_snapshot(
            &mut gate,
            &mut repairing,
            &mut merge_state,
            snapshot_with_generation(1, PermReady::Missing, PermReady::Ready, PermReady::Missing),
        );
        assert_eq!(gate.accessibility, PermReady::Ready);
        assert_eq!(gate.shell, PermReady::Ready);
        assert_eq!(gate.input_method, PermReady::Checking);
    }

    #[test]
    fn newer_required_generation_releases_repair_barrier_before_same_state_old_enrichment() {
        let mut gate = snapshot_with_generation(1, PermReady::Missing, PermReady::Ready, PermReady::Checking);
        let mut repairing = Some(PermId::Accessibility);
        let mut merge_state = PermissionMergeState {
            active_repair_generation: Some(2),
            ..Default::default()
        };

        let mut repaired = snapshot_with_generation(2, PermReady::Ready, PermReady::Ready, PermReady::Checking);
        repaired.completes_repair = true;
        merge_permission_snapshot(&mut gate, &mut repairing, &mut merge_state, repaired);
        assert_eq!(merge_state.pending_repair_generation, Some(2));

        merge_permission_snapshot(
            &mut gate,
            &mut repairing,
            &mut merge_state,
            snapshot_with_generation(3, PermReady::Ready, PermReady::Ready, PermReady::Checking),
        );
        assert_eq!(merge_state.pending_repair_generation, None);
        assert_eq!(merge_state.latest_generation, Some(3));

        merge_permission_snapshot(
            &mut gate,
            &mut repairing,
            &mut merge_state,
            snapshot_with_generation(2, PermReady::Ready, PermReady::Ready, PermReady::Missing),
        );
        assert_eq!(gate.input_method, PermReady::Checking);

        merge_permission_snapshot(
            &mut gate,
            &mut repairing,
            &mut merge_state,
            snapshot_with_generation(3, PermReady::Ready, PermReady::Ready, PermReady::Ready),
        );
        assert_eq!(gate.input_method, PermReady::Ready);
    }

    #[test]
    fn active_repair_completion_wins_over_a_newer_check_started_while_repairing() {
        let mut gate = snapshot_with_generation(1, PermReady::Missing, PermReady::Ready, PermReady::Checking);
        let mut repairing = Some(PermId::Accessibility);
        let mut merge_state = PermissionMergeState {
            active_repair_generation: Some(2),
            ..Default::default()
        };

        merge_permission_snapshot(
            &mut gate,
            &mut repairing,
            &mut merge_state,
            snapshot_with_generation(3, PermReady::Missing, PermReady::Missing, PermReady::Checking),
        );
        assert_eq!(repairing, Some(PermId::Accessibility));
        assert_eq!(gate.accessibility, PermReady::Missing);
        assert_eq!(gate.shell, PermReady::Ready);
        assert_eq!(merge_state.latest_generation, None);

        let mut repaired = snapshot_with_generation(2, PermReady::Ready, PermReady::Ready, PermReady::Checking);
        repaired.completes_repair = true;
        merge_permission_snapshot(&mut gate, &mut repairing, &mut merge_state, repaired);
        assert_eq!(repairing, None);
        assert_eq!(gate.accessibility, PermReady::Ready);
        assert_eq!(gate.shell, PermReady::Ready);
        assert_eq!(merge_state.latest_generation, Some(2));
        assert_eq!(merge_state.pending_repair_generation, Some(2));
    }

    #[test]
    fn previous_window_repair_completion_cannot_clear_current_window_repair() {
        let mut gate_b = snapshot_with_generation(2, PermReady::Ready, PermReady::Ready, PermReady::Checking);
        let mut repairing_b = Some(PermId::Accessibility);
        let mut merge_state_b = PermissionMergeState {
            active_repair_generation: Some(2),
            ..Default::default()
        };

        let mut old_completion = snapshot_with_generation(1, PermReady::Ready, PermReady::Ready, PermReady::Checking);
        old_completion.completes_repair = true;
        merge_permission_snapshot(&mut gate_b, &mut repairing_b, &mut merge_state_b, old_completion);
        assert_eq!(repairing_b, Some(PermId::Accessibility));
        assert_eq!(merge_state_b.active_repair_generation, Some(2));
        assert_eq!(gate_b.accessibility, PermReady::Ready);
        assert_eq!(gate_b.shell, PermReady::Ready);

        let mut current_completion =
            snapshot_with_generation(2, PermReady::Ready, PermReady::Ready, PermReady::Checking);
        current_completion.completes_repair = true;
        merge_permission_snapshot(&mut gate_b, &mut repairing_b, &mut merge_state_b, current_completion);
        assert_eq!(repairing_b, None);
        assert_eq!(merge_state_b.active_repair_generation, None);
    }

    #[test]
    fn finish_setup_marks_input_method_optional() {
        let production = include_str!("settings_ui.rs")
            .rsplit_once("mod tests {")
            .map(|(src, _)| src)
            .expect("production source");
        let start = production.find("fn permission_gate_page").expect("gate");
        let body = production[start..].split("fn link_row").next().expect("gate body");
        assert!(body.contains("PermId::Accessibility"));
        assert!(body.contains("PermId::Shell"));
        assert!(
            body.contains("PermId::InputMethod"),
            "Finish Setup still lists the input method"
        );
        assert!(
            body.contains("let required = id != PermId::InputMethod;") && body.contains("requirement_tag(required, zh"),
            "only the input method is tagged optional"
        );
        let tag = production
            .split("fn requirement_tag")
            .nth(1)
            .and_then(|rest| rest.split("fn permission_gate_page").next())
            .expect("requirement tag");
        assert!(tag.contains("(false, true) => \"非必选\""));
        assert!(tag.contains("(false, false) => \"Optional\""));
        let rows = body
            .split("let rows = [")
            .nth(1)
            .and_then(|rest| rest.split(']').next())
            .expect("rows");
        assert!(rows.contains("PermId::InputMethod"));
    }

    #[test]
    fn permission_pages_can_change_display_language() {
        let production = include_str!("settings_ui.rs")
            .rsplit_once("mod tests {")
            .map(|(src, _)| src)
            .expect("production source");

        let options = production
            .split("fn language_options")
            .nth(1)
            .and_then(|rest| rest.split("fn language_select").next())
            .expect("language options");
        assert!(options.contains("\"system\""));
        assert!(options.contains("\"en\""));
        assert!(options.contains("\"zh-CN\""));
        assert!(options.contains("跟随系统"));
        assert!(options.contains("Follow System"));

        let select = production
            .split("fn language_select")
            .nth(1)
            .and_then(|rest| rest.split("fn permission_language_bar").next())
            .expect("language select");
        assert!(select.contains("dashboard.language"));
        assert!(select.contains("set_string"));
        assert!(select.contains("\"zh-CN\" | \"zh\""));
        assert!(
            select.contains("language_options(zh),") && select.contains("current,"),
            "the menu must take the static option id, not the local String"
        );

        let bar = production
            .split("fn permission_language_bar")
            .nth(1)
            .and_then(|rest| rest.split("fn appearance_page").next())
            .expect("language bar");
        let reserved = bar.find("SETTINGS_TITLEBAR_H").expect("titlebar spacer");
        let menu = bar.find("language_select").expect("language menu");
        assert!(
            reserved < menu,
            "the language menu must sit below the titlebar drag strip"
        );

        let checking = production
            .split("fn permission_checking_page")
            .nth(1)
            .and_then(|rest| rest.split("fn permission_gate_page").next())
            .expect("checking page");
        assert!(checking.contains("permission_language_bar"));
        assert!(checking.contains("ec-perm-check-lang"));

        let gate = production
            .split("fn permission_gate_page")
            .nth(1)
            .and_then(|rest| rest.split("fn link_row").next())
            .expect("gate page");
        assert!(gate.contains("permission_language_bar"));
        assert!(gate.contains("ec-perm-lang"));

        let general = production
            .split("fn general_page")
            .nth(1)
            .and_then(|rest| rest.split("fn behavior_page").next())
            .expect("general page");
        assert!(
            general.contains("language_select(\"ec-lang\""),
            "general must keep the same language control"
        );
    }

    #[test]
    fn settings_show_the_gate_only_after_a_required_check_fails() {
        assert!(shows_permission_gate(&snapshot(
            PermReady::Missing,
            PermReady::Ready,
            PermReady::Ready
        )));
        assert!(shows_permission_gate(&snapshot(
            PermReady::Ready,
            PermReady::Missing,
            PermReady::Ready
        )));
        assert!(!shows_permission_gate(&snapshot(
            PermReady::Ready,
            PermReady::Ready,
            PermReady::Ready
        )));
        assert!(
            !shows_permission_gate(&snapshot(PermReady::Ready, PermReady::Ready, PermReady::Missing)),
            "optional input method must not send the user to the grant page"
        );
    }

    #[test]
    fn fix_all_does_not_open_system_settings_before_the_accessibility_check() {
        let production = include_str!("settings_ui.rs")
            .rsplit_once("mod tests {")
            .map(|(src, _)| src)
            .expect("production source");
        let start = production.find("ec-perm-fix-all").expect("Fix All");
        let end = (start + 1600).min(production.len());
        let body = &production[start..end];
        assert!(
            !body.contains("begin_accessibility_guide"),
            "Fix All must let repair() check Accessibility before opening System Settings"
        );
        assert!(body.contains("spawn_repair_all"));
    }

    #[test]
    fn theme_catalog_keeps_the_old_groups() {
        let ids = |appearance: ThemeAppearance| -> Vec<&'static str> {
            THEMES
                .iter()
                .filter(|theme| theme.appearance == appearance)
                .map(|theme| theme.id)
                .collect()
        };
        assert_eq!(ids(ThemeAppearance::System), ["system"]);
        assert_eq!(
            ids(ThemeAppearance::Light),
            ["light", "github-light", "claude-light", "catppuccin-latte"]
        );
        assert_eq!(
            ids(ThemeAppearance::Dark),
            [
                "dark",
                "github-dark",
                "claude-dark",
                "nord",
                "gruvbox-dark",
                "one-dark",
                "tokyo-night"
            ]
        );
    }

    #[test]
    fn every_offered_theme_has_a_file_or_is_built_in() {
        for theme in THEMES {
            if matches!(theme.id, "system" | "light" | "dark") {
                continue;
            }
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../themes")
                .join(format!("{}.json", theme.id));
            assert!(
                path.exists(),
                "{} is offered but themes/{}.json is missing",
                theme.id,
                theme.id
            );
        }
    }
}
