//! Where everything in the popup goes.
//!
//! [`View::lay_out`] turns the overlay's state into a [`Scene`]: rectangles,
//! lines of text and icons at fixed places, plus the areas that answer to the
//! mouse. It draws nothing and only asks how wide a text is, so a test can check
//! it without a window. Positions are points from the top left of the window.

use std::collections::HashMap;
use std::ops::Range;

use crate::icons::Icon;
use crate::list::{
    CARD_SHADOW_BLUR, DEV_BANNER_HEIGHT, LOADING_DOTS, MarkKind, OverlayTheme, POPOUT_RADIUS, POPOUT_WIDTH,
    ScrollStrategy, SuggestionItem, TitleOverflow, card_radius, common_prefix_for, icon_size_for_row, layout_gap,
    layout_pad, name_marks, row_pad_left, selected_item_description, smart_scroll_strategy,
    strip_typed_directory_prefix, suggestion_footer_height, suggestion_visible_rows, unquote_shell_token,
    visible_range_for_scroll, visible_suggestion_title,
};
use crate::overlay_content_size_with_context;
use crate::state::OverlayState;

/// What a line takes up for each point of its font, as the popup always had it.
const LINE_HEIGHT: f32 = std::f32::consts::GOLDEN_RATIO;
/// "No description", on any theme.
const EMPTY_TEXT: u32 = 0x8c8c8c;
const TITLE_GAP: f32 = 5.0;
/// An overflow this small is not worth moving a title for.
const MARQUEE_THRESHOLD: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub(crate) fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self { x, y, width, height }
    }

    pub(crate) fn right(&self) -> f32 {
        self.x + self.width
    }

    pub(crate) fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub(crate) fn middle(&self) -> f32 {
        self.y + self.height / 2.0
    }

    pub(crate) fn middle_x(&self) -> f32 {
        self.x + self.width / 2.0
    }

    pub(crate) fn inflated(&self, pad: f32) -> Self {
        Self::new(
            self.x - pad,
            self.y - pad,
            self.width + pad * 2.0,
            self.height + pad * 2.0,
        )
    }

    pub(crate) fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub(crate) fn intersects(&self, other: &Self) -> bool {
        self.x < other.right() && other.x < self.right() && self.y < other.bottom() && other.y < self.bottom()
    }

    /// What the two have in common; empty, at the nearer corner, when nothing.
    /// A rect inside `other` comes back as it is: worked out again, its edges
    /// could move by a rounding error, and a clip edge that moves changes the
    /// antialiasing where two rows meet.
    pub(crate) fn intersection(&self, other: &Self) -> Self {
        if self.x >= other.x && self.y >= other.y && self.right() <= other.right() && self.bottom() <= other.bottom() {
            return *self;
        }
        let (left, top) = (self.x.max(other.x), self.y.max(other.y));
        Self::new(
            left,
            top,
            (self.right().min(other.right()) - left).max(0.0),
            (self.bottom().min(other.bottom()) - top).max(0.0),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Color {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

impl Color {
    pub(crate) fn rgb(value: u32) -> Self {
        let channel = |shift: u32| ((value >> shift) & 0xff) as f32 / 255.0;
        Self {
            red: channel(16),
            green: channel(8),
            blue: channel(0),
            alpha: 1.0,
        }
    }

    fn with_alpha(self, alpha: f32) -> Self {
        Self { alpha, ..self }
    }

    /// CSS `brightness()`, which the WebView put on the selected row and again
    /// on its match marks.
    fn brightness(self, factor: f32) -> Self {
        let scale = |channel: f32| (channel * factor).clamp(0.0, 1.0);
        Self {
            red: scale(self.red),
            green: scale(self.green),
            blue: scale(self.blue),
            alpha: self.alpha,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Style {
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    /// The system's interface font in place of the list's family.
    pub system: bool,
}

impl Style {
    fn plain(size: f32) -> Self {
        Self {
            size,
            ..Self::default()
        }
    }

    /// What a description is set in. Only the titles have a fixed-width font of
    /// their own; a family the user chose is for everything.
    fn description(overlay: &OverlayState, size: f32) -> Self {
        Self {
            italic: true,
            system: !overlay.custom_font_family,
            ..Self::plain(size)
        }
    }

    fn bold(self) -> Self {
        Self { bold: true, ..self }
    }

    pub(crate) fn line_height(&self) -> f32 {
        self.size * LINE_HEIGHT
    }
}

/// A stretch of a line that differs from the rest of it. Bytes of its text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mark {
    pub range: Range<usize>,
    pub color: Color,
    pub background: Option<Color>,
    pub underline: bool,
}

/// One line of text, centered on `middle` and cut off at `clip`.
#[derive(Clone)]
pub(crate) struct Line {
    pub text: String,
    pub marks: Vec<Mark>,
    pub style: Style,
    pub color: Color,
    pub x: f32,
    pub middle: f32,
    pub clip: Rect,
    /// Ends in an ellipsis where it would pass this width.
    pub truncate: Option<f32>,
    pub marquee: Option<Marquee>,
}

/// A selected title that does not fit slides back and forth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Marquee {
    /// Tells one sliding title from the next, which starts from rest.
    pub key: (u64, usize),
    pub extra: f32,
}

#[derive(Clone)]
pub(crate) enum Item {
    Fill {
        rect: Rect,
        color: Color,
        radius: f32,
    },
    Line(Line),
    /// Drawn whole, then cut off at `clip`.
    Icon {
        rect: Rect,
        clip: Rect,
        icon: Icon,
    },
    /// Wrapped text whose first line starts at `rect.y`, cut off at `clip`.
    Paragraph {
        text: String,
        style: Style,
        color: Color,
        rect: Rect,
        clip: Rect,
    },
}

/// A rounded panel and what is in it. Contents never pass its corners.
#[derive(Clone)]
pub(crate) struct Card {
    pub rect: Rect,
    pub radius: f32,
    pub color: Option<Color>,
    pub shadow: bool,
    pub items: Vec<Item>,
}

impl Card {
    /// With the shadow around it.
    pub(crate) fn outline(&self) -> Rect {
        let around = if self.shadow { CARD_SHADOW_BLUR as f32 } else { 0.0 };
        Rect::new(
            self.rect.x - around,
            self.rect.y - around,
            self.rect.width + around * 2.0,
            self.rect.height + around * 2.0,
        )
    }
}

#[derive(Clone, Default)]
pub(crate) struct Scene {
    pub family: String,
    pub cards: Vec<Card>,
    pub rows: Vec<(usize, Rect)>,
    /// The result the rows came from; a click on an older one is refused.
    pub revision: (u64, u64),
    pub list: Rect,
    pub footer: Rect,
    pub popout: Rect,
    pub disable_dev_mode: Option<Rect>,
    /// The row index of everything the list viewport shows, even in part.
    pub visible: Range<usize>,
}

impl Scene {
    pub(crate) fn row_at(&self, point: (f32, f32)) -> Option<usize> {
        if !self.list.contains(point) {
            return None;
        }
        self.rows
            .iter()
            .find(|(_, rect)| rect.contains(point))
            .map(|(index, _)| *index)
    }

    fn lines(&self) -> impl Iterator<Item = &Line> {
        self.cards
            .iter()
            .flat_map(|card| &card.items)
            .filter_map(|item| match item {
                Item::Line(line) => Some(line),
                _ => None,
            })
    }

    pub(crate) fn marquee(&self) -> Option<(Marquee, Rect)> {
        self.lines().find_map(|line| Some((line.marquee?, line.clip)))
    }
}

pub(crate) trait Measure {
    fn line_width(&self, family: &str, style: Style, text: &str) -> f32;
    fn paragraph_height(&self, family: &str, style: Style, text: &str, width: f32) -> f32;
}

/// What a wheel gesture did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scrolled {
    Nothing,
    Moved,
}

/// What the window remembers between two scenes.
#[derive(Default)]
pub(crate) struct View {
    list_offset: f32,
    /// `(selected, count, visible rows, revision)` when the selection was last
    /// brought into view. The wheel is not in it, or it would snap back.
    scrolled_for: Option<(usize, usize, usize, u64)>,
    reported: Option<((u64, u64), Range<usize>)>,
    common_prefix: Option<CommonPrefixCache>,
    widths: Widths,
    /// Titles the user scrolled, by row, for one revision of the rows.
    title_offsets: (u64, HashMap<usize, f32>),
    /// The widest each visible title can scroll.
    title_limits: HashMap<usize, f32>,
    footer_offset: f32,
    footer_limit: f32,
    popout_offset: f32,
    popout_limit: f32,
    description_key: Option<(usize, u64, String)>,
}

struct CommonPrefixCache {
    revision: (u64, u64),
    kind: String,
    is_dotdot: bool,
    term: String,
    prefix: String,
}

#[derive(Default)]
struct Widths {
    key: Option<((u64, u64), u32, String, String)>,
    rows: HashMap<usize, (f32, f32)>,
}

impl View {
    /// `None` when there is nothing to show.
    pub(crate) fn lay_out(&mut self, overlay: &OverlayState, measure: &dyn Measure) -> Option<Scene> {
        let count = overlay.items.len();
        if !overlay.visible || (count == 0 && !overlay.loading && !overlay.has_current_arg()) {
            return None;
        }
        let font_size = overlay.effective_font_size();
        let family = overlay.font_family.clone();
        if overlay.loading {
            return Some(loading_scene(family, overlay.theme, font_size, measure));
        }

        let theme = overlay.theme;
        let row_height = overlay.effective_row_height();
        let list_width = overlay.effective_list_width();
        let max_list_height = overlay.effective_max_list_height();
        // Without rows the parser's argument uses the normal description line; a
        // separate popout only exists beside rows.
        let popout = overlay.description_popout && count > 0;
        let selected = overlay.selected_item();
        let args_hint = selected.map_or("", |item| item.args_hint.as_str());
        let description = selected_item_description(selected);
        let (_, height) = overlay_content_size_with_context(
            count,
            row_height,
            font_size,
            list_width,
            max_list_height,
            popout,
            overlay.show_dev_banner,
            false,
            overlay.current_arg_rows(),
            args_hint,
        );
        let banner = if overlay.show_dev_banner {
            DEV_BANNER_HEIGHT
        } else {
            0.0
        };
        let pad = layout_pad(font_size);
        let top = pad + if overlay.is_above_cursor { banner } else { 0.0 };
        let bottom = height - pad - if overlay.is_above_cursor { 0.0 } else { banner };

        let visible_rows = suggestion_visible_rows(count, row_height, max_list_height, popout, false);
        let list_height = visible_rows as f32 * row_height;
        let footer_height = if count == 0 {
            overlay.current_arg_rows() as f32 * row_height
        } else {
            suggestion_footer_height(count, row_height, popout, false)
        };
        let column_height = list_height + footer_height;
        let column_x =
            pad + if popout && overlay.description_on_left {
                POPOUT_WIDTH + layout_gap(font_size)
            } else {
                0.0
            } + if overlay.shaking { 3.0 } else { 0.0 };
        let column_y = if overlay.is_above_cursor {
            bottom - column_height
        } else {
            top
        };
        let column = Rect::new(column_x, column_y, list_width, column_height);
        let list = Rect::new(column.x, column.y, column.width, list_height);
        let footer = Rect::new(column.x, list.bottom(), column.width, footer_height);

        let description_key = (overlay.selected, overlay.suggestions_revision, description.clone());
        if self.description_key.as_ref() != Some(&description_key) {
            self.description_key = Some(description_key);
            self.footer_offset = 0.0;
            self.popout_offset = 0.0;
        }

        let mut scene = Scene {
            family,
            revision: overlay.icon_request_revision(),
            list,
            footer,
            ..Scene::default()
        };
        let mut card = Card {
            rect: column,
            radius: card_radius(font_size),
            color: Some(Color::rgb(theme.background)),
            shadow: true,
            items: Vec::new(),
        };
        if count > 0 {
            self.bring_selection_into_view(overlay, row_height, visible_rows);
            self.add_rows(overlay, measure, &mut scene, &mut card.items, row_height);
        }
        if count == 0 {
            add_argument(overlay, measure, &scene.family, &mut card.items, footer, row_height);
        } else if !popout {
            self.add_footer(overlay, measure, &scene.family, &description, &mut card.items, footer);
        }
        scene.cards.push(card);

        if popout {
            let x = if overlay.description_on_left {
                pad
            } else {
                column.right() + layout_gap(font_size)
            };
            let frame = Popout {
                x,
                top,
                bottom,
                above: overlay.is_above_cursor,
            };
            self.add_popout(overlay, measure, &mut scene, &description, args_hint, &frame);
        }
        if overlay.show_dev_banner {
            let y = if overlay.is_above_cursor { 0.0 } else { height - banner };
            add_dev_banner(&mut scene, font_size, list_width, y);
        }
        Some(scene)
    }

    /// The rows on show, when they are not the ones last reported.
    pub(crate) fn newly_visible(&mut self, scene: &Scene) -> Option<Range<usize>> {
        if scene.visible.is_empty() {
            return None;
        }
        let next = (scene.revision, scene.visible.clone());
        if self.reported.as_ref() == Some(&next) {
            return None;
        }
        self.reported = Some(next);
        Some(scene.visible.clone())
    }

    /// Moves what is under `point` by a wheel's delta. A mostly horizontal
    /// gesture over a title never also moves the list.
    pub(crate) fn scroll(
        &mut self,
        scene: &Scene,
        overlay: &OverlayState,
        point: (f32, f32),
        (dx, dy): (f32, f32),
    ) -> Scrolled {
        if !dx.is_finite() || !dy.is_finite() {
            return Scrolled::Nothing;
        }
        let horizontal = dx.abs() > dy.abs();
        if scene.popout.contains(point) {
            return moved(shift(&mut self.popout_offset, dy, self.popout_limit));
        }
        if scene.footer.contains(point) {
            return moved(shift(&mut self.footer_offset, dx, self.footer_limit));
        }
        let Some(row) = scene.row_at(point) else {
            return Scrolled::Nothing;
        };
        let limit = self.title_limits.get(&row).copied().unwrap_or(0.0);
        if horizontal && limit > 0.0 {
            if self.title_offsets.0 != overlay.suggestions_revision {
                self.title_offsets = (overlay.suggestions_revision, HashMap::new());
            }
            let mut offset = self.title_offsets.1.get(&row).copied().unwrap_or(0.0);
            if !shift(&mut offset, dx, limit) {
                return Scrolled::Nothing;
            }
            self.title_offsets.1.insert(row, offset);
            return Scrolled::Moved;
        }
        if horizontal {
            return Scrolled::Nothing;
        }
        let content = overlay.items.len() as f32 * overlay.effective_row_height();
        moved(shift(&mut self.list_offset, dy, content - scene.list.height))
    }

    fn bring_selection_into_view(&mut self, overlay: &OverlayState, row_height: f32, visible_rows: usize) {
        let count = overlay.items.len();
        let viewport = visible_rows as f32 * row_height;
        let snapshot = (overlay.selected, count, visible_rows, overlay.suggestions_revision);
        if self.scrolled_for != Some(snapshot) {
            self.scrolled_for = Some(snapshot);
            let (first, last) = visible_range_for_scroll(-self.list_offset, row_height, visible_rows, count);
            match smart_scroll_strategy(overlay.selected, first, last) {
                Some(ScrollStrategy::Top) => self.list_offset = overlay.selected as f32 * row_height,
                Some(ScrollStrategy::Bottom) => {
                    self.list_offset = (overlay.selected + 1) as f32 * row_height - viewport;
                },
                None => {},
            }
        }
        let limit = (count as f32 * row_height - viewport).max(0.0);
        self.list_offset = self.list_offset.clamp(0.0, limit);
    }

    fn add_rows(
        &mut self,
        overlay: &OverlayState,
        measure: &dyn Measure,
        scene: &mut Scene,
        items: &mut Vec<Item>,
        row_height: f32,
    ) {
        let count = overlay.items.len();
        if row_height <= 0.0 {
            return;
        }
        let first = (self.list_offset / row_height).floor() as usize;
        let last = ((self.list_offset + scene.list.height) / row_height).ceil() as usize;
        scene.visible = first.min(count)..last.min(count);

        let font_size = overlay.effective_font_size();
        let typed = unquote_shell_token(&overlay.search_term);
        let common_prefix = self.common_prefix(overlay, &typed);
        let key = (
            overlay.icon_request_revision(),
            font_size.to_bits(),
            scene.family.clone(),
            typed.clone(),
        );
        if self.widths.key.as_ref() != Some(&key) {
            self.widths = Widths {
                key: Some(key),
                rows: HashMap::new(),
            };
        }
        self.title_limits.clear();

        for index in scene.visible.clone() {
            let item = &overlay.items[index];
            let rect = Rect::new(
                scene.list.x,
                scene.list.y + index as f32 * row_height - self.list_offset,
                scene.list.width,
                row_height,
            );
            scene.rows.push((index, rect));
            // A row the wheel left part way out of the list must not reach the
            // footer under it.
            let shown = rect.intersection(&scene.list);
            let selected = index == overlay.selected;
            let colors = RowColors::new(overlay.theme, selected);
            if let Some(color) = colors.background {
                items.push(Item::Fill {
                    rect: shown,
                    color,
                    radius: 0.0,
                });
            }

            let icon_size = icon_size_for_row(row_height);
            let icon = Rect::new(
                rect.x + row_pad_left(font_size),
                rect.middle() - icon_size / 2.0,
                icon_size,
                icon_size,
            );
            items.push(Item::Icon {
                rect: icon,
                clip: shown,
                icon: Icon::for_row(&item.kind, item.icon_png.as_ref(), item.icon_identifier.as_deref()),
            });

            let (text, marks) = title(item, overlay, &typed, &common_prefix, &colors);
            let style = Style::plain(font_size);
            let (name_width, hint_width) = *self.widths.rows.entry(index).or_insert_with(|| {
                let width = |text: &str| {
                    if text.is_empty() {
                        0.0
                    } else {
                        measure.line_width(&scene.family, style, text)
                    }
                };
                (width(&text), width(&item.args_hint))
            });
            let clip = Rect::new(
                icon.right() + TITLE_GAP,
                shown.y,
                (rect.right() - icon.right() - TITLE_GAP).max(1.0),
                shown.height,
            );
            let has_hint = !item.args_hint.is_empty();
            let content = name_width + if has_hint { TITLE_GAP + hint_width } else { 0.0 };
            if content > clip.width {
                self.title_limits.insert(index, content - clip.width);
            }
            let scrolled = (self.title_offsets.0 == overlay.suggestions_revision)
                .then(|| self.title_offsets.1.get(&index).copied())
                .flatten();
            let x = clip.x - scrolled.unwrap_or(0.0);
            let extra = name_width - clip.width;
            // A title the user scrolled, or one its arguments follow, is whole:
            // both are read by scrolling.
            let whole = has_hint || scrolled.is_some();
            let slides = selected && overlay.title_overflow == TitleOverflow::Scroll && extra > MARQUEE_THRESHOLD;
            items.push(Item::Line(Line {
                text,
                marks,
                style,
                color: colors.text,
                x,
                middle: rect.middle(),
                clip,
                truncate: (!whole && !slides && extra > 0.0).then_some(clip.width),
                marquee: (!whole && slides).then_some(Marquee {
                    key: (overlay.suggestions_revision, index),
                    extra,
                }),
            }));
            if has_hint {
                items.push(Item::Line(Line {
                    text: single_line(&item.args_hint),
                    marks: Vec::new(),
                    style,
                    color: colors.text.with_alpha(0.55),
                    x: x + name_width + TITLE_GAP,
                    middle: rect.middle(),
                    clip,
                    truncate: None,
                    marquee: None,
                }));
            }
        }
    }

    fn common_prefix(&mut self, overlay: &OverlayState, typed: &str) -> String {
        let revision = overlay.icon_request_revision();
        let (kind, is_dotdot) = overlay.items.get(overlay.selected).map_or(("", false), |item| {
            let kind = if item.kind == "auto-execute" {
                item.original_type.as_deref().unwrap_or_default()
            } else {
                item.kind.as_str()
            };
            let is_dotdot =
                item.name == "../" || (item.kind == "auto-execute" && kind == "folder" && item.name == "..");
            (kind, is_dotdot)
        });
        if let Some(cached) = &self.common_prefix
            && cached.revision == revision
            && cached.kind == kind
            && cached.is_dotdot == is_dotdot
            && cached.term == overlay.search_term
        {
            return cached.prefix.clone();
        }
        let prefix = common_prefix_for(overlay.selected, &overlay.items, typed);
        self.common_prefix = Some(CommonPrefixCache {
            revision,
            kind: kind.to_owned(),
            is_dotdot,
            term: overlay.search_term.clone(),
            prefix: prefix.clone(),
        });
        prefix
    }

    /// The description under the rows, or what the parser expects next.
    fn add_footer(
        &mut self,
        overlay: &OverlayState,
        measure: &dyn Measure,
        family: &str,
        description: &str,
        items: &mut Vec<Item>,
        rect: Rect,
    ) {
        let theme = overlay.theme;
        items.push(Item::Fill {
            rect: Rect::new(rect.x, rect.y, rect.width, 1.0),
            color: Color::rgb(theme.border),
            radius: 0.0,
        });
        let middle = rect.middle() + 0.5;
        let style = Style::description(overlay, overlay.effective_font_size());
        let left = rect.x + TITLE_GAP;
        let mut right = rect.right() - TITLE_GAP;
        if !overlay.always_show_description {
            let chip = hint_chip(overlay, rect.height, theme);
            let width = measure.line_width(family, chip.style, &chip.text);
            right -= width + 8.0;
            items.push(Item::Line(Line {
                x: right + 4.0,
                middle,
                clip: rect,
                ..chip
            }));
        }

        let name = overlay.current_arg_name.trim();
        let argument = overlay.current_arg_description.trim();
        let parts: Vec<(String, Style)> = if !description.is_empty() {
            vec![(single_line(description), style)]
        } else if name.is_empty() && argument.is_empty() {
            vec![("No description".into(), style)]
        } else {
            let mut parts = Vec::new();
            if !name.is_empty() {
                parts.push((single_line(name), style.bold()));
            }
            if !argument.is_empty() {
                let joint = if name.is_empty() { "" } else { ": " };
                parts.push((format!("{joint}{}", single_line(argument)), style));
            }
            parts
        };
        let empty = description.is_empty() && name.is_empty() && argument.is_empty();
        let clip = Rect::new(left, rect.y, (right - left).max(0.0), rect.height);
        let widths: Vec<f32> = parts
            .iter()
            .map(|(text, style)| measure.line_width(family, *style, text))
            .collect();
        self.footer_limit = (widths.iter().sum::<f32>() - clip.width).max(0.0);
        self.footer_offset = self.footer_offset.clamp(0.0, self.footer_limit);
        let mut x = clip.x - self.footer_offset;
        for ((text, style), width) in parts.into_iter().zip(widths) {
            items.push(Item::Line(Line {
                text,
                marks: Vec::new(),
                style,
                color: Color::rgb(if empty { EMPTY_TEXT } else { theme.muted }),
                x,
                middle,
                clip,
                truncate: None,
                marquee: None,
            }));
            x += width;
        }
    }

    /// The selected row's description beside the list. It says nothing about the
    /// parser's argument, which the WebView's did not either.
    fn add_popout(
        &mut self,
        overlay: &OverlayState,
        measure: &dyn Measure,
        scene: &mut Scene,
        description: &str,
        args_hint: &str,
        frame: &Popout,
    ) {
        const TOP: f32 = 2.0;
        const BOTTOM: f32 = 4.0;
        const GAP: f32 = 4.0;

        let theme = overlay.theme;
        let style = Style::description(overlay, overlay.effective_font_size());
        let empty = description.is_empty();
        let color = Color::rgb(if empty { EMPTY_TEXT } else { theme.muted });
        let width = POPOUT_WIDTH - 10.0;
        let mut texts = vec![if empty { "No description" } else { description }];
        if !args_hint.trim().is_empty() {
            texts.push(args_hint);
        }
        let heights: Vec<f32> = texts
            .iter()
            .map(|text| measure.paragraph_height(&scene.family, style, text, width))
            .collect();
        let content = heights.iter().sum::<f32>() + GAP * (heights.len() - 1) as f32;

        let chip = (!overlay.always_show_description).then(|| hint_chip(overlay, 24.0, theme));
        let chip_height = chip.as_ref().map_or(0.0, |chip| chip.style.line_height());
        let around = TOP + BOTTOM + if chip.is_some() { GAP + chip_height } else { 0.0 };
        // The window already has room for a few lines of arguments.
        let height = (content + around).min(frame.bottom - frame.top);
        let y = if frame.above { frame.bottom - height } else { frame.top };
        let rect = Rect::new(frame.x, y, POPOUT_WIDTH, height);
        let clip = Rect::new(rect.x + 6.0, rect.y + TOP, width, (height - around).max(0.0));
        self.popout_limit = (content - clip.height).max(0.0);
        self.popout_offset = self.popout_offset.clamp(0.0, self.popout_limit);

        let mut items = Vec::new();
        let mut y = clip.y - self.popout_offset;
        for (text, height) in texts.into_iter().zip(heights) {
            items.push(Item::Paragraph {
                text: text.to_owned(),
                style,
                color,
                rect: Rect::new(clip.x, y, width, height),
                clip,
            });
            y += height + GAP;
        }
        if let Some(chip) = chip {
            let text_width = measure.line_width(&scene.family, chip.style, &chip.text);
            let area = Rect::new(
                rect.right() - GAP - text_width - 8.0,
                rect.bottom() - BOTTOM - chip_height,
                text_width + 8.0,
                chip_height,
            );
            items.push(Item::Fill {
                rect: area,
                color: Color::rgb(theme.border),
                radius: 0.0,
            });
            items.push(Item::Line(Line {
                x: area.x + 4.0,
                middle: area.middle(),
                clip: area,
                ..chip
            }));
        }
        scene.popout = rect;
        scene.cards.push(Card {
            rect,
            radius: POPOUT_RADIUS,
            color: Some(Color::rgb(theme.background)),
            shadow: true,
            items,
        });
    }
}

struct Popout {
    x: f32,
    top: f32,
    bottom: f32,
    above: bool,
}

/// Moves `offset` against the wheel, within `0..=limit`. False if it is at the
/// end already.
fn shift(offset: &mut f32, delta: f32, limit: f32) -> bool {
    let next = (*offset - delta).clamp(0.0, limit.max(0.0));
    let changed = (next - *offset).abs() > f32::EPSILON;
    *offset = next;
    changed
}

fn moved(changed: bool) -> Scrolled {
    if changed { Scrolled::Moved } else { Scrolled::Nothing }
}

/// Line breaks would start a second line in a place that has one. The text keeps
/// its length, so that positions in it stay right.
fn single_line(text: &str) -> String {
    text.replace(['\n', '\r', '\t'], " ")
}

struct RowColors {
    background: Option<Color>,
    text: Color,
    match_text: Color,
    match_background: Color,
}

impl RowColors {
    fn new(theme: OverlayTheme, selected: bool) -> Self {
        let brightness = if selected { 0.95 } else { 1.0 };
        let pick = |selected_color, color| Color::rgb(if selected { selected_color } else { color });
        let text = pick(theme.selected_text, theme.text).brightness(brightness);
        Self {
            background: selected.then(|| Color::rgb(theme.selected).brightness(brightness)),
            text,
            match_text: text.brightness(0.95 * 1.25),
            match_background: pick(theme.selected_match_bg, theme.match_bg)
                .brightness(brightness * 0.95)
                .with_alpha(0.8),
        }
    }
}

fn title(
    item: &SuggestionItem,
    overlay: &OverlayState,
    typed: &str,
    common_prefix: &str,
    colors: &RowColors,
) -> (String, Vec<Mark>) {
    let search = item.query_term.as_deref().unwrap_or(&overlay.match_term);
    let highlight = if matches!(item.kind.as_str(), "file" | "folder") {
        strip_typed_directory_prefix(search, typed)
    } else {
        search
    };
    let text = visible_suggestion_title(item, typed);
    let marks = name_marks(text, highlight, overlay.effective_fuzzy_search, common_prefix)
        .into_iter()
        .map(|(range, kind)| match kind {
            MarkKind::Match => Mark {
                range,
                color: colors.match_text,
                background: Some(colors.match_background),
                underline: false,
            },
            MarkKind::Prefix => Mark {
                range,
                color: colors.text,
                background: None,
                underline: true,
            },
        })
        .collect();
    (single_line(text), marks)
}

fn hint_chip(overlay: &OverlayState, height: f32, theme: OverlayTheme) -> Line {
    let hint = overlay.description_hint.trim();
    Line {
        text: if hint.is_empty() { "⌃k" } else { hint }.to_owned(),
        marks: Vec::new(),
        style: Style::description(overlay, (height * 0.5).max(9.0)),
        color: Color::rgb(theme.muted),
        x: 0.0,
        middle: 0.0,
        clip: Rect::default(),
        truncate: None,
        marquee: None,
    }
}

/// The marker that stands in for the whole card. It does not move: a completion
/// that never arrives must not keep the app redrawing.
fn loading_scene(family: String, theme: OverlayTheme, font_size: f32, measure: &dyn Measure) -> Scene {
    let rect = Rect::new(0.0, 0.0, 40.0, 24.0);
    let style = Style::plain(font_size);
    let width = measure.line_width(&family, style, LOADING_DOTS);
    Scene {
        family,
        cards: vec![Card {
            rect,
            radius: 0.0,
            color: None,
            shadow: false,
            items: vec![Item::Line(Line {
                text: LOADING_DOTS.into(),
                marks: Vec::new(),
                style,
                color: Color::rgb(theme.selected_text),
                x: (rect.width - width) / 2.0,
                middle: rect.middle(),
                clip: rect,
                truncate: None,
                marquee: None,
            })],
        }],
        ..Scene::default()
    }
}

/// What the parser expects, when no row answers to it.
fn add_argument(
    overlay: &OverlayState,
    measure: &dyn Measure,
    family: &str,
    items: &mut Vec<Item>,
    rect: Rect,
    row_height: f32,
) {
    let name = overlay.current_arg_name.trim();
    let description = overlay.current_arg_description.trim();
    let style = Style::description(overlay, overlay.effective_font_size());
    let mut lines = Vec::new();
    if !name.is_empty() {
        let joint = if description.is_empty() { "" } else { ": " };
        lines.push((format!("{}{joint}", single_line(name)), style.bold()));
    }
    if !description.is_empty() {
        lines.push((single_line(description), style));
    }
    let clip = Rect::new(rect.x + 8.0, rect.y, (rect.width - 16.0).max(0.0), rect.height);
    for (index, (text, style)) in lines.into_iter().enumerate() {
        let width = measure.line_width(family, style, &text);
        items.push(Item::Line(Line {
            text,
            marks: Vec::new(),
            style,
            color: Color::rgb(overlay.theme.muted),
            x: clip.x,
            middle: rect.y + (index as f32 + 0.5) * row_height,
            clip,
            truncate: (width > clip.width).then_some(clip.width),
            marquee: None,
        }));
    }
}

fn add_dev_banner(scene: &mut Scene, font_size: f32, list_width: f32, y: f32) {
    let rect = Rect::new(4.0, y + 4.0, (list_width - 20.0).max(120.0), DEV_BANNER_HEIGHT - 8.0);
    let mut items = Vec::new();
    let mut y = rect.y + 8.0;
    let lines = [
        ("Developer mode enabled!", Style::plain(font_size).bold(), 0.0),
        ("Loading specs from disk. Disable with either", Style::plain(11.0), 0.0),
        ("• Ctrl + C in the dev mode process", Style::plain(10.0), 8.0),
        ("• Click to disable", Style::plain(10.0), 8.0),
    ];
    let last = lines.len() - 1;
    for (index, (text, style, indent)) in lines.into_iter().enumerate() {
        let height = style.size * 1.3;
        let line = Rect::new(rect.x + 10.0 + indent, y, rect.width - 20.0 - indent, height);
        let marks = if index == last {
            scene.disable_dev_mode = Some(line);
            vec![Mark {
                range: 0..text.len(),
                color: Color::rgb(0),
                background: None,
                underline: true,
            }]
        } else {
            Vec::new()
        };
        items.push(Item::Line(Line {
            text: text.to_owned(),
            marks,
            style,
            color: Color::rgb(0),
            x: line.x,
            middle: line.middle(),
            clip: rect,
            truncate: None,
            marquee: None,
        }));
        y += height + 2.0;
    }
    scene.cards.push(Card {
        rect,
        radius: 4.0,
        color: Some(Color::rgb(0xf59e0b)),
        shadow: false,
        items,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character as wide as Monaco's, 0.6 of the size.
    struct Monospaced;

    impl Measure for Monospaced {
        fn line_width(&self, _: &str, style: Style, text: &str) -> f32 {
            text.chars().count() as f32 * style.size * 0.6
        }

        fn paragraph_height(&self, family: &str, style: Style, text: &str, width: f32) -> f32 {
            (self.line_width(family, style, text) / width).ceil().max(1.0) * style.line_height()
        }
    }

    fn rows(names: impl IntoIterator<Item = String>) -> OverlayState {
        let mut overlay = OverlayState::new();
        let items = names
            .into_iter()
            .map(|name| SuggestionItem {
                name,
                kind: "subcommand".into(),
                ..SuggestionItem::default()
            })
            .collect();
        overlay.set_suggestions(items, String::new());
        overlay
    }

    fn numbered(count: usize) -> OverlayState {
        rows((0..count).map(|index| format!("row-{index}")))
    }

    fn title_line(scene: &Scene, row: usize) -> Line {
        let middle = scene.rows.iter().find(|(index, _)| *index == row).unwrap().1.middle();
        scene
            .lines()
            .find(|line| (line.middle - middle).abs() < 0.01)
            .unwrap()
            .clone()
    }

    #[test]
    fn everything_fits_the_window_the_controller_asks_for() {
        for (count, popout, above, on_left, banner) in [
            (1, false, false, false, false),
            (40, false, true, false, false),
            (3, true, false, false, false),
            (40, true, true, true, false),
            (5, true, true, false, true),
            (5, false, false, false, true),
        ] {
            let mut overlay = numbered(count);
            overlay.items[0].description = "A long description ".repeat(40);
            overlay.description_popout = popout;
            overlay.description_on_left = on_left;
            overlay.is_above_cursor = above;
            overlay.show_dev_banner = banner;
            let (width, height) = overlay_content_size_with_context(
                count,
                overlay.effective_row_height(),
                overlay.effective_font_size(),
                overlay.effective_list_width(),
                overlay.effective_max_list_height(),
                popout,
                banner,
                false,
                0,
                "",
            );
            let scene = View::default().lay_out(&overlay, &Monospaced).unwrap();
            assert_eq!(scene.cards.len(), 1 + usize::from(popout) + usize::from(banner));
            for card in &scene.cards {
                assert!(
                    card.rect.x >= 0.0 && card.rect.right() <= width + 0.01,
                    "{:?}",
                    card.rect
                );
                assert!(
                    card.rect.y >= 0.0 && card.rect.bottom() <= height + 0.01,
                    "{:?}",
                    card.rect
                );
            }
            for (index, card) in scene.cards.iter().enumerate() {
                for other in &scene.cards[index + 1..] {
                    assert!(!card.rect.intersects(&other.rect));
                }
            }
        }
    }

    #[test]
    fn the_rows_and_the_footer_fill_the_card() {
        let scene = View::default().lay_out(&numbered(40), &Monospaced).unwrap();
        let card = scene.cards[0].rect;
        assert_eq!(scene.visible, 0..6);
        assert_eq!(scene.rows[0].1.y, card.y);
        assert!((scene.rows[5].1.bottom() - scene.footer.y).abs() < 0.01);
        assert!((scene.footer.bottom() - card.bottom()).abs() < 0.01);
    }

    #[test]
    fn the_selection_is_brought_into_view_but_the_wheel_is_left_alone() {
        let mut view = View::default();
        let mut overlay = numbered(40);
        let scene = view.lay_out(&overlay, &Monospaced).unwrap();
        assert_eq!(view.newly_visible(&scene), Some(0..6));
        assert_eq!(view.newly_visible(&scene), None, "a redraw reports nothing");

        overlay.selected = 20;
        let scene = view.lay_out(&overlay, &Monospaced).unwrap();
        assert_eq!(view.newly_visible(&scene), Some(15..21), "nearest edge");

        let point = (scene.list.x + 5.0, scene.list.y + 5.0);
        assert_eq!(view.scroll(&scene, &overlay, point, (0.0, 100.0)), Scrolled::Moved);
        let scene = view.lay_out(&overlay, &Monospaced).unwrap();
        assert_eq!(scene.visible, 10..16, "the selection may leave the view");

        assert_eq!(view.scroll(&scene, &overlay, point, (0.0, 10_000.0)), Scrolled::Moved);
        assert_eq!(view.lay_out(&overlay, &Monospaced).unwrap().visible, 0..6);
        assert_eq!(view.scroll(&scene, &overlay, point, (0.0, 10.0)), Scrolled::Nothing);
    }

    #[test]
    fn a_row_scrolled_part_way_out_stays_inside_the_list() {
        let mut view = View::default();
        let mut overlay = numbered(40);
        overlay.selected = 20;
        let scene = view.lay_out(&overlay, &Monospaced).unwrap();
        // Half a row back, so that one row is cut at the top and one at the
        // bottom, above the footer.
        let point = (scene.list.x + 5.0, scene.list.y + 5.0);
        let half = overlay.effective_row_height() / 2.0;
        assert_eq!(view.scroll(&scene, &overlay, point, (0.0, half)), Scrolled::Moved);
        let scene = view.lay_out(&overlay, &Monospaced).unwrap();
        let list = scene.list;
        assert!(scene.rows.iter().any(|(_, row)| row.bottom() > list.bottom() + 1.0));
        assert!(scene.rows.iter().any(|(_, row)| row.y < list.y - 1.0));
        let inside =
            |rect: &Rect| rect.height == 0.0 || (rect.y >= list.y - 0.01 && rect.bottom() <= list.bottom() + 0.01);
        let mut checked = 0;
        for item in &scene.cards[0].items {
            let reach = match item {
                // The footer's own pieces stand below the list.
                Item::Fill { rect, .. } if rect.y >= scene.footer.y - 0.01 => continue,
                Item::Fill { rect, .. } => *rect,
                Item::Icon { clip, .. } => *clip,
                Item::Line(line) if line.clip.y >= scene.footer.y - 0.01 => continue,
                Item::Line(line) => line.clip,
                Item::Paragraph { .. } => continue,
            };
            assert!(inside(&reach), "{reach:?} leaves {list:?}");
            checked += 1;
        }
        assert!(checked >= scene.rows.len() * 2, "{checked}");
    }

    #[test]
    fn a_click_finds_the_row_under_it() {
        let scene = View::default().lay_out(&numbered(40), &Monospaced).unwrap();
        let (_, third) = scene.rows[2];
        assert_eq!(scene.row_at((third.x + 1.0, third.middle())), Some(2));
        assert_eq!(scene.row_at((third.x + 1.0, scene.footer.middle())), None);
        assert_eq!(scene.row_at((0.0, 0.0)), None);
    }

    #[test]
    fn a_long_title_slides_when_selected_and_is_cut_short_otherwise() {
        let long = "a-very-long-branch-name-that-cannot-possibly-fit-in-the-row";
        let mut overlay = rows([long.to_owned(), format!("{long}-2")]);
        let mut view = View::default();
        let scene = view.lay_out(&overlay, &Monospaced).unwrap();
        assert!(title_line(&scene, 0).marquee.is_some());
        let other = title_line(&scene, 1);
        assert!(other.marquee.is_none() && other.truncate.is_some());

        overlay.title_overflow = TitleOverflow::Ellipsis;
        let scene = view.lay_out(&overlay, &Monospaced).unwrap();
        assert!(title_line(&scene, 0).marquee.is_none());
        assert!(title_line(&scene, 0).truncate.is_some());
    }

    #[test]
    fn a_sideways_wheel_reads_a_title_to_its_end_and_no_further() {
        let mut overlay = rows(["cmd".to_owned(), "other".to_owned()]);
        overlay.items[0].args_hint = "<a-long-argument-whose-tail-must-remain-readable-too>".into();
        let mut view = View::default();
        let scene = view.lay_out(&overlay, &Monospaced).unwrap();
        let start = title_line(&scene, 0).x;
        let point = (scene.rows[0].1.right() - 20.0, scene.rows[0].1.middle());

        assert_eq!(view.scroll(&scene, &overlay, point, (40.0, 0.0)), Scrolled::Nothing);
        assert_eq!(view.scroll(&scene, &overlay, point, (-40.0, -5.0)), Scrolled::Moved);
        let scene = view.lay_out(&overlay, &Monospaced).unwrap();
        assert!((title_line(&scene, 0).x - (start - 40.0)).abs() < 0.01);
        assert_eq!(scene.visible, 0..2, "the list did not move with it");

        assert_eq!(view.scroll(&scene, &overlay, point, (-10_000.0, 0.0)), Scrolled::Moved);
        let scene = view.lay_out(&overlay, &Monospaced).unwrap();
        let hint = scene
            .lines()
            .find(|line| line.text.starts_with("<a-long"))
            .expect("the arguments follow the name");
        let end = hint.x + Monospaced.line_width("", hint.style, &hint.text);
        assert!((end - hint.clip.right()).abs() < 0.01);
        assert_eq!(view.scroll(&scene, &overlay, point, (-40.0, 0.0)), Scrolled::Nothing);

        // Rows that replace these start from their beginning.
        overlay.set_suggestions(vec![overlay.items[0].clone()], "c".into());
        let scene = view.lay_out(&overlay, &Monospaced).unwrap();
        assert!((title_line(&scene, 0).x - start).abs() < 0.01);
    }

    #[test]
    fn a_match_is_marked_on_the_visible_tail_of_a_path() {
        let mut overlay = OverlayState::new();
        overlay.set_suggestions(
            vec![SuggestionItem {
                name: "src/main.rs".into(),
                kind: "file".into(),
                ..SuggestionItem::default()
            }],
            "src/m".into(),
        );
        overlay.effective_fuzzy_search = false;
        let scene = View::default().lay_out(&overlay, &Monospaced).unwrap();
        let line = title_line(&scene, 0);
        assert_eq!(line.text, "main.rs");
        assert_eq!(line.marks[0].range, 0..1);
        assert!(line.marks[0].background.is_some());
    }

    #[test]
    fn loading_replaces_the_card_and_hidden_shows_nothing() {
        let mut overlay = numbered(3);
        overlay.loading = true;
        let scene = View::default().lay_out(&overlay, &Monospaced).unwrap();
        assert!(scene.rows.is_empty());
        assert_eq!(scene.lines().next().unwrap().text, LOADING_DOTS);
        overlay.hide();
        assert!(View::default().lay_out(&overlay, &Monospaced).is_none());
    }

    #[test]
    fn the_footer_names_the_argument_when_the_row_says_nothing() {
        let mut overlay = numbered(1);
        overlay.set_current_arg("branch", "The branch\nto use");
        let scene = View::default().lay_out(&overlay, &Monospaced).unwrap();
        let texts: Vec<_> = scene.lines().map(|line| line.text.as_str()).collect();
        assert!(
            texts.contains(&"branch") && texts.contains(&": The branch to use"),
            "{texts:?}"
        );
        assert!(!texts.contains(&"No description"));
    }

    #[test]
    fn only_descriptions_use_the_system_font_until_a_family_is_chosen() {
        let mut overlay = numbered(1);
        overlay.items[0].description = "What it does".into();
        for chosen in [false, true] {
            overlay.custom_font_family = chosen;
            let scene = View::default().lay_out(&overlay, &Monospaced).unwrap();
            let system = |text: &str| scene.lines().find(|line| line.text == text).unwrap().style.system;
            assert!(!system("row-0"));
            assert_eq!(system("What it does"), !chosen);
        }
    }

    #[test]
    fn a_long_description_scrolls_beside_the_list() {
        let mut overlay = numbered(6);
        overlay.items[0].description = "word ".repeat(200);
        overlay.description_popout = true;
        let mut view = View::default();
        let scene = view.lay_out(&overlay, &Monospaced).unwrap();
        let point = (scene.popout.x + 20.0, scene.popout.y + 20.0);
        assert_eq!(view.scroll(&scene, &overlay, point, (0.0, -30.0)), Scrolled::Moved);
        overlay.move_selection(1);
        let next = view.lay_out(&overlay, &Monospaced).unwrap();
        assert!(next.popout.height < scene.popout.height, "as tall as its text");
        assert_eq!(view.popout_offset, 0.0, "another row starts at the top");
    }
}
