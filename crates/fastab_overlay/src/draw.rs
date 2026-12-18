//! Puts a [`Scene`] on the window with AppKit and Core Text.

#![allow(non_upper_case_globals)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use objc2::encode::{Encoding, RefEncode};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, msg_send, msg_send_id};
use objc2_app_kit::{
    NSAttributedStringNSExtendedStringDrawing as _, NSBezierPath, NSBitmapImageRep, NSColor, NSColorSpace,
    NSCompositingOperation, NSDeviceRGBColorSpace, NSFont, NSFontAttributeName, NSFontDescriptorSymbolicTraits,
    NSFontManager, NSFontTraitMask, NSForegroundColorAttributeName, NSGraphicsContext, NSImage, NSImageInterpolation,
    NSLineCapStyle, NSLineJoinStyle, NSMutableParagraphStyle, NSParagraphStyleAttributeName, NSShadow,
    NSStringDrawingOptions,
};
use objc2_foundation::{NSData, NSMutableAttributedString, NSObject, NSPoint, NSRange, NSRect, NSSize, NSString};

use crate::icons::{Icon, RowImage, named_bytes};
use crate::list::{CARD_SHADOW_BLUR, marquee_duration, marquee_offset, marquee_rest};
use crate::scene::{Card, Color, Item, Line, Measure, Rect, Scene, Style};

/// Every size step of the popup asks for fonts of its own.
const MAX_FONTS: usize = 32;
const NS_REGULAR_WEIGHT: isize = 5;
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

/// What AppKit's `CGContext` answers with.
#[repr(C)]
struct CGContext {
    _opaque: [u8; 0],
}

/// What AppKit's `CGColor` answers with.
#[repr(C)]
struct CGColor {
    _opaque: [u8; 0],
}

#[repr(C)]
struct CGImage {
    _opaque: [u8; 0],
}

#[repr(C)]
struct CGColorSpace {
    _opaque: [u8; 0],
}

// SAFETY: both stand for the struct their reference points to.
unsafe impl RefEncode for CGContext {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGContext", &[]));
}
// SAFETY: as above.
unsafe impl RefEncode for CGColor {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGColor", &[]));
}
// SAFETY: as above.
unsafe impl RefEncode for CGImage {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGImage", &[]));
}

#[allow(improper_ctypes)]
#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontAttributeName: &'static NSString;
    static kCTForegroundColorAttributeName: &'static NSString;

    fn CTLineCreateWithAttributedString(string: &NSMutableAttributedString) -> *mut NSObject;
    fn CTLineCreateTruncatedLine(line: &NSObject, width: f64, truncation: u32, token: &NSObject) -> *mut NSObject;
    fn CTLineGetTypographicBounds(line: &NSObject, ascent: *mut f64, descent: *mut f64, leading: *mut f64) -> f64;
    fn CTLineGetOffsetForStringIndex(line: &NSObject, index: isize, secondary: *mut f64) -> f64;
    fn CTLineDraw(line: &NSObject, context: *mut CGContext);
}

#[allow(improper_ctypes)]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: &'static NSString;

    fn CGContextSetTextMatrix(context: *mut CGContext, transform: AffineTransform);
    fn CGContextSetTextPosition(context: *mut CGContext, x: f64, y: f64);
    fn CGContextSaveGState(context: *mut CGContext);
    fn CGContextRestoreGState(context: *mut CGContext);
    fn CGContextTranslateCTM(context: *mut CGContext, x: f64, y: f64);
    fn CGContextScaleCTM(context: *mut CGContext, x: f64, y: f64);
    fn CGContextClipToRect(context: *mut CGContext, rect: NSRect);
    fn CGContextClearRect(context: *mut CGContext, rect: NSRect);
    fn CGContextRelease(context: *mut CGContext);
    fn CGColorSpaceCreateWithName(name: &NSString) -> *mut CGColorSpace;
    fn CGColorSpaceRelease(space: *mut CGColorSpace);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *mut CGColorSpace,
        info: u32,
    ) -> *mut CGContext;
    fn CGBitmapContextCreateImage(context: *mut CGContext) -> *mut CGImage;
    #[cfg(test)]
    fn CGBitmapContextGetData(context: *mut CGContext) -> *mut c_void;
    fn CGImageRelease(image: *mut CGImage);
}

/// Premultiplied BGRA in memory, which Core Animation takes as it is.
const BITMAP_INFO: u32 = 2 /* kCGImageAlphaPremultipliedFirst */ | 2 << 12 /* kCGBitmapByteOrder32Little */;
/// Larger than any screen, and well within what the multiplications allow.
const MAX_BITMAP_SIDE: usize = 16_384;

/// A `CTLine`, which is an object like any other Core Foundation type.
type SetText = Retained<NSObject>;

/// The fonts and pictures of one window. They go when it does.
#[derive(Default)]
pub(crate) struct Resources {
    /// By family, so that looking one up copies no name.
    fonts: RefCell<HashMap<String, HashMap<FontKey, Font>>>,
    bundled: RefCell<HashMap<&'static str, Retained<NSImage>>>,
    images: RefCell<HashMap<u64, Retained<NSImage>>>,
    /// The title that slides. It is drawn sixty times a second; every other line
    /// is drawn once for each scene.
    sliding: RefCell<Option<SetLine>>,
}

/// Bits of the size, then bold, italic and the system's own.
type FontKey = (u32, bool, bool, bool);

#[derive(Clone)]
struct Font {
    object: Retained<NSFont>,
    /// Both positive.
    ascent: f64,
    descent: f64,
}

/// A line ready to draw, whose positions count from its left edge.
#[derive(Clone)]
struct SetLine {
    drawn: SetText,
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

    fn bundled(&self, name: &'static str) -> Option<Retained<NSImage>> {
        if let Some(image) = self.bundled.borrow().get(name) {
            return Some(image.clone());
        }
        let bytes = named_bytes(name)?;
        let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes))?;
        self.bundled.borrow_mut().insert(name, image.clone());
        Some(image)
    }

    fn image(&self, image: &RowImage) -> Option<Retained<NSImage>> {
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
        let area = NSSize::new(f64::from(width), 100_000.0);
        let bounds = unsafe {
            text.boundingRectWithSize_options_context(
                area,
                NSStringDrawingOptions::NSStringDrawingUsesLineFragmentOrigin,
                None,
            )
        };
        bounds.size.height.ceil() as f32 + spacing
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
/// graphics context current, as [`Bitmap::draw`] makes one.
fn draw(scene: &Scene, resources: &Resources, clock: &Clock, dirty: Rect) {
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

/// The popup's pixels, drawn on the CPU and handed to the view's layer as an
/// image. Left to AppKit, the view drew into a layer backing store, which set up
/// Core Animation's GPU drawing in this process the first time the popup showed
/// and kept it, about 11 MB, for the life of the app.
pub(crate) struct Bitmap {
    context: NonNull<CGContext>,
    /// In pixels.
    width: usize,
    height: usize,
    scale: f64,
}

impl Bitmap {
    /// For `size` points at `scale` pixels each; `None` for one with no pixels.
    pub(crate) fn new((width, height): (f64, f64), scale: f64) -> Option<Self> {
        let (width, height) = Self::pixels((width, height), scale)?;
        unsafe {
            let space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
            if space.is_null() {
                return None;
            }
            let context = CGBitmapContextCreate(std::ptr::null_mut(), width, height, 8, width * 4, space, BITMAP_INFO);
            CGColorSpaceRelease(space);
            Some(Self {
                context: NonNull::new(context)?,
                width,
                height,
                scale,
            })
        }
    }

    fn pixels((width, height): (f64, f64), scale: f64) -> Option<(usize, usize)> {
        let side = |points: f64| {
            let pixels = (points * scale).ceil();
            (pixels.is_finite() && pixels >= 1.0 && pixels <= MAX_BITMAP_SIDE as f64).then_some(pixels as usize)
        };
        Some((side(width)?, side(height)?))
    }

    /// Whether this is the bitmap for `size` points at `scale`.
    pub(crate) fn fits(&self, size: (f64, f64), scale: f64) -> bool {
        self.scale == scale && Self::pixels(size, scale) == Some((self.width, self.height))
    }

    /// Draws the part of `scene` inside `dirty` over what was there, widened to
    /// whole points so that no half-cleared pixel is left at its edge.
    pub(crate) fn draw(&self, scene: &Scene, resources: &Resources, clock: &Clock, dirty: Rect) {
        let context = self.context.as_ptr();
        let (left, top) = (dirty.x.floor(), dirty.y.floor());
        let dirty = Rect::new(left, top, dirty.right().ceil() - left, dirty.bottom().ceil() - top);
        unsafe {
            CGContextSaveGState(context);
            // Quartz counts upwards and the scene downwards. A layer shows a
            // `CGImage` upright however its geometry is flipped, so the picture
            // is never drawn the other way round.
            CGContextTranslateCTM(context, 0.0, self.height as f64);
            CGContextScaleCTM(context, self.scale, -self.scale);
            CGContextClipToRect(context, ns_rect(dirty));
            CGContextClearRect(context, ns_rect(dirty));
            let graphics: Retained<NSGraphicsContext> =
                msg_send_id![NSGraphicsContext::class(), graphicsContextWithCGContext: context, flipped: true];
            NSGraphicsContext::saveGraphicsState_class();
            NSGraphicsContext::setCurrentContext(Some(&graphics));
            draw(scene, resources, clock, dirty);
            NSGraphicsContext::restoreGraphicsState_class();
            CGContextRestoreGState(context);
        }
    }

    /// What is drawn now. The image shares the pixels until the next drawing,
    /// which copies them first.
    pub(crate) fn image(&self) -> Option<Image> {
        NonNull::new(unsafe { CGBitmapContextCreateImage(self.context.as_ptr()) }).map(Image)
    }

    /// Premultiplied BGRA, row by row from the top of the picture.
    #[cfg(test)]
    fn bytes(&self) -> &[u8] {
        unsafe {
            std::slice::from_raw_parts(
                CGBitmapContextGetData(self.context.as_ptr()).cast::<u8>(),
                self.width * self.height * 4,
            )
        }
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe { CGContextRelease(self.context.as_ptr()) };
    }
}

/// A `CGImage`, which a layer takes as its contents.
pub(crate) struct Image(NonNull<CGImage>);

impl Image {
    /// As the object `-[CALayer setContents:]` asks for; the layer retains it.
    pub(crate) fn as_object(&self) -> *mut AnyObject {
        self.0.as_ptr().cast()
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        unsafe { CGImageRelease(self.0.as_ptr()) };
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
        let shadow_pad = if card.shadow { CARD_SHADOW_BLUR as f32 } else { 0.0 };
        if !card.rect.inflated(shadow_pad).intersects(&self.dirty) {
            return;
        }
        let inset = card.radius.max(1.0);
        let inside_card = self.dirty.x >= card.rect.x + inset
            && self.dirty.y >= card.rect.y + inset
            && self.dirty.right() <= card.rect.right() - inset
            && self.dirty.bottom() <= card.rect.bottom() - inset;
        if let Some(color) = card.color {
            saved(|| unsafe {
                // Only skip the shadow when the dirty rect is strictly inside
                // an opaque card; a translucent card shows its shadow through
                // the background fill.
                if card.shadow && !(inside_card && color.alpha >= 1.0) {
                    let shadow = NSShadow::new();
                    shadow.setShadowBlurRadius(CARD_SHADOW_BLUR);
                    shadow.setShadowColor(Some(&ns_color(Color::rgb(0x555555))));
                    shadow.set();
                }
                fill(card.rect, card.radius, color);
            });
        }
        saved(|| {
            if !inside_card {
                unsafe { rounded(card.rect, card.radius).addClip() };
            }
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
            Item::Icon { rect, clip: area, icon } => {
                if rect.intersects(&self.dirty) && area.intersects(&self.dirty) {
                    saved(|| {
                        clip(*area);
                        self.icon(icon, *rect);
                    });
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
        let mut text = attributed(&line.text, &font, line.color);
        let spans: Vec<(usize, usize)> = line
            .marks
            .iter()
            .map(|mark| {
                let start = utf16_len(&line.text[..mark.range.start]);
                (start, utf16_len(&line.text[mark.range.clone()]))
            })
            .collect();
        for (mark, (start, length)) in line.marks.iter().zip(&spans) {
            set_text_color(&mut text, mark.color, NSRange::new(*start, *length));
        }
        let whole = make_line(&text);
        let cut = line.truncate.and_then(|width| {
            let ellipsis = make_line(&attributed("…", &font, line.color));
            let cut = unsafe {
                Retained::from_raw(CTLineCreateTruncatedLine(
                    &whole,
                    f64::from(width),
                    CT_LINE_TRUNCATION_END,
                    &ellipsis,
                ))
            }?;
            // A line that fits after all is answered as it was.
            let is_cut = Retained::as_ptr(&cut) != Retained::as_ptr(&whole);
            // One cut short keeps the places of what is left of it. A mark ends
            // where the ellipsis begins.
            let end = if is_cut {
                width_of(&cut) - width_of(&ellipsis)
            } else {
                f32::INFINITY
            };
            Some((cut, end))
        });
        let (drawn, end_of_text) = cut.unwrap_or_else(|| (whole.clone(), f32::INFINITY));
        let offset = |index: usize| unsafe {
            CTLineGetOffsetForStringIndex(&whole, index as isize, std::ptr::null_mut()) as f32
        };
        let marks = spans
            .iter()
            .map(|(start, length)| mark_extent(offset(*start), offset(start + length), end_of_text))
            .collect();
        SetLine {
            drawn,
            baseline: baseline(&font, line.middle),
            marks,
        }
    }

    fn paragraph(&self, text: &str, style: Style, color: Color, rect: Rect) {
        let font = self.resources.font(self.family, style);
        let spacing = line_spacing(&font, style);
        let text = paragraph(text, &font, color, spacing);
        let area = Rect::new(rect.x, rect.y + spacing / 2.0, rect.width, rect.height);
        unsafe {
            text.drawWithRect_options_context(
                ns_rect(area),
                NSStringDrawingOptions::NSStringDrawingUsesLineFragmentOrigin,
                None,
            );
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
                self.glyph(badge, rect.width * 0.5, rect);
            },
            Icon::Glyph(glyph) => {
                // Centered like every other icon. The WebView set it 1px to the
                // left and 2px low, in a line of its own at the top of the slot.
                self.glyph(glyph, rect.width * 0.8, rect);
            },
            Icon::History => {
                fill(rect, rect.width * 0.25, Color::rgb(0x6b7280));
                draw_history(rect);
            },
        }
    }

    /// A short text centered in `rect`.
    fn glyph(&self, text: &str, size: f32, rect: Rect) {
        let style = Style {
            size,
            ..Style::default()
        };
        let font = self.resources.font(self.family, style);
        let line = make_line(&attributed(text, &font, Color::rgb(0xffffff)));
        let x = rect.middle_x() - width_of(&line) / 2.0;
        draw_line(&line, f64::from(x), baseline(&font, rect.middle()));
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
fn system_font(style: Style) -> Retained<NSFont> {
    let size = f64::from(style.size);
    let mut traits = NSFontDescriptorSymbolicTraits::empty();
    if style.bold {
        traits |= NSFontDescriptorSymbolicTraits::NSFontDescriptorTraitBold;
    }
    if style.italic {
        traits |= NSFontDescriptorSymbolicTraits::NSFontDescriptorTraitItalic;
    }
    unsafe {
        let font = NSFont::systemFontOfSize(size);
        let descriptor = font.fontDescriptor().fontDescriptorWithSymbolicTraits(traits);
        NSFont::fontWithDescriptor_size(&descriptor, size).unwrap_or(font)
    }
}

fn make_font(family: &str, style: Style) -> Retained<NSFont> {
    if style.system {
        return system_font(style);
    }
    let mut traits = NSFontTraitMask::empty();
    if style.bold {
        traits |= NSFontTraitMask::NSBoldFontMask;
    }
    if style.italic {
        traits |= NSFontTraitMask::NSItalicFontMask;
    }
    let size = f64::from(style.size);
    let name = NSString::from_str(family);
    unsafe {
        // The binding asks for the main thread, which a lookup does not need.
        let manager: Retained<NSFontManager> = msg_send_id![NSFontManager::class(), sharedFontManager];
        let face = |traits| manager.fontWithFamily_traits_weight_size(&name, traits, NS_REGULAR_WEIGHT, size);
        // A family without an italic or a bold face answers with its nearest.
        face(traits)
            .or_else(|| face(NSFontTraitMask::empty()))
            // The setting may hold the name of one face.
            .or_else(|| NSFont::fontWithName_size(&name, size))
            .or_else(|| NSFont::userFixedPitchFontOfSize(size))
            .unwrap_or_else(|| NSFont::systemFontOfSize(size))
    }
}

/// A bitmap that allocates its own pixels: four bytes each, without padding.
fn make_bitmap(width: isize, height: isize) -> Option<Retained<NSBitmapImageRep>> {
    unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            width,
            height,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            width * 4,
            32,
        )
    }
}

fn make_image(image: &RowImage) -> Option<Retained<NSImage>> {
    let (width, height) = (image.width as isize, image.height as isize);
    if image.pixels.len() != image.width as usize * 4 * image.height as usize {
        return None;
    }
    let bitmap = make_bitmap(width, height)?;
    unsafe {
        let data = bitmap.bitmapData();
        if data.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(image.pixels.as_ptr(), data, image.pixels.len());
        // The pixels are sRGB. Left in the device's space, a wide screen shows
        // them too vivid.
        let tagged = bitmap
            .bitmapImageRepByRetaggingWithColorSpace(&NSColorSpace::sRGBColorSpace())
            .unwrap_or(bitmap);
        let made = NSImage::initWithSize(NSImage::alloc(), NSSize::new(width as f64, height as f64));
        made.addRepresentation(&tagged);
        Some(made)
    }
}

/// `text` with one font and color, to which a line adds its marks.
fn attributed(text: &str, font: &Font, color: Color) -> Retained<NSMutableAttributedString> {
    let mut string =
        NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &NSString::from_str(text));
    let all = NSRange::new(0, utf16_len(text));
    unsafe { string.addAttribute_value_range(kCTFontAttributeName, &font.object, all) };
    set_text_color(&mut string, color, all);
    string
}

/// For Core Text, which takes a `CGColor` where AppKit takes its own.
fn set_text_color(text: &mut NSMutableAttributedString, color: Color, range: NSRange) {
    let color = ns_color(color);
    unsafe {
        let color: *const CGColor = msg_send![&*color, CGColor];
        text.addAttribute_value_range(kCTForegroundColorAttributeName, &*color.cast::<AnyObject>(), range);
    }
}

fn paragraph(text: &str, font: &Font, color: Color, spacing: f32) -> Retained<NSMutableAttributedString> {
    let mut string =
        NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &NSString::from_str(text));
    let all = NSRange::new(0, utf16_len(text));
    unsafe {
        let layout = NSMutableParagraphStyle::new();
        layout.setLineSpacing(f64::from(spacing));
        string.addAttribute_value_range(NSFontAttributeName, &font.object, all);
        string.addAttribute_value_range(NSForegroundColorAttributeName, &ns_color(color), all);
        string.addAttribute_value_range(NSParagraphStyleAttributeName, &layout, all);
    }
    string
}

fn make_line(text: &NSMutableAttributedString) -> SetText {
    unsafe { Retained::from_raw(CTLineCreateWithAttributedString(text)) }.expect("Core Text makes a line of any text")
}

fn width_of(line: &NSObject) -> f32 {
    let (mut ascent, mut descent, mut leading) = (0.0, 0.0, 0.0);
    unsafe { CTLineGetTypographicBounds(line, &mut ascent, &mut descent, &mut leading) as f32 }
}

fn draw_line(line: &NSObject, x: f64, baseline: f64) {
    unsafe {
        let Some(context) = NSGraphicsContext::currentContext() else {
            return;
        };
        let context: *mut CGContext = msg_send![&*context, CGContext];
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
        CTLineDraw(line, context);
    }
}

/// `(ascent, descent)`, both positive.
fn font_extent(font: &NSFont) -> (f64, f64) {
    unsafe { (font.ascender(), -font.descender()) }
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
    if text.is_ascii() {
        text.len()
    } else {
        text.encode_utf16().count()
    }
}

fn ns_color(color: Color) -> Retained<NSColor> {
    unsafe {
        NSColor::colorWithSRGBRed_green_blue_alpha(
            f64::from(color.red),
            f64::from(color.green),
            f64::from(color.blue),
            f64::from(color.alpha),
        )
    }
}

fn ns_rect(rect: Rect) -> NSRect {
    NSRect {
        origin: NSPoint {
            x: f64::from(rect.x),
            y: f64::from(rect.y),
        },
        size: NSSize {
            width: f64::from(rect.width),
            height: f64::from(rect.height),
        },
    }
}

/// Undoes the clip, the shadow and the colors `work` sets.
fn saved(work: impl FnOnce()) {
    unsafe { NSGraphicsContext::saveGraphicsState_class() };
    work();
    unsafe { NSGraphicsContext::restoreGraphicsState_class() };
}

fn rounded(rect: Rect, radius: f32) -> Retained<NSBezierPath> {
    let radius = f64::from(radius);
    unsafe { NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(ns_rect(rect), radius, radius) }
}

fn fill(rect: Rect, radius: f32, color: Color) {
    unsafe {
        ns_color(color).setFill();
        rounded(rect, radius).fill();
    }
}

fn clip(rect: Rect) {
    unsafe { rounded(rect, 0.0).addClip() };
}

/// As large as fits in `rect` without changing its shape.
fn draw_image(image: &NSImage, rect: Rect) {
    let size = unsafe { image.size() };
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
    unsafe {
        if let Some(context) = NSGraphicsContext::currentContext() {
            context.setImageInterpolation(NSImageInterpolation::High);
        }
        image.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
            ns_rect(target),
            ns_rect(Rect::default()),
            NSCompositingOperation::SourceOver,
            1.0,
            true,
            None,
        );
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
        let path = NSBezierPath::bezierPath();
        // From the left, under and around to the arrow's tail.
        path.moveToPoint(at(3.0, 12.0));
        for step in 1..=45 {
            let angle = (180.0 - step as f32 * 7.0).to_radians();
            let point = at(12.0 + 9.0 * angle.cos(), 12.0 + 9.0 * angle.sin());
            path.lineToPoint(point);
        }
        path.lineToPoint(at(3.0, 8.0));
        for stroke in [
            [(3.0, 3.0), (3.0, 8.0), (8.0, 8.0)],
            [(12.0, 7.0), (12.0, 12.0), (16.0, 14.0)],
        ] {
            path.moveToPoint(at(stroke[0].0, stroke[0].1));
            for (x, y) in &stroke[1..] {
                path.lineToPoint(at(*x, *y));
            }
        }
        let width = f64::from(2.5 * rect.width * SHARE / 24.0);
        path.setLineWidth(width);
        path.setLineCapStyle(NSLineCapStyle::Round);
        path.setLineJoinStyle(NSLineJoinStyle::Round);
        ns_color(Color::rgb(0xffffff)).setStroke();
        path.stroke();
    }
}

#[cfg(test)]
mod tests {
    use objc2::rc::autoreleasepool;
    use objc2_app_kit::NSBitmapImageFileType;
    use objc2_foundation::NSDictionary;

    use super::*;
    use crate::{OverlayState, SuggestionItem};

    /// AppKit may draw into a bitmap from any thread, so the real thing runs
    /// here: the bitmap the window shows. `POPUP_SNAPSHOT_DIR` keeps the pictures.
    fn render(overlay: &OverlayState) -> (usize, Vec<u8>) {
        let resources = Resources::default();
        let scene = crate::scene::View::default()
            .lay_out(overlay, &resources)
            .expect("a scene");
        let (bitmap, size) = paint(&scene, &resources);
        (bitmap.width, rgba(&bitmap, size))
    }

    /// The whole scene, at twice its size.
    fn paint(scene: &Scene, resources: &Resources) -> (Bitmap, (f32, f32)) {
        resources.follow(scene);
        let clock = Clock::default();
        clock.follow(scene);
        let size = scene.cards.iter().fold((0.0f32, 0.0f32), |(width, height), card| {
            (width.max(card.rect.right() + 4.0), height.max(card.rect.bottom() + 4.0))
        });
        let bitmap = Bitmap::new((f64::from(size.0), f64::from(size.1)), 2.0).expect("a bitmap");
        bitmap.draw(scene, resources, &clock, Rect::new(0.0, 0.0, size.0, size.1));
        (bitmap, size)
    }

    /// The bitmap's pixels as RGBA, upright, after keeping a picture of them.
    fn rgba(bitmap: &Bitmap, (width, height): (f32, f32)) -> Vec<u8> {
        if let Some(dir) = std::env::var_os("POPUP_SNAPSHOT_DIR") {
            static DRAWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let name = DRAWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let image = bitmap.image().expect("an image");
            let png = unsafe {
                let picture: Retained<NSBitmapImageRep> =
                    msg_send_id![NSBitmapImageRep::alloc(), initWithCGImage: image.0.as_ptr()];
                picture.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
            }
            .expect("a picture");
            let path = std::path::Path::new(&dir).join(format!("popup-{name}.png"));
            std::fs::write(path, png.bytes()).expect("the picture is written");
        }
        let row = bitmap.width * 4;
        assert_eq!(bitmap.width, (width * 2.0).ceil() as usize);
        assert_eq!(bitmap.height, (height * 2.0).ceil() as usize);
        let bytes = bitmap.bytes();
        (0..bitmap.height)
            .flat_map(|y| {
                bytes[y * row..(y + 1) * row]
                    .chunks(4)
                    .flat_map(|bgra| [bgra[2], bgra[1], bgra[0], bgra[3]])
            })
            .collect()
    }

    #[test]
    fn a_part_drawn_again_matches_the_whole() {
        autoreleasepool(|_| {
            let resources = Resources::default();
            let scene = crate::scene::View::default()
                .lay_out(&sample(), &resources)
                .expect("a scene");
            let (bitmap, size) = paint(&scene, &resources);
            let whole = rgba(&bitmap, size);
            // As a title that slides asks for, half a point off the pixel grid.
            let clock = Clock::default();
            bitmap.draw(&scene, &resources, &clock, Rect::new(20.5, 30.25, 120.0, 41.5));
            let again = rgba(&bitmap, size);
            let wide = bitmap.width;
            let differing: Vec<(f32, f32, [u8; 4], [u8; 4])> = (0..whole.len() / 4)
                .filter(|pixel| (0..4).any(|c| whole[pixel * 4 + c].abs_diff(again[pixel * 4 + c]) > 2))
                .map(|pixel| {
                    let at = |picture: &[u8]| -> [u8; 4] { picture[pixel * 4..pixel * 4 + 4].try_into().unwrap() };
                    (
                        (pixel % wide) as f32 / 2.0,
                        (pixel / wide) as f32 / 2.0,
                        at(&whole),
                        at(&again),
                    )
                })
                .collect();
            let rows: Vec<Rect> = scene.cards[0]
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Icon { rect, .. } => Some(*rect),
                    _ => None,
                })
                .collect();
            assert!(
                differing.is_empty(),
                "{} pixels differ, first {:?}, icons {rows:?}",
                differing.len(),
                &differing[..differing.len().min(12)]
            );
        });
    }

    #[test]
    fn a_bitmap_is_made_only_for_a_size_it_can_hold() {
        assert!(Bitmap::new((0.0, 10.0), 2.0).is_none());
        assert!(Bitmap::new((f64::NAN, 10.0), 2.0).is_none());
        assert!(Bitmap::new((10_000.0, 10.0), 2.0).is_none());
        let bitmap = Bitmap::new((10.2, 5.0), 2.0).expect("a bitmap");
        assert_eq!((bitmap.width, bitmap.height), (21, 10));
        assert!(bitmap.fits((10.2, 5.0), 2.0));
        assert!(!bitmap.fits((10.2, 5.0), 1.0));
        assert!(!bitmap.fits((12.0, 5.0), 2.0));
        assert!(bitmap.image().is_some());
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
        autoreleasepool(|_| {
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
        autoreleasepool(|_| {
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
    fn every_kind_of_icon_is_centered_in_its_slot() {
        autoreleasepool(|_| {
            let row = |kind: &str, icon: Option<&str>| SuggestionItem {
                name: "dev-test".into(),
                kind: kind.into(),
                icon_identifier: icon.map(Into::into),
                ..SuggestionItem::default()
            };
            for item in [
                row("arg", Some("⭐")),
                row("history", None),
                row("option", Some("fig://template?color=3498db&badge=R")),
            ] {
                let label = item.icon_identifier.clone().unwrap_or_else(|| item.kind.clone());
                let mut overlay = OverlayState::new();
                overlay.set_suggestions(vec![item], String::new());
                let scene = crate::scene::View::default()
                    .lay_out(&overlay, &Resources::default())
                    .expect("a scene");
                let slot = scene
                    .cards
                    .iter()
                    .flat_map(|card| &card.items)
                    .find_map(|item| match item {
                        Item::Icon { rect, .. } => Some(*rect),
                        _ => None,
                    })
                    .expect("an icon");
                let picture = render(&overlay);
                let behind = pixel(&picture, slot.x - 1.5, slot.middle());
                let inked = |color: [u8; 4]| {
                    color
                        .iter()
                        .zip(behind)
                        .map(|(a, b)| u32::from(a.abs_diff(b)))
                        .sum::<u32>()
                        > 60
                };
                // Every half point from a point and a half around the slot.
                let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for y in 0..((slot.height + 3.0) * 2.0) as usize {
                    for x in 0..((slot.width + 3.0) * 2.0) as usize {
                        let (x, y) = (slot.x - 1.5 + x as f32 / 2.0, slot.y - 1.5 + y as f32 / 2.0);
                        if inked(pixel(&picture, x, y)) {
                            (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x), bottom.max(y));
                        }
                    }
                }
                assert!(left <= right, "{label}: nothing drawn");
                let (across, down) = (
                    (left + right) / 2.0 - slot.middle_x(),
                    (top + bottom) / 2.0 - slot.middle(),
                );
                assert!(
                    across.abs() <= 1.0 && down.abs() <= 1.0,
                    "{label}: {across:+.1} across, {down:+.1} down, ink {left}..{right} x {top}..{bottom} in {slot:?}"
                );
            }
        });
    }

    #[test]
    fn measured_widths_grow_with_the_text_and_never_count_bytes() {
        autoreleasepool(|_| {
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
        autoreleasepool(|_| {
            let mut overlay = sample();
            overlay.items[2].name = "ch-a-very-long-branch-name-that-cannot-possibly-fit-in-the-row-ch".into();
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
        autoreleasepool(|_| {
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
