//! Puts a [`Scene`] on the window with AppKit and Core Text.

#![allow(unexpected_cfgs, non_upper_case_globals)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use cocoa::base::{NO, YES, id, nil};
use cocoa::foundation::{NSPoint, NSRange, NSRect, NSSize, NSString};
use objc::rc::StrongPtr;
use objc::{class, msg_send, sel, sel_impl};

use crate::icons::{Icon, RowImage, named_bytes};
use crate::list::{CARD_SHADOW_BLUR, marquee_duration, marquee_offset, marquee_rest};
use crate::scene::{Card, Color, Item, Line, Measure, Rect, Scene, Style};

const NS_COMPOSITING_OPERATION_SOURCE_OVER: usize = 2;
const NS_IMAGE_INTERPOLATION_HIGH: usize = 3;
const NS_STRING_DRAWING_USES_LINE_FRAGMENT_ORIGIN: isize = 1;
const NS_ITALIC_FONT_MASK: usize = 1 << 0;
const NS_BOLD_FONT_MASK: usize = 1 << 1;
const NS_FONT_DESCRIPTOR_TRAIT_ITALIC: u32 = 1 << 0;
const NS_FONT_DESCRIPTOR_TRAIT_BOLD: u32 = 1 << 1;
/// Every size step of the popup asks for fonts of its own.
const MAX_FONTS: usize = 32;
const NS_REGULAR_WEIGHT: isize = 5;
const NS_LINE_CAP_ROUND: usize = 1;
const CT_LINE_TRUNCATION_END: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct AffineTransform {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    tx: f64,
    ty: f64,
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontAttributeName: id;
    static kCTForegroundColorAttributeName: id;

    fn CTLineCreateWithAttributedString(string: id) -> id;
    fn CTLineCreateTruncatedLine(line: id, width: f64, truncation: u32, token: id) -> id;
    fn CTLineGetTypographicBounds(line: id, ascent: *mut f64, descent: *mut f64, leading: *mut f64) -> f64;
    fn CTLineGetOffsetForStringIndex(line: id, index: isize, secondary: *mut f64) -> f64;
    fn CTLineDraw(line: id, context: *mut c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGContextSetTextMatrix(context: *mut c_void, transform: AffineTransform);
    fn CGContextSetTextPosition(context: *mut c_void, x: f64, y: f64);
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSFontAttributeName: id;
    static NSForegroundColorAttributeName: id;
    static NSParagraphStyleAttributeName: id;
}

/// The fonts and pictures of one window. They go when it does.
#[derive(Default)]
pub(crate) struct Resources {
    /// By family, so that looking one up copies no name.
    fonts: RefCell<HashMap<String, HashMap<FontKey, Font>>>,
    bundled: RefCell<HashMap<&'static str, StrongPtr>>,
    images: RefCell<HashMap<u64, StrongPtr>>,
    /// The title that slides. It is drawn sixty times a second; every other line
    /// is drawn once for each scene.
    sliding: RefCell<Option<SetLine>>,
}

/// Bits of the size, then bold, italic and the system's own.
type FontKey = (u32, bool, bool, bool);

#[derive(Clone)]
struct Font {
    object: StrongPtr,
    /// Both positive.
    ascent: f64,
    descent: f64,
}

/// A line ready to draw, whose positions count from its left edge.
#[derive(Clone)]
struct SetLine {
    drawn: StrongPtr,
    baseline: f64,
    /// From and to, for each of the line's marks.
    marks: Vec<(f32, f32)>,
}

impl Resources {
    fn font(&self, family: &str, style: Style) -> Font {
        let key = (style.size.to_bits(), style.bold, style.italic, style.system);
        let mut fonts = self.fonts.borrow_mut();
        if let Some(font) = fonts.get(family).and_then(|styles| styles.get(&key)) {
            return font.clone();
        }
        if fonts.values().map(HashMap::len).sum::<usize>() >= MAX_FONTS {
            fonts.clear();
        }
        let object = make_font(family, style);
        let (ascent, descent) = font_extent(&object);
        let font = Font {
            object,
            ascent,
            descent,
        };
        fonts.entry(family.to_owned()).or_default().insert(key, font.clone());
        font
    }

    fn bundled(&self, name: &'static str) -> Option<StrongPtr> {
        if let Some(image) = self.bundled.borrow().get(name) {
            return Some(image.clone());
        }
        let bytes = named_bytes(name)?;
        let image = unsafe {
            let data: id =
                msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<c_void>() length: bytes.len()];
            let image: id = msg_send![class!(NSImage), alloc];
            let image: id = msg_send![image, initWithData: data];
            if image == nil {
                return None;
            }
            StrongPtr::new(image)
        };
        self.bundled.borrow_mut().insert(name, image.clone());
        Some(image)
    }

    fn image(&self, image: &RowImage) -> Option<StrongPtr> {
        if let Some(made) = self.images.borrow().get(&image.id) {
            return Some(made.clone());
        }
        let made = make_image(image)?;
        self.images.borrow_mut().insert(image.id, made.clone());
        Some(made)
    }

    /// Lets go of what only an earlier scene needed.
    pub(crate) fn follow(&self, scene: &Scene) {
        self.sliding.borrow_mut().take();
        if self.images.borrow().is_empty() {
            return;
        }
        let shown: Vec<u64> = scene
            .cards
            .iter()
            .flat_map(|card| &card.items)
            .filter_map(|item| match item {
                Item::Icon {
                    icon: Icon::Image(image),
                    ..
                } => Some(image.id),
                _ => None,
            })
            .collect();
        self.images.borrow_mut().retain(|id, _| shown.contains(id));
    }
}

impl Measure for Resources {
    fn line_width(&self, family: &str, style: Style, text: &str) -> f32 {
        let font = self.font(family, style);
        width_of(&make_line(&attributed(text, &font, Color::rgb(0))))
    }

    fn paragraph_height(&self, family: &str, style: Style, text: &str, width: f32) -> f32 {
        let font = self.font(family, style);
        let spacing = line_spacing(&font, style);
        let text = paragraph(text, &font, Color::rgb(0), spacing);
        unsafe {
            let area = NSSize::new(f64::from(width), 100_000.0);
            let bounds: NSRect = msg_send![*text, boundingRectWithSize: area
                options: NS_STRING_DRAWING_USES_LINE_FRAGMENT_ORIGIN];
            bounds.size.height.ceil() as f32 + spacing
        }
    }
}

/// When the parts of the scene that move began to.
pub(crate) struct Clock {
    marquee: Cell<((u64, usize), Instant)>,
}

impl Default for Clock {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            marquee: Cell::new(((u64::MAX, 0), now)),
        }
    }
}

impl Clock {
    /// Anything that was not moving, or is another thing now, starts over.
    pub(crate) fn follow(&self, scene: &Scene) {
        if let Some((marquee, _)) = scene.marquee() {
            if self.marquee.get().0 != marquee.key {
                self.marquee.set((marquee.key, Instant::now()));
            }
        } else {
            self.marquee.set(((u64::MAX, 0), Instant::now()));
        }
    }

    pub(crate) fn marquee_offset(&self, extra: f32) -> f32 {
        marquee_offset(self.marquee_progress(extra), extra)
    }

    /// How long the title stays where it is now.
    pub(crate) fn marquee_rest(&self, extra: f32) -> Duration {
        marquee_rest(self.marquee_progress(extra), extra)
    }

    /// The share of a whole cycle that has passed.
    fn marquee_progress(&self, extra: f32) -> f32 {
        let cycle = marquee_duration(extra).as_secs_f32();
        let elapsed = self.marquee.get().1.elapsed().as_secs_f32();
        (elapsed % cycle) / cycle
    }
}

/// Draws the part of `scene` inside `dirty`. Has to be called with a flipped
/// graphics context current, as `drawRect:` is.
pub(crate) fn draw(scene: &Scene, resources: &Resources, clock: &Clock, dirty: Rect) {
    let brush = Brush {
        family: &scene.family,
        resources,
        clock,
        dirty,
    };
    for card in &scene.cards {
        if card.outline().intersects(&dirty) {
            brush.card(card);
        }
    }
}

struct Brush<'a> {
    family: &'a str,
    resources: &'a Resources,
    clock: &'a Clock,
    dirty: Rect,
}

impl Brush<'_> {
    fn card(&self, card: &Card) {
        if let Some(color) = card.color {
            saved(|| unsafe {
                if card.shadow {
                    let shadow: id = msg_send![class!(NSShadow), new];
                    let shadow = StrongPtr::new(shadow);
                    let _: () = msg_send![*shadow, setShadowBlurRadius: CARD_SHADOW_BLUR];
                    let _: () = msg_send![*shadow, setShadowColor: ns_color(Color::rgb(0x555555))];
                    let _: () = msg_send![*shadow, set];
                }
                fill(card.rect, card.radius, color);
            });
        }
        saved(|| unsafe {
            let path = rounded(card.rect, card.radius);
            let _: () = msg_send![path, addClip];
            for item in &card.items {
                self.item(item);
            }
        });
    }

    fn item(&self, item: &Item) {
        match item {
            Item::Fill { rect, color, radius } => {
                if rect.intersects(&self.dirty) {
                    fill(*rect, *radius, *color);
                }
            },
            Item::Line(line) => {
                if line.clip.intersects(&self.dirty) {
                    saved(|| {
                        clip(line.clip);
                        self.line(line);
                    });
                }
            },
            Item::Icon { rect, icon } => {
                if rect.intersects(&self.dirty) {
                    self.icon(icon, *rect);
                }
            },
            Item::Paragraph {
                text,
                style,
                color,
                rect,
                clip: area,
            } => {
                if area.intersects(&self.dirty) {
                    saved(|| {
                        clip(*area);
                        self.paragraph(text, *style, *color, *rect);
                    });
                }
            },
        }
    }

    fn line(&self, line: &Line) {
        let Some(marquee) = line.marquee else {
            return draw_set_line(line, &self.set_line(line), line.x);
        };
        let set = self
            .resources
            .sliding
            .borrow_mut()
            .get_or_insert_with(|| self.set_line(line))
            .clone();
        draw_set_line(line, &set, line.x - self.clock.marquee_offset(marquee.extra));
    }

    fn set_line(&self, line: &Line) -> SetLine {
        let font = self.resources.font(self.family, line.style);
        unsafe {
            let text = attributed(&line.text, &font, line.color);
            for mark in &line.marks {
                let start = utf16_len(&line.text[..mark.range.start]);
                let length = utf16_len(&line.text[mark.range.clone()]);
                let color: id = msg_send![ns_color(mark.color), CGColor];
                let _: () = msg_send![*text, addAttribute: kCTForegroundColorAttributeName
                    value: color
                    range: NSRange::new(start as u64, length as u64)];
            }
            let whole = make_line(&text);
            let drawn = line
                .truncate
                .and_then(|width| {
                    let ellipsis = make_line(&attributed("…", &font, line.color));
                    let cut = CTLineCreateTruncatedLine(*whole, f64::from(width), CT_LINE_TRUNCATION_END, *ellipsis);
                    (cut != nil).then(|| StrongPtr::new(cut))
                })
                .unwrap_or_else(|| whole.clone());
            // A line cut short keeps the places of what is left of it. A mark
            // ends where the ellipsis begins.
            let end_of_text = if line.truncate.is_some() && *drawn != *whole {
                width_of(&drawn) - width_of(&make_line(&attributed("…", &font, line.color)))
            } else {
                f32::INFINITY
            };
            let offset =
                |index: usize| CTLineGetOffsetForStringIndex(*whole, index as isize, std::ptr::null_mut()) as f32;
            let marks = line
                .marks
                .iter()
                .map(|mark| {
                    let start = utf16_len(&line.text[..mark.range.start]);
                    let end = start + utf16_len(&line.text[mark.range.clone()]);
                    mark_extent(offset(start), offset(end), end_of_text)
                })
                .collect();
            SetLine {
                drawn,
                baseline: baseline(&font, line.middle),
                marks,
            }
        }
    }

    fn paragraph(&self, text: &str, style: Style, color: Color, rect: Rect) {
        let font = self.resources.font(self.family, style);
        let spacing = line_spacing(&font, style);
        let text = paragraph(text, &font, color, spacing);
        let area = Rect::new(rect.x, rect.y + spacing / 2.0, rect.width, rect.height);
        unsafe {
            let _: () = msg_send![*text, drawWithRect: ns_rect(area)
                options: NS_STRING_DRAWING_USES_LINE_FRAGMENT_ORIGIN];
        }
    }

    fn icon(&self, icon: &Icon, rect: Rect) {
        match icon {
            Icon::Bundled(name) => {
                if let Some(image) = self.resources.bundled(name) {
                    draw_image(&image, rect);
                }
            },
            Icon::Image(image) => {
                if let Some(image) = self.resources.image(image) {
                    draw_image(&image, rect);
                }
            },
            Icon::Tile { color, badge } => {
                fill(rect, rect.width * 0.25, Color::rgb(*color));
                self.glyph(badge, rect.width * 0.5, rect, None);
            },
            Icon::Glyph(glyph) => {
                // The WebView set this text 1px to the left in a line of its own
                // at the top of the slot.
                let size = rect.width * 0.8;
                let middle = rect.y + size * 1.618 / 2.0;
                self.glyph(glyph, size, rect, Some((rect.x - 1.0, middle)));
            },
            Icon::History => {
                fill(rect, rect.width * 0.25, Color::rgb(0x6b7280));
                draw_history(rect);
            },
        }
    }

    /// A short text at `place`, its left edge and middle, or centered in `rect`.
    fn glyph(&self, text: &str, size: f32, rect: Rect, place: Option<(f32, f32)>) {
        let style = Style {
            size,
            ..Style::default()
        };
        let font = self.resources.font(self.family, style);
        let line = make_line(&attributed(text, &font, Color::rgb(0xffffff)));
        let (x, middle) = place.unwrap_or_else(|| (rect.middle_x() - width_of(&line) / 2.0, rect.middle()));
        draw_line(&line, f64::from(x), baseline(&font, middle));
    }
}

fn draw_set_line(line: &Line, set: &SetLine, x: f32) {
    for (mark, (from, to)) in line.marks.iter().zip(&set.marks) {
        let (from, width) = (x + from, to - from);
        if width <= 0.0 {
            continue;
        }
        if let Some(color) = mark.background {
            let height = line.style.line_height();
            fill(Rect::new(from, line.middle - height / 2.0, width, height), 0.0, color);
        }
        if mark.underline {
            fill(Rect::new(from, set.baseline as f32 + 1.5, width, 1.0), 0.0, mark.color);
        }
    }
    draw_line(&set.drawn, f64::from(x), set.baseline);
}

/// Text that runs right to left has its end before its start.
fn mark_extent(start: f32, end: f32, limit: f32) -> (f32, f32) {
    (start.min(end).min(limit), start.max(end).min(limit))
}

/// The system's interface font, which no family name stands for.
fn system_font(style: Style) -> StrongPtr {
    let size = f64::from(style.size);
    unsafe {
        let font: id = msg_send![class!(NSFont), systemFontOfSize: size];
        let mut traits = 0u32;
        if style.bold {
            traits |= NS_FONT_DESCRIPTOR_TRAIT_BOLD;
        }
        if style.italic {
            traits |= NS_FONT_DESCRIPTOR_TRAIT_ITALIC;
        }
        let descriptor: id = msg_send![font, fontDescriptor];
        let descriptor: id = msg_send![descriptor, fontDescriptorWithSymbolicTraits: traits];
        let styled: id = msg_send![class!(NSFont), fontWithDescriptor: descriptor size: size];
        StrongPtr::retain(if styled == nil { font } else { styled })
    }
}

fn make_font(family: &str, style: Style) -> StrongPtr {
    if style.system {
        return system_font(style);
    }
    let mut traits = 0;
    if style.bold {
        traits |= NS_BOLD_FONT_MASK;
    }
    if style.italic {
        traits |= NS_ITALIC_FONT_MASK;
    }
    let size = f64::from(style.size);
    unsafe {
        let manager: id = msg_send![class!(NSFontManager), sharedFontManager];
        let name = ns_string(family);
        // A family without an italic or a bold face answers with its nearest.
        let mut font: id = msg_send![manager, fontWithFamily: *name
            traits: traits
            weight: NS_REGULAR_WEIGHT
            size: size];
        if font == nil {
            font = msg_send![manager, fontWithFamily: *name traits: 0usize weight: NS_REGULAR_WEIGHT size: size];
        }
        if font == nil {
            // The setting may hold the name of one face.
            font = msg_send![class!(NSFont), fontWithName: *name size: size];
        }
        if font == nil {
            font = msg_send![class!(NSFont), userFixedPitchFontOfSize: size];
        }
        if font == nil {
            font = msg_send![class!(NSFont), systemFontOfSize: size];
        }
        StrongPtr::retain(font)
    }
}

fn make_image(image: &RowImage) -> Option<StrongPtr> {
    let row = image.width as usize * 4;
    if image.pixels.len() != row * image.height as usize {
        return None;
    }
    let (width, height) = (image.width as isize, image.height as isize);
    unsafe {
        let space = ns_string("NSDeviceRGBColorSpace");
        let bitmap: id = msg_send![class!(NSBitmapImageRep), alloc];
        // Without planes it allocates its own, which the pixels are copied to.
        let bitmap: id = msg_send![bitmap,
            initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>()
            pixelsWide: width
            pixelsHigh: height
            bitsPerSample: 8isize
            samplesPerPixel: 4isize
            hasAlpha: YES
            isPlanar: NO
            colorSpaceName: *space
            bytesPerRow: row as isize
            bitsPerPixel: 32isize];
        if bitmap == nil {
            return None;
        }
        let bitmap = StrongPtr::new(bitmap);
        let data: *mut u8 = msg_send![*bitmap, bitmapData];
        if data.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(image.pixels.as_ptr(), data, image.pixels.len());
        // The pixels are sRGB. Left in the device's space, a wide screen shows
        // them too vivid.
        let space: id = msg_send![class!(NSColorSpace), sRGBColorSpace];
        let tagged: id = msg_send![*bitmap, bitmapImageRepByRetaggingWithColorSpace: space];
        let tagged = if tagged == nil { *bitmap } else { tagged };
        let made: id = msg_send![class!(NSImage), alloc];
        let made: id = msg_send![made, initWithSize: NSSize::new(width as f64, height as f64)];
        if made == nil {
            return None;
        }
        let made = StrongPtr::new(made);
        let _: () = msg_send![*made, addRepresentation: tagged];
        Some(made)
    }
}

/// `text` with one font and color, to which a line adds its marks.
fn attributed(text: &str, font: &Font, color: Color) -> StrongPtr {
    unsafe {
        let string: id = msg_send![class!(NSMutableAttributedString), alloc];
        let string: id = msg_send![string, initWithString: *ns_string(text)];
        let string = StrongPtr::new(string);
        let all = NSRange::new(0, utf16_len(text) as u64);
        let color: id = msg_send![ns_color(color), CGColor];
        let _: () = msg_send![*string, addAttribute: kCTFontAttributeName value: *font.object range: all];
        let _: () = msg_send![*string, addAttribute: kCTForegroundColorAttributeName value: color range: all];
        string
    }
}

fn paragraph(text: &str, font: &Font, color: Color, spacing: f32) -> StrongPtr {
    unsafe {
        let string: id = msg_send![class!(NSMutableAttributedString), alloc];
        let string: id = msg_send![string, initWithString: *ns_string(text)];
        let string = StrongPtr::new(string);
        let layout: id = msg_send![class!(NSMutableParagraphStyle), new];
        let layout = StrongPtr::new(layout);
        let _: () = msg_send![*layout, setLineSpacing: f64::from(spacing)];
        let all = NSRange::new(0, utf16_len(text) as u64);
        let _: () = msg_send![*string, addAttribute: NSFontAttributeName value: *font.object range: all];
        let _: () = msg_send![*string, addAttribute: NSForegroundColorAttributeName value: ns_color(color) range: all];
        let _: () = msg_send![*string, addAttribute: NSParagraphStyleAttributeName value: *layout range: all];
        string
    }
}

fn make_line(text: &StrongPtr) -> StrongPtr {
    unsafe { StrongPtr::new(CTLineCreateWithAttributedString(**text)) }
}

fn width_of(line: &StrongPtr) -> f32 {
    let (mut ascent, mut descent, mut leading) = (0.0, 0.0, 0.0);
    unsafe { CTLineGetTypographicBounds(**line, &mut ascent, &mut descent, &mut leading) as f32 }
}

fn draw_line(line: &StrongPtr, x: f64, baseline: f64) {
    unsafe {
        let context: id = msg_send![class!(NSGraphicsContext), currentContext];
        let context: *mut c_void = msg_send![context, CGContext];
        if context.is_null() {
            return;
        }
        // Core Text draws upwards; this view counts downwards.
        CGContextSetTextMatrix(
            context,
            AffineTransform {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: -1.0,
                tx: 0.0,
                ty: 0.0,
            },
        );
        CGContextSetTextPosition(context, x, baseline);
        CTLineDraw(**line, context);
    }
}

/// `(ascent, descent)`, both positive.
fn font_extent(font: &StrongPtr) -> (f64, f64) {
    unsafe {
        let ascender: f64 = msg_send![**font, ascender];
        let descender: f64 = msg_send![**font, descender];
        (ascender, -descender)
    }
}

/// Where a line whose letters are centered on `middle` stands, on a half point
/// so that its strokes stay sharp.
fn baseline(font: &Font, middle: f32) -> f64 {
    ((f64::from(middle) + (font.ascent - font.descent) / 2.0) * 2.0).round() / 2.0
}

fn line_spacing(font: &Font, style: Style) -> f32 {
    (style.line_height() - (font.ascent + font.descent) as f32).max(0.0)
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

pub(crate) fn ns_string(text: &str) -> StrongPtr {
    unsafe { StrongPtr::new(NSString::alloc(nil).init_str(text)) }
}

/// Autoreleased.
fn ns_color(color: Color) -> id {
    unsafe {
        msg_send![class!(NSColor), colorWithSRGBRed: f64::from(color.red)
            green: f64::from(color.green)
            blue: f64::from(color.blue)
            alpha: f64::from(color.alpha)]
    }
}

fn ns_rect(rect: Rect) -> NSRect {
    NSRect::new(
        NSPoint::new(f64::from(rect.x), f64::from(rect.y)),
        NSSize::new(f64::from(rect.width), f64::from(rect.height)),
    )
}

/// Undoes the clip, the shadow and the colors `work` sets.
fn saved(work: impl FnOnce()) {
    unsafe {
        let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
        work();
        let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
    }
}

fn rounded(rect: Rect, radius: f32) -> id {
    let radius = f64::from(radius);
    unsafe { msg_send![class!(NSBezierPath), bezierPathWithRoundedRect: ns_rect(rect) xRadius: radius yRadius: radius] }
}

fn fill(rect: Rect, radius: f32, color: Color) {
    unsafe {
        let _: () = msg_send![ns_color(color), setFill];
        let _: () = msg_send![rounded(rect, radius), fill];
    }
}

fn clip(rect: Rect) {
    unsafe {
        let _: () = msg_send![rounded(rect, 0.0), addClip];
    }
}

/// As large as fits in `rect` without changing its shape.
fn draw_image(image: &StrongPtr, rect: Rect) {
    unsafe {
        let size: NSSize = msg_send![**image, size];
        if size.width <= 0.0 || size.height <= 0.0 {
            return;
        }
        let scale = (f64::from(rect.width) / size.width).min(f64::from(rect.height) / size.height);
        let (width, height) = ((size.width * scale) as f32, (size.height * scale) as f32);
        let target = Rect::new(
            rect.middle_x() - width / 2.0,
            rect.middle() - height / 2.0,
            width,
            height,
        );
        let context: id = msg_send![class!(NSGraphicsContext), currentContext];
        let _: () = msg_send![context, setImageInterpolation: NS_IMAGE_INTERPOLATION_HIGH];
        let _: () = msg_send![**image, drawInRect: ns_rect(target)
            fromRect: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0))
            operation: NS_COMPOSITING_OPERATION_SOURCE_OVER
            fraction: 1.0f64
            respectFlipped: YES
            hints: nil];
    }
}

/// A point of a 24 by 24 drawing that fills `rect` by `share`.
fn drawing_point(rect: Rect, share: f32, x: f32, y: f32) -> NSPoint {
    let scale = rect.width * share / 24.0;
    NSPoint::new(
        f64::from(rect.middle_x() + (x - 12.0) * scale),
        f64::from(rect.middle() + (y - 12.0) * scale),
    )
}

/// Lucide's `rotate-ccw-clock`, which the WebView used for history rows.
fn draw_history(rect: Rect) {
    const SHARE: f32 = 0.74;
    let at = |x, y| drawing_point(rect, SHARE, x, y);
    unsafe {
        let path: id = msg_send![class!(NSBezierPath), bezierPath];
        // From the left, under and around to the arrow's tail.
        let _: () = msg_send![path, moveToPoint: at(3.0, 12.0)];
        for step in 1..=45 {
            let angle = (180.0 - step as f32 * 7.0).to_radians();
            let point = at(12.0 + 9.0 * angle.cos(), 12.0 + 9.0 * angle.sin());
            let _: () = msg_send![path, lineToPoint: point];
        }
        let _: () = msg_send![path, lineToPoint: at(3.0, 8.0)];
        for stroke in [
            [(3.0, 3.0), (3.0, 8.0), (8.0, 8.0)],
            [(12.0, 7.0), (12.0, 12.0), (16.0, 14.0)],
        ] {
            let _: () = msg_send![path, moveToPoint: at(stroke[0].0, stroke[0].1)];
            for (x, y) in &stroke[1..] {
                let _: () = msg_send![path, lineToPoint: at(*x, *y)];
            }
        }
        let width = f64::from(2.5 * rect.width * SHARE / 24.0);
        let _: () = msg_send![path, setLineWidth: width];
        let _: () = msg_send![path, setLineCapStyle: NS_LINE_CAP_ROUND];
        let _: () = msg_send![path, setLineJoinStyle: NS_LINE_CAP_ROUND];
        let _: () = msg_send![ns_color(Color::rgb(0xffffff)), setStroke];
        let _: () = msg_send![path, stroke];
    }
}

#[cfg(test)]
mod tests {
    use objc::rc::autoreleasepool;

    use super::*;
    use crate::{OverlayState, SuggestionItem};

    /// AppKit may draw into a bitmap from any thread, so the real thing runs
    /// here. `POPUP_SNAPSHOT_DIR` keeps the pictures.
    fn render(overlay: &OverlayState) -> (usize, Vec<u8>) {
        let resources = Resources::default();
        let scene = crate::scene::View::default()
            .lay_out(overlay, &resources)
            .expect("a scene");
        resources.follow(&scene);
        let clock = Clock::default();
        clock.follow(&scene);
        let (width, height) = scene.cards.iter().fold((0.0f32, 0.0f32), |(width, height), card| {
            (width.max(card.rect.right() + 4.0), height.max(card.rect.bottom() + 4.0))
        });
        let (wide, high) = ((width * 2.0).ceil() as isize, (height * 2.0).ceil() as isize);
        unsafe {
            let bitmap: id = msg_send![class!(NSBitmapImageRep), alloc];
            let bitmap: id = msg_send![bitmap,
                initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>()
                pixelsWide: wide
                pixelsHigh: high
                bitsPerSample: 8isize
                samplesPerPixel: 4isize
                hasAlpha: YES
                isPlanar: NO
                colorSpaceName: *ns_string("NSDeviceRGBColorSpace")
                bytesPerRow: wide * 4
                bitsPerPixel: 32isize];
            let bitmap = StrongPtr::new(bitmap);
            let context: id = msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: *bitmap];
            let cg: *mut c_void = msg_send![context, CGContext];
            let flipped: id = msg_send![class!(NSGraphicsContext), graphicsContextWithCGContext: cg flipped: YES];
            let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
            let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: flipped];
            let transform: id = msg_send![class!(NSAffineTransform), transform];
            let _: () = msg_send![transform, translateXBy: 0.0f64 yBy: high as f64];
            let _: () = msg_send![transform, scaleXBy: 2.0f64 yBy: -2.0f64];
            let _: () = msg_send![transform, concat];
            draw(&scene, &resources, &clock, Rect::new(0.0, 0.0, width, height));
            let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];

            let data: *const u8 = msg_send![*bitmap, bitmapData];
            let pixels = std::slice::from_raw_parts(data, (wide * high * 4) as usize).to_vec();
            if let Some(dir) = std::env::var_os("POPUP_SNAPSHOT_DIR") {
                static DRAWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let name = DRAWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let empty: id = msg_send![class!(NSDictionary), dictionary];
                let png: id = msg_send![*bitmap, representationUsingType: 4usize properties: empty];
                let path = std::path::Path::new(&dir).join(format!("popup-{name}.png"));
                let path = ns_string(path.to_str().expect("a text path"));
                let written: cocoa::base::BOOL = msg_send![png, writeToFile: *path atomically: YES];
                assert!(written == YES);
            }
            (wide as usize, pixels)
        }
    }

    fn sample() -> OverlayState {
        let mut overlay = OverlayState::new();
        let row = |name: &str, kind: &str, icon: Option<&str>, hint: &str| SuggestionItem {
            name: name.into(),
            kind: kind.into(),
            icon_identifier: icon.map(Into::into),
            args_hint: hint.into(),
            description: format!("What {name} does"),
            ..SuggestionItem::default()
        };
        overlay.set_suggestions(
            vec![
                row("checkout", "subcommand", None, "[branch]"),
                row("cherry-pick", "subcommand", Some("fig://icon?type=git"), "<commit>"),
                row("check-ignore", "subcommand", Some("⭐"), ""),
                row("git checkout main", "history", None, ""),
                row("--check", "option", Some("fig://template?color=3498db&badge=R"), ""),
                row("分支-文件.txt", "file", None, ""),
            ],
            "ch".into(),
        );
        overlay
    }

    fn pixel((width, pixels): &(usize, Vec<u8>), x: f32, y: f32) -> [u8; 4] {
        let index = ((y * 2.0) as usize * width + (x * 2.0) as usize) * 4;
        pixels[index..index + 4].try_into().unwrap()
    }

    #[test]
    fn the_card_the_selection_and_the_text_are_drawn_where_they_belong() {
        autoreleasepool(|| {
            let overlay = sample();
            let picture = render(&overlay);
            let near = |color: [u8; 4], wanted: u32| {
                let wanted = [(wanted >> 16) as u8, (wanted >> 8) as u8, wanted as u8];
                color[3] == 255 && color.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) <= 14)
            };
            // Right of every title: the selected first row, then plain ones.
            let selected = pixel(&picture, 300.0, 13.0);
            assert!(near(selected, overlay.theme.selected), "{selected:?}");
            let plain = pixel(&picture, 300.0, 33.0);
            assert!(near(plain, overlay.theme.background), "{plain:?}");
            // Nothing outside the card but its shadow.
            assert!(pixel(&picture, 0.0, 0.0)[3] < 30);
            // The title's letters are lighter than the row they are on.
            let inked = (0..120)
                .map(|step| pixel(&picture, 30.0 + step as f32 * 0.5, 13.0))
                .filter(|color| !near(*color, overlay.theme.selected))
                .count();
            assert!(inked > 10, "{inked}");
        });
    }

    #[test]
    fn every_state_of_the_popup_can_be_drawn() {
        autoreleasepool(|| {
            let mut overlay = sample();
            overlay.description_popout = true;
            overlay.items[0].description = "A description that takes more than one line. ".repeat(4);
            overlay.show_dev_banner = true;
            overlay.items[5].icon_png = Some(std::sync::Arc::new(RowImage {
                id: 7,
                width: 2,
                height: 2,
                pixels: vec![255; 16],
            }));
            render(&overlay);

            let mut overlay = sample();
            overlay.loading = true;
            render(&overlay);

            let mut overlay = OverlayState::new();
            overlay.set_current_arg("branch", "The branch to use");
            overlay.set_suggestions(Vec::new(), String::new());
            render(&overlay);
        });
    }

    #[test]
    fn measured_widths_grow_with_the_text_and_never_count_bytes() {
        autoreleasepool(|| {
            let resources = Resources::default();
            let style = Style {
                size: 12.8,
                ..Style::default()
            };
            let width = |text| resources.line_width("Monaco", style, text);
            assert!((width("checkout") - 8.0 * width("c")).abs() < 0.5);
            assert!(width("文件") < 4.0 * width("cc"));
            let one = resources.paragraph_height("Monaco", style, "word", 190.0);
            let many = resources.paragraph_height("Monaco", style, &"word ".repeat(60), 190.0);
            assert!(many > 5.0 * one, "{one} {many}");
            // The system's font is not the family's, and has its own width.
            let system = Style { system: true, ..style };
            assert!(resources.line_width("Monaco", system, "iiii") < width("iiii"));
        });
    }

    #[test]
    fn a_mark_reads_either_way_and_stops_at_the_ellipsis() {
        assert_eq!(mark_extent(10.0, 30.0, f32::INFINITY), (10.0, 30.0));
        assert_eq!(mark_extent(30.0, 10.0, f32::INFINITY), (10.0, 30.0));
        assert_eq!(mark_extent(10.0, 30.0, 20.0), (10.0, 20.0));
        assert_eq!(mark_extent(40.0, 50.0, 20.0), (20.0, 20.0));
    }

    #[test]
    fn marks_of_a_title_cut_short_end_before_its_ellipsis() {
        autoreleasepool(|| {
            let mut overlay = sample();
            overlay.items[1].name = "ch-a-very-long-branch-name-that-cannot-possibly-fit-in-the-row-ch".into();
            let resources = Resources::default();
            let scene = crate::scene::View::default()
                .lay_out(&overlay, &resources)
                .expect("a scene");
            let line = scene
                .cards
                .iter()
                .flat_map(|card| &card.items)
                .find_map(|item| match item {
                    Item::Line(line) if line.truncate.is_some() => Some(line),
                    _ => None,
                })
                .expect("a title that does not fit");
            // One mark more, on text that is cut off.
            let mut line = line.clone();
            let mut last = line.marks.first().expect("the typed part").clone();
            last.range = line.text.len() - 2..line.text.len();
            line.marks.push(last);
            let clock = Clock::default();
            let brush = Brush {
                family: &scene.family,
                resources: &resources,
                clock: &clock,
                dirty: Rect::default(),
            };
            let set = brush.set_line(&line);
            let end = width_of(&set.drawn);
            assert!(end <= line.clip.width + 0.5);
            assert!(
                set.marks.iter().all(|(from, to)| from <= to && *to < end),
                "{:?}",
                set.marks
            );
        });
    }

    #[test]
    fn a_hidden_popup_keeps_no_picture() {
        autoreleasepool(|| {
            let resources = Resources::default();
            let image = RowImage {
                id: 7,
                width: 2,
                height: 2,
                pixels: vec![255; 16],
            };
            assert!(resources.image(&image).is_some());
            resources.follow(&Scene::default());
            assert!(resources.images.borrow().is_empty());
        });
    }
}
