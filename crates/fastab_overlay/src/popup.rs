//! The popup: one window that follows an [`OverlayState`].

use std::sync::Arc;
use std::time::Duration;

use crate::list::{ClickInsert, click_insert_at_revision};
use crate::runtime::{App, Entity, Subscription, Task};
use crate::scene::{Scrolled, View};
use crate::state::OverlayState;
use crate::window::{Mouse, Panel};

/// One step of what moves in the popup.
const FRAME: Duration = Duration::from_millis(16);

/// Names a popup. It stays valid to ask about one that is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlayHandle(u64);

pub(crate) struct Popup {
    id: u64,
    state: Entity<OverlayState>,
    view: View,
    panel: Panel,
    shown: bool,
    /// The row and result the mouse went down on. Only an up on the same one is
    /// a click, so dragging off a row takes it back.
    pressed: Option<(usize, (u64, u64))>,
    animation: Option<Task<()>>,
    _observer: Subscription,
}

/// Opens a hidden window that follows `state`.
pub fn open_overlay_window(app: &mut App, state: Entity<OverlayState>) -> anyhow::Result<OverlayHandle> {
    anyhow::ensure!(app.can_open_windows, "this process has no window server");
    let id = app.next_id();
    let panel = Panel::open(move |mouse| {
        if !crate::application::with_app(|app| handle_mouse(app, id, mouse)) {
            tracing::debug!(?mouse, "Dropped a mouse event that came in the middle of other work");
        }
    })
    .ok_or_else(|| anyhow::anyhow!("AppKit returned no window"))?;
    let observer = app.observe(&state, move |_, app| {
        with_popup(app, id, |popup, app| {
            if popup.shown {
                popup.render(app);
            }
        });
    });
    app.popups.push(Popup {
        id,
        state,
        view: View::default(),
        panel,
        shown: false,
        pressed: None,
        animation: None,
        _observer: observer,
    });
    Ok(OverlayHandle(id))
}

/// Shows the window at a global Quartz point: from the top left of the primary
/// display. False when the state has nothing to show.
pub fn position_overlay(
    origin: (f64, f64),
    size: (f64, f64),
    handle: &OverlayHandle,
    app: &mut App,
) -> anyhow::Result<bool> {
    with_popup(app, handle.0, |popup, app| {
        let drawn = popup.render(app);
        if drawn {
            popup.shown = true;
            popup.panel.show_at(origin, size);
            popup.animate(app);
        }
        drawn
    })
    .ok_or_else(|| anyhow::anyhow!("the popup is closed"))
}

/// Hides the window and keeps it for the next time.
pub fn park_overlay_handle(handle: &OverlayHandle, app: &mut App) -> anyhow::Result<()> {
    with_popup(app, handle.0, |popup, _| {
        popup.shown = false;
        popup.pressed = None;
        popup.animation = None;
        popup.view = View::default();
        popup.panel.hide();
    })
    .ok_or_else(|| anyhow::anyhow!("the popup is closed"))
}

/// Destroys the window with its fonts and pictures.
pub fn close_overlay_window(handle: &OverlayHandle, app: &mut App) {
    let before = app.popups.len();
    app.popups.retain(|popup| popup.id != handle.0);
    if app.popups.is_empty() && before > 0 {
        if let Some(closed) = app.popup_closed.clone() {
            closed();
        }
    }
}

/// `None` when that popup is closed.
fn with_popup<R>(app: &mut App, id: u64, work: impl FnOnce(&mut Popup, &mut App) -> R) -> Option<R> {
    let index = app.popups.iter().position(|popup| popup.id == id)?;
    // Taken out, because the work needs the state the popup shows.
    let mut popup = app.popups.swap_remove(index);
    let result = work(&mut popup, app);
    app.popups.push(popup);
    Some(result)
}

impl Popup {
    /// Draws the state as it is now. False when it has nothing to show.
    fn render(&mut self, app: &mut App) -> bool {
        let overlay = self.state.read(app);
        let Some(scene) = self.view.lay_out(overlay, &self.panel.canvas.resources) else {
            return false;
        };
        let visible = self.view.newly_visible(&scene);
        let report = visible.zip(overlay.on_visible_range.clone());
        let revision = scene.revision;
        self.panel.set_scene(scene);
        if let Some((range, report)) = report {
            report(range, revision);
        }
        if self.shown {
            self.animate(app);
        }
        true
    }

    /// Keeps redrawing what moves, for as long as something does.
    fn animate(&mut self, app: &App) {
        let scene = self.panel.scene();
        if scene.marquee().is_none() && scene.pulse().is_none() {
            self.animation = None;
            return;
        }
        if self.animation.is_some() {
            return;
        }
        let id = self.id;
        self.animation = Some(app.spawn(async move |app| {
            let mut last = f32::NAN;
            loop {
                app.executor().timer(FRAME).await;
                let moving = app.update(|app| with_popup(app, id, |popup, _| popup.step(&mut last)));
                if moving != Some(true) {
                    return;
                }
            }
        }));
    }

    fn step(&mut self, last: &mut f32) -> bool {
        let scene = self.panel.scene();
        let clock = &self.panel.canvas.clock;
        let mut moving = false;
        if let Some((marquee, area)) = scene.marquee() {
            moving = true;
            let offset = clock.marquee_offset(marquee.extra);
            // It rests at both ends.
            if (offset - *last).abs() > 0.1 || last.is_nan() {
                *last = offset;
                self.panel.redraw(area);
            }
        }
        if let Some((_, area)) = scene.pulse()
            && clock.is_pulsing()
        {
            moving = true;
            self.panel.redraw(area);
        }
        if !moving {
            // Dropping it here would cancel the task this runs in, which is
            // about to return anyway.
            if let Some(task) = self.animation.take() {
                task.detach();
            }
        }
        moving
    }
}

/// What a mouse event asks for once the popup is back in its place.
enum Asked {
    Insert(Box<ClickInsert>, Arc<dyn Fn(ClickInsert) + Send + Sync>),
    DisableDevMode(Option<Arc<dyn Fn() + Send + Sync>>),
}

fn handle_mouse(app: &mut App, id: u64, mouse: Mouse) {
    let asked = with_popup(app, id, |popup, app| popup.mouse(mouse, app)).flatten();
    match asked {
        Some(Asked::Insert(click, insert)) => insert(*click),
        Some(Asked::DisableDevMode(Some(disable))) => disable(),
        Some(Asked::DisableDevMode(None)) | None => {},
    }
}

impl Popup {
    fn mouse(&mut self, mouse: Mouse, app: &mut App) -> Option<Asked> {
        if !self.shown {
            return None;
        }
        let scene = self.panel.scene();
        match mouse {
            Mouse::Down(point) => {
                self.pressed = scene.row_at(point).map(|row| (row, scene.revision));
                if !scene.disable_dev_mode.is_some_and(|area| area.contains(point)) {
                    return None;
                }
                let state = self.state.clone();
                state.update(app, |overlay, cx| {
                    overlay.show_dev_banner = false;
                    cx.notify();
                    Some(Asked::DisableDevMode(overlay.on_disable_dev_mode.clone()))
                })
            },
            Mouse::Up(point) => {
                let pressed = self.pressed.take()?;
                let row = scene.row_at(point)?;
                if pressed != (row, scene.revision) {
                    return None;
                }
                let state = self.state.clone();
                state.update(app, |overlay, cx| {
                    let search = overlay.search_term.clone();
                    let click = click_insert_at_revision(overlay, scene.revision, row, &search)?;
                    overlay.invalidate_ai_request();
                    overlay.selected = row;
                    overlay.has_changed_index = true;
                    cx.notify();
                    Some(Asked::Insert(Box::new(click), overlay.on_click_insert.clone()?))
                })
            },
            Mouse::Wheel { at, delta } => {
                let overlay = self.state.read(app);
                match self.view.scroll(&scene, overlay, at, delta) {
                    Scrolled::Nothing => {},
                    Scrolled::Content => {
                        self.render(app);
                    },
                    Scrolled::Title => {
                        // Reading a row is browsing: late recommendations must
                        // not reorder the list, and what Enter accepts stays.
                        let state = self.state.clone();
                        state.update(app, |overlay, cx| {
                            overlay.invalidate_ai_request();
                            cx.notify();
                        });
                    },
                }
                None
            },
        }
    }
}
