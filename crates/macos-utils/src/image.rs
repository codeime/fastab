use std::path::Path;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{ClassType, class, msg_send, msg_send_id};
use objc2_app_kit::{NSBitmapImageRep, NSImage, NSWorkspace};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

const NS_COMPOSITING_OPERATION_COPY: usize = 1;
const NS_IMAGE_INTERPOLATION_HIGH: usize = 3;

/// The icon the Finder shows for `path`, or for its extension when there is no
/// such file: `side` by `side` pixels of premultiplied sRGB RGBA.
pub fn pixels_for_path(path: &Path, side: u32) -> Option<Vec<u8>> {
    autoreleasepool(|_| {
        // SAFETY: both calls only read, and may come from any thread.
        let image = unsafe {
            let shared = NSWorkspace::sharedWorkspace();
            if path.exists() {
                shared.iconForFile(&NSString::from_str(path.to_str()?))
            } else {
                let extension = NSString::from_str(path.extension()?.to_str()?);
                #[allow(deprecated, reason = "iconForContentType is not available in objc2")]
                shared.iconForFileType(&extension)
            }
        };
        draw(&image, side)
    })
}

/// Draws straight into the pixels that are returned. AppKit picks whichever of
/// the icon's pictures is closest to that size.
fn draw(image: &NSImage, side: u32) -> Option<Vec<u8>> {
    let side = side as usize;
    // SAFETY: the types are those AppKit documents for each message. The bitmap
    // allocates its own pixels and outlives every use of them, and the graphics
    // context belongs to this thread alone.
    unsafe {
        let space = NSString::from_str("NSDeviceRGBColorSpace");
        let bitmap: Option<Retained<NSBitmapImageRep>> = msg_send_id![
            NSBitmapImageRep::alloc(),
            initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
            pixelsWide: side as isize,
            pixelsHigh: side as isize,
            bitsPerSample: 8isize,
            samplesPerPixel: 4isize,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: &*space,
            bytesPerRow: (side * 4) as isize,
            bitsPerPixel: 32isize,
        ];
        let srgb: Retained<AnyObject> = msg_send_id![class!(NSColorSpace), sRGBColorSpace];
        let bitmap: Option<Retained<NSBitmapImageRep>> =
            msg_send_id![&bitmap?, bitmapImageRepByRetaggingWithColorSpace: &*srgb];
        let bitmap = bitmap?;
        let context: Option<Retained<AnyObject>> =
            msg_send_id![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: &*bitmap];
        let context = context?;
        let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
        let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: &*context];
        let _: () = msg_send![&context, setImageInterpolation: NS_IMAGE_INTERPOLATION_HIGH];
        let whole = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(side as f64, side as f64));
        let _: () = msg_send![
            image,
            drawInRect: whole,
            fromRect: NSRect::ZERO,
            operation: NS_COMPOSITING_OPERATION_COPY,
            fraction: 1.0f64,
        ];
        let _: () = msg_send![&context, flushGraphics];
        let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];

        let data: *mut u8 = msg_send![&bitmap, bitmapData];
        let stride: isize = msg_send![&bitmap, bytesPerRow];
        let stride = usize::try_from(stride).ok().filter(|stride| *stride >= side * 4)?;
        if data.is_null() {
            return None;
        }
        let drawn = std::slice::from_raw_parts(data, stride * side);
        Some(
            drawn
                .chunks_exact(stride)
                .flat_map(|row| &row[..side * 4])
                .copied()
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_is_drawn_as_premultiplied_pixels() {
        for path in ["/", "/no/such/file.txt"] {
            let pixels = pixels_for_path(Path::new(path), 64).expect(path);
            assert_eq!(pixels.len(), 64 * 64 * 4);
            let pixels = pixels.as_chunks::<4>().0;
            assert!(pixels.iter().any(|pixel| pixel[3] == 255), "{path} is blank");
            assert!(
                pixels
                    .iter()
                    .all(|pixel| pixel[..3].iter().all(|part| *part <= pixel[3]))
            );
        }
        assert!(pixels_for_path(Path::new("/no/such/file"), 64).is_none());
    }
}
