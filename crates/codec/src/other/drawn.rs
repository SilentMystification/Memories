//! SVG and PDF: drawings, which have no pixels of their own. They are drawn as large as a screen
//! can show them. Nothing that such a file names is opened, neither other files nor addresses.

use crate::image::{message, over_white, Error, Image};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{FontdbResolver, ImageHrefResolver, Options, Resolvers, Tree};
use std::sync::LazyLock;

/// The longest side in pixels.
const SIDE: f32 = 3000.0;

pub(super) fn is_svg(head: &[u8]) -> bool {
    // Packed ones can only be told by trying.
    if head.starts_with(&[0x1F, 0x8B, 8]) {
        return true;
    }
    let text = head
        .strip_prefix(b"\xEF\xBB\xBF")
        .unwrap_or(head)
        .trim_ascii_start();
    let has = |name: &[u8]| text.windows(name.len()).any(|part| part == name);
    text.starts_with(b"<") && (has(b"<svg") || has(b"<!DOCTYPE svg"))
}

pub(super) fn is_pdf(head: &[u8]) -> bool {
    head.starts_with(b"%PDF-")
}

fn open_svg(file: &[u8]) -> Result<Tree, Error> {
    // Looking for the fonts of the system takes long, so once, and only for a text.
    static FONTS: LazyLock<FontdbResolver> = LazyLock::new(FontdbResolver::system);
    let resolvers = Resolvers {
        image_href: ImageHrefResolver {
            resolve_string: Box::new(|_, _, _| None),
            ..Default::default()
        },
        font: &*FONTS,
    };
    Tree::from_data(file, &Options::default(), &resolvers).map_err(message)
}

/// How many pixels, and how much larger than it says.
fn scaled(width: f32, height: f32) -> Option<([u32; 2], f32)> {
    let scale = SIDE / width.max(height);
    let size = [width, height].map(|side| ((side * scale).round() as u32).max(1));
    (width > 0.0 && height > 0.0 && scale.is_finite() && scale > 0.0).then_some((size, scale))
}

pub(super) fn size_of_svg(file: &[u8]) -> Option<(u32, u32)> {
    let size = open_svg(file).ok()?.size();
    let ([width, height], _) = scaled(size.width(), size.height())?;
    Some((width, height))
}

pub(super) fn decode_svg(file: &[u8]) -> Result<Image, Error> {
    let tree = open_svg(file)?;
    let size = tree.size();
    let empty = || message("it has no size");
    let ([width, height], scale) = scaled(size.width(), size.height()).ok_or_else(empty)?;
    let mut pixels = Pixmap::new(width, height).ok_or_else(empty)?;
    pixels.fill(resvg::tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    Ok(Image {
        width,
        height,
        rgb: over_white::<4>(pixels.data()),
    })
}

fn open_pdf(file: &[u8]) -> Result<Pdf, Error> {
    // With a password, for example.
    Pdf::new(file.to_vec()).map_err(|error| Error::Decode(format!("{error:?}")))
}

pub(super) fn size_of_pdf(file: &[u8]) -> Option<(u32, u32)> {
    let pdf = open_pdf(file).ok()?;
    let (width, height) = pdf.pages().first()?.render_dimensions();
    let ([width, height], _) = scaled(width, height)?;
    Some((width, height))
}

/// The first page.
pub(super) fn decode_pdf(file: &[u8]) -> Result<Image, Error> {
    let pdf = open_pdf(file)?;
    let page = pdf.pages().first().ok_or_else(|| message("no pages"))?;
    let (width, height) = page.render_dimensions();
    let ([w, h], _) = scaled(width, height).ok_or_else(|| message("it has no size"))?;
    let settings = PixmapSettings {
        // A little more, so that nothing is lost when it is cut to whole pixels.
        x_scale: (w as f32 + 0.01) / width,
        y_scale: (h as f32 + 0.01) / height,
        bg_color: WHITE,
    };
    let (own, cache) = (InterpreterSettings::default(), RenderCache::new());
    let pixels = hayro::render(page, &cache, &own, &RenderSettings::default(), &settings);
    Ok(Image {
        width: pixels.width().into(),
        height: pixels.height().into(),
        rgb: over_white::<4>(pixels.data_as_u8_slice()),
    })
}
