//! The icons apps have on this machine.

use std::path::Path;

/// The icon of the app at `path`, as a square with `side` pixels on each side: four bytes for each
/// pixel, as blue, green, red and alpha. `None` when the system can't give one. It reads the disk.
#[cfg(target_os = "macos")]
pub fn of_app(path: &Path, side: usize) -> Option<Vec<u8>> {
  use objc2::rc::autoreleasepool;
  use objc2_app_kit::NSWorkspace;
  use objc2_foundation::NSString;

  let path = path.to_str()?;
  // Frees the system's temporary objects now, also in a background thread.
  autoreleasepool(|_| {
    // The system has a generic one for an app without an icon.
    let icon = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path));
    draw(&icon, side)
  })
}

/// `image` as the pixels [`of_app`] gives.
#[cfg(target_os = "macos")]
fn draw(image: &objc2_app_kit::NSImage, side: usize) -> Option<Vec<u8>> {
  use objc2::AnyThread;
  use objc2_app_kit::{
    NSBitmapImageRep, NSCompositingOperation, NSDeviceRGBColorSpace, NSGraphicsContext,
    NSImageInterpolation,
  };
  use objc2_foundation::{NSPoint, NSRect, NSSize};

  let size = isize::try_from(side).ok()?;
  // SAFETY: with no planes given, the picture makes and owns its memory.
  let picture = unsafe {
    NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
      NSBitmapImageRep::alloc(),
      std::ptr::null_mut(),
      size,
      size,
      8,
      4,
      true,
      false,
      NSDeviceRGBColorSpace,
      size * 4,
      32,
    )
  }?;
  let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&picture)?;
  // The current context belongs to this thread.
  NSGraphicsContext::saveGraphicsState_class();
  NSGraphicsContext::setCurrentContext(Some(&context));
  context.setImageInterpolation(NSImageInterpolation::High);
  let whole = NSRect::new(
    NSPoint::new(0.0, 0.0),
    NSSize::new(side as f64, side as f64),
  );
  // An empty source means all of the image.
  image.drawInRect_fromRect_operation_fraction(
    whole,
    NSRect::ZERO,
    NSCompositingOperation::Copy,
    1.0,
  );
  context.flushGraphics();
  NSGraphicsContext::restoreGraphicsState_class();
  let data = picture.bitmapData();
  if data.is_null() {
    return None;
  }
  // SAFETY: the picture has `side` rows of `side` pixels, as asked for above, and outlives this.
  let mut pixels = unsafe { std::slice::from_raw_parts(data, side * side * 4) }.to_vec();
  pixels.as_chunks_mut().0.iter_mut().for_each(straighten);
  Some(pixels)
}

/// Turns a pixel with its colors multiplied by its alpha, as the system draws, into plain colors in
/// the other order.
#[cfg(target_os = "macos")]
fn straighten(pixel: &mut [u8; 4]) {
  let [red, green, blue, alpha] = *pixel;
  let plain = |color: u8| match alpha {
    0 => 0,
    _ => (u32::from(color) * 255 / u32::from(alpha)).min(255) as u8,
  };
  *pixel = [plain(blue), plain(green), plain(red), alpha];
}

#[cfg(not(target_os = "macos"))]
pub fn of_app(_: &Path, _: usize) -> Option<Vec<u8>> {
  None
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
  use super::*;

  #[test]
  fn an_app_has_an_icon_with_clear_corners() {
    let icon = of_app(Path::new("/System/Applications/Calculator.app"), 64).expect("an icon");
    assert_eq!(icon.len(), 64 * 64 * 4);
    let alpha = |x: usize, y: usize| icon[(y * 64 + x) * 4 + 3];
    assert_eq!(alpha(0, 0), 0);
    assert_eq!(alpha(32, 32), 255);
  }

  #[test]
  fn blue_comes_first() {
    use objc2::AnyThread;
    use objc2_app_kit::NSImage;
    use objc2_foundation::NSData;

    // A picture with one red pixel, as a BMP file.
    let mut file = b"BM".to_vec();
    for number in [
      58_u32,
      0,
      54,
      40,
      1,
      1,
      1 | 24 << 16,
      0,
      4,
      2835,
      2835,
      0,
      0,
    ] {
      file.extend(number.to_le_bytes());
    }
    file.extend([0, 0, 255, 0]);
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&file));
    let pixels = draw(&image.expect("a picture"), 1).expect("its pixels");
    let [blue, green, red, alpha] = pixels[..] else {
      panic!("one pixel, not {pixels:?}");
    };
    assert!(red > 200 && green < 80 && blue < 80, "{pixels:?}");
    assert_eq!(alpha, 255);
  }

  #[test]
  fn colors_are_told_from_their_alpha() {
    let mut pixel = [64, 0, 128, 128];
    straighten(&mut pixel);
    assert_eq!(pixel, [255, 0, 127, 128]);
    let mut clear = [0; 4];
    straighten(&mut clear);
    assert_eq!(clear, [0; 4]);
  }
}
