//! The popup: one window that follows an [`OverlayState`].

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use crate::list::{ClickInsert, click_insert_at_revision};
use crate::runtime::{App, Entity, Task};
use crate::scene::{Marquee, Scrolled, View};
use crate::state::{OverlayState, VisibleRowsCallback};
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
    /// What slides, and the task that moves it.
    animation: Option<(Marquee, Task<()>)>,
    /// `App::changes` at the last drawing.
    drawn: Option<u64>,
}

/// Opens a hidden window that follows `state`.
pub fn open_overlay_window(app: &mut App, state: Entity<OverlayState>) -> anyhow::Result<OverlayHandle> {
    anyhow::ensure!(app.can_open_windows, "this process has no window server");
    let id = app.next_popup();
    let panel = Panel::open(move |mouse| {
        if !crate::application::with_app(|app| handle_mouse(app, id, mouse)) {
            tracing::debug!(?mouse, "Dropped a mouse event that came in the middle of other work");
        }
    })
    .ok_or_else(|| anyhow::anyhow!("AppKit returned no window"))?;
    app.popups.push(Popup {
        id,
        state,
        view: View::default(),
        panel,
        shown: false,
        pressed: None,
        animation: None,
        drawn: None,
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
    let (shown, drawn) = with_popup(app, handle.0, |popup, app| {
        if popup.shown && popup.drawn == Some(app.changes()) {
            let shown = popup.panel.show_at(origin, size);
            if shown {
                popup.animate(app);
            }
            return (shown, None);
        }
        let drawn = popup.render(app);
        let shown = drawn.scene && popup.panel.show_at(origin, size);
        if shown {
            popup.shown = true;
            popup.animate(app);
        }
        (shown, Some(drawn))
    })
    .ok_or_else(|| anyhow::anyhow!("the popup is closed"))?;
    report(drawn);
    Ok(shown)
}

/// Hides the window and keeps it for the next time.
pub fn park_overlay_handle(handle: &OverlayHandle, app: &mut App) -> anyhow::Result<()> {
    with_popup(app, handle.0, |popup, _| {
        popup.shown = false;
        popup.pressed = None;
        popup.animation = None;
        popup.drawn = None;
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

/// Draws what shown popups do not show yet. Placing a window has drawn it already.
pub(crate) fn redraw_changed(app: &mut App) {
    let changes = Some(app.changes());
    let stale = |popup: &Popup| popup.shown && popup.drawn != changes;
    while let Some(id) = app.popups.iter().find(|popup| stale(popup)).map(|popup| popup.id) {
        report(with_popup(app, id, Popup::render));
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

/// What drawing the state came to.
#[derive(Default)]
struct Drawn {
    /// False when the state has nothing to show.
    scene: bool,
    /// The rows now on show, for whoever asked to hear of them.
    visible: Option<(VisibleRowsCallback, Range<usize>, (u64, u64))>,
}

/// Called with the popup back in its place, since the listener may close it.
fn report(drawn: Option<Drawn>) {
    if let Some((listener, range, revision)) = drawn.and_then(|drawn| drawn.visible) {
        listener(range, revision);
    }
}

impl Popup {
    /// Draws the state as it is now.
    fn render(&mut self, app: &mut App) -> Drawn {
        self.drawn = Some(app.changes());
        let overlay = self.state.read(app);
        let Some(scene) = self.view.lay_out(&overlay, &self.panel.canvas.resources) else {
            return Drawn::default();
        };
        let visible = self.view.newly_visible(&scene).zip(overlay.on_visible_range.clone());
        drop(overlay);
        let revision = scene.revision;
        self.panel.set_scene(scene);
        if self.shown {
            self.animate(app);
        }
        Drawn {
            scene: true,
            visible: visible.map(|(range, listener)| (listener, range, revision)),
        }
    }

    /// Keeps redrawing what moves, for as long as something does.
    fn animate(&mut self, app: &App) {
        let Some((marquee, _)) = self.panel.scene().marquee() else {
            self.animation = None;
            return;
        };
        // Another title gets its own task: this one may be asleep at an end.
        if self.animation.as_ref().is_some_and(|(moving, _)| *moving == marquee) {
            return;
        }
        let id = self.id;
        let mut wait = FRAME.max(self.panel.canvas.clock.marquee_rest(marquee.extra));
        let task = app.spawn(async move |app| {
            let mut last = f32::NAN;
            loop {
                app.executor().timer(wait).await;
                let next = app.update(|app| with_popup(app, id, |popup, _| popup.step(&mut last)));
                let Some(next) = next.flatten() else {
                    return;
                };
                wait = next;
            }
        });
        self.animation = Some((marquee, task));
    }

    /// Moves the title and says when to do it again: not before it has rested.
    fn step(&mut self, last: &mut f32) -> Option<Duration> {
        let Some((marquee, area)) = self.panel.scene().marquee() else {
            // Dropping it here would cancel the task this runs in, which is
            // about to return anyway.
            if let Some((_, task)) = self.animation.take() {
                task.detach();
            }
            return None;
        };
        let offset = self.panel.canvas.clock.marquee_offset(marquee.extra);
        // It rests at both ends.
        if (offset - *last).abs() > 0.1 || last.is_nan() {
            *last = offset;
            self.panel.redraw(area);
        }
        Some(FRAME.max(self.panel.canvas.clock.marquee_rest(marquee.extra)))
    }
}

/// What a mouse event asks for once the popup is back in its place.
enum Asked {
    Insert(Box<ClickInsert>, Arc<dyn Fn(ClickInsert) + Send + Sync>),
    DisableDevMode(Option<Arc<dyn Fn() + Send + Sync>>),
    Report(Drawn),
}

fn handle_mouse(app: &mut App, id: u64, mouse: Mouse) {
    let asked = with_popup(app, id, |popup, app| popup.mouse(mouse, app)).flatten();
    match asked {
        Some(Asked::Insert(click, insert)) => insert(*click),
        Some(Asked::DisableDevMode(Some(disable))) => disable(),
        Some(Asked::Report(drawn)) => report(Some(drawn)),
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
                    overlay.selected = row;
                    overlay.has_changed_index = true;
                    cx.notify();
                    Some(Asked::Insert(Box::new(click), overlay.on_click_insert.clone()?))
                })
            },
            Mouse::Wheel { at, delta } => {
                let scrolled = self.view.scroll(&scene, &self.state.read(app), at, delta);
                match scrolled {
                    Scrolled::Nothing => None,
                    Scrolled::Moved => Some(Asked::Report(self.render(app))),
                }
            },
        }
    }
}
