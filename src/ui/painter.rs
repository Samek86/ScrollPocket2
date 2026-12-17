//! Painter: a small drawing toolkit over Direct2D + DirectWrite.
//!
//! All coordinates are DIPs relative to the island content's top-left corner;
//! they are scaled to the monitor's DPI so text stays crisp.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::UI::Composition::CompositionDrawingSurface;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL,
    D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_LINE_JOIN_ROUND,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1DeviceContext5,
    ID2D1LinearGradientBrush, ID2D1PathGeometry, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1SvgDocument,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_LINE_GAP_USAGE_DEFAULT, DWRITE_FONT_PROPERTY, DWRITE_FONT_PROPERTY_ID_FAMILY_NAME,
    DWRITE_FONT_PROPERTY_ID_FULL_NAME, DWRITE_FONT_PROPERTY_ID_WEIGHT,
    DWRITE_FONT_SIMULATIONS_NONE, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_HIT_TEST_METRICS,
    DWRITE_LINE_SPACING, DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_PIXEL_GEOMETRY_FLAT, DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, IDWriteFactory, IDWriteFactory3,
    IDWriteFactory5, IDWriteFontCollection, IDWriteFontSetBuilder,
    IDWriteInMemoryFontFileLoader, IDWriteRenderingParams, IDWriteTextFormat, IDWriteTextLayout,
    IDWriteTextLayout3,
};
use windows::Win32::System::WinRT::Composition::ICompositionDrawingSurfaceInterop;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, Result, w};

use crate::config::{Rgba, Theme};
use crate::layout::RectF;

/// Drawings are this many units wide and high.
const SVG_SIDE: f32 = 24.0;

const TEXT_FONT_FAMILY: &str = "Pretendard JP";
const PRETENDARD_JP_REGULAR: &[u8] = include_bytes!("../../res/fonts/PretendardJP-Regular.otf");
const PRETENDARD_JP_SEMIBOLD: &[u8] = include_bytes!("../../res/fonts/PretendardJP-SemiBold.otf");

/// The font file loader has to stay registered for as long as the collection
/// exists, so both live for the process. `OnceLock` also makes registration
/// happen once, no matter how many windows or text caches are created.
#[derive(Default)]
struct CustomFonts {
    _loader: Option<IDWriteInMemoryFontFileLoader>,
    collection: Option<IDWriteFontCollection>,
}

static CUSTOM_FONTS: OnceLock<CustomFonts> = OnceLock::new();

/// Grayscale antialiasing with a little more weight: the island draws on a
/// transparent surface, where ClearType cannot be used.
static TEXT_RENDERING_PARAMS: OnceLock<Option<IDWriteRenderingParams>> = OnceLock::new();

fn text_rendering_params(dwrite: &IDWriteFactory) -> Option<&'static IDWriteRenderingParams> {
    TEXT_RENDERING_PARAMS
        .get_or_init(|| unsafe {
            dwrite
                .CreateCustomRenderingParams(
                    1.8,
                    0.75,
                    1.0,
                    DWRITE_PIXEL_GEOMETRY_FLAT,
                    DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                )
                .ok()
        })
        .as_ref()
}

/// Text looks the same on every drawing surface, including the test one.
fn configure_text(ctx: &ID2D1DeviceContext, dwrite: &IDWriteFactory) {
    unsafe {
        ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        match text_rendering_params(dwrite) {
            Some(params) => ctx.SetTextRenderingParams(params),
            None => ctx.SetTextRenderingParams(None::<&IDWriteRenderingParams>),
        }
    }
}

fn add_embedded_font(
    dwrite: &IDWriteFactory,
    factory3: &IDWriteFactory3,
    builder: &IDWriteFontSetBuilder,
    loader: &IDWriteInMemoryFontFileLoader,
    bytes: &[u8],
    full_name: PCWSTR,
    weight: PCWSTR,
) -> Option<()> {
    unsafe {
        let file = loader
            .CreateInMemoryFontFileReference(
                dwrite,
                bytes.as_ptr().cast(),
                bytes.len().try_into().ok()?,
                None::<&windows::core::IUnknown>,
            )
            .ok()?;
        let face = factory3
            .CreateFontFaceReference(&file, 0, DWRITE_FONT_SIMULATIONS_NONE)
            .ok()?;
        // The SemiBold file calls its family "Pretendard JP SemiBold" in the
        // name table. Give both faces one family here so DirectWrite can choose
        // between their weights; the font files themselves stay untouched.
        let properties = [
            DWRITE_FONT_PROPERTY {
                propertyId: DWRITE_FONT_PROPERTY_ID_FAMILY_NAME,
                propertyValue: w!("Pretendard JP"),
                localeName: w!("en-US"),
            },
            DWRITE_FONT_PROPERTY {
                propertyId: DWRITE_FONT_PROPERTY_ID_FULL_NAME,
                propertyValue: full_name,
                localeName: w!("en-US"),
            },
            DWRITE_FONT_PROPERTY {
                propertyId: DWRITE_FONT_PROPERTY_ID_WEIGHT,
                propertyValue: weight,
                localeName: PCWSTR::null(),
            },
        ];
        builder.AddFontFaceReference(&face, &properties).ok()
    }
}

fn build_font_collection(
    dwrite: &IDWriteFactory,
    factory3: &IDWriteFactory3,
    loader: &IDWriteInMemoryFontFileLoader,
) -> Option<IDWriteFontCollection> {
    unsafe {
        let builder = factory3.CreateFontSetBuilder().ok()?;
        add_embedded_font(
            dwrite,
            factory3,
            &builder,
            loader,
            PRETENDARD_JP_REGULAR,
            w!("Pretendard JP"),
            w!("400"),
        )?;
        add_embedded_font(
            dwrite,
            factory3,
            &builder,
            loader,
            PRETENDARD_JP_SEMIBOLD,
            w!("Pretendard JP SemiBold"),
            w!("600"),
        )?;
        // Fallback needs system fonts in the collection used by the text
        // format; otherwise characters outside the subset can have no match.
        let system_fonts = factory3.GetSystemFontSet().ok()?;
        builder.AddFontSet(&system_fonts).ok()?;
        let font_set = builder.CreateFontSet().ok()?;
        let collection: IDWriteFontCollection = factory3
            .CreateFontCollectionFromFontSet(&font_set)
            .ok()?
            .cast()
            .ok()?;
        let family = HSTRING::from(TEXT_FONT_FAMILY);
        let mut index = 0;
        let mut exists = BOOL(0);
        collection
            .FindFamilyName(&family, &mut index, &mut exists)
            .ok()?;
        exists.as_bool().then_some(collection)
    }
}

fn load_custom_fonts(dwrite: &IDWriteFactory) -> CustomFonts {
    let mut fonts = CustomFonts::default();
    unsafe {
        let Ok(factory3) = dwrite.cast::<IDWriteFactory3>() else {
            return fonts;
        };
        // The in-memory loader is an IDWriteFactory5 feature.
        let Ok(factory5) = dwrite.cast::<IDWriteFactory5>() else {
            return fonts;
        };
        let Ok(loader) = factory5.CreateInMemoryFontFileLoader() else {
            return fonts;
        };
        if dwrite.RegisterFontFileLoader(&loader).is_err() {
            return fonts;
        }
        fonts._loader = Some(loader.clone());
        fonts.collection = build_font_collection(dwrite, &factory3, &loader);
    }
    fonts
}

fn custom_font_collection(dwrite: &IDWriteFactory) -> Option<&'static IDWriteFontCollection> {
    CUSTOM_FONTS
        .get_or_init(|| load_custom_fonts(dwrite))
        .collection
        .as_ref()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub weight: u16,
    pub color: Rgba,
    pub align: Align,
    /// Single line with "…" when too long; otherwise wraps.
    pub ellipsis: bool,
    /// Monospaced digits (times, counters).
    pub mono: bool,
    /// Ignore the app-wide text size (bodies with their own size setting,
    /// such as sticky notes and the memo editor).
    pub unscaled: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            size: 13.0,
            weight: 400,
            color: Rgba(0xFF, 0xFF, 0xFF, 0xFF),
            align: Align::Left,
            ellipsis: true,
            mono: false,
            unscaled: false,
        }
    }

}

/// The app-wide text size as a multiplier (milli-units), set from config.
/// 1000 is the size every panel was designed at.
static TEXT_SCALE_MILLI: AtomicU32 = AtomicU32::new(1000);

pub fn set_text_scale(scale: f32) {
    let scale = if scale.is_finite() { scale.clamp(0.5, 2.0) } else { 1.0 };
    TEXT_SCALE_MILLI.store((scale * 1000.0).round() as u32, Ordering::Relaxed);
}

pub fn text_scale() -> f32 {
    TEXT_SCALE_MILLI.load(Ordering::Relaxed) as f32 / 1000.0
}

/// The multiplier for one text size: big display numerals (clock, timer)
/// take only half of it so they stay inside their fixed frames.
pub fn effective_text_scale(size: f32, scale: f32) -> f32 {
    if size >= 24.0 { 1.0 + (scale - 1.0) * 0.5 } else { scale }
}

/// A list row height that follows the app-wide text size.
pub fn scaled_row(base: f32) -> f32 {
    base * text_scale()
}

impl TextStyle {
    fn scaled_size(&self) -> f32 {
        if self.unscaled {
            self.size
        } else {
            self.size * effective_text_scale(self.size, text_scale())
        }
    }
}

/// Horizontal breathing room on each side of an auto-width label button.
pub const LABEL_BUTTON_PAD_X: f32 = 10.0;
/// The icon column reserved by an icon+label button.
pub const LABEL_BUTTON_ICON_SLOT: f32 = 18.0;
/// Space between the icon column and the label.
pub const LABEL_BUTTON_ICON_GAP: f32 = 6.0;

/// Pure width math for a pill button: the text, padding, and an optional
/// icon column. `text_width` is what [`Painter::text_width`] returned.
pub fn label_button_width(text_width: f32, icon: bool) -> f32 {
    label_button_width_padded(text_width, LABEL_BUTTON_PAD_X, icon)
}

/// [`label_button_width`] with the horizontal padding chosen by the caller.
pub fn label_button_width_padded(text_width: f32, pad_x: f32, icon: bool) -> f32 {
    text_width.max(0.0).ceil()
        + 2.0 * pad_x
        + if icon {
            LABEL_BUTTON_ICON_SLOT + LABEL_BUTTON_ICON_GAP
        } else {
            0.0
        }
}

/// [`label_button_width_padded`] for `label` in `style`.
pub fn label_button_width_for(
    p: &Painter,
    label: &str,
    style: &TextStyle,
    pad_x: f32,
    icon: bool,
) -> f32 {
    label_button_width_padded(p.text_width(label, style), pad_x, icon)
}

/// Widest an inner tab/chip may grow, in DIPs. This is a fixed layout cap:
/// the measured text already follows the app-wide text size, so scaling the
/// cap as well would let large-text tabs grow well past the intended limit.
pub const TAB_CHIP_MAX_W: f32 = 150.0;
/// Extra room beyond the measured text and padding. DirectWrite can trim a
/// label whose layout is only a fraction of a DIP too narrow, turning a
/// short name such as "Todo" into "To…" when the selected (semibold) style
/// is wider than the style that was measured.
const TAB_CHIP_TEXT_SLACK: f32 = 2.0;

/// Pure width math for an inner tab/chip from an already-measured label.
pub fn tab_chip_width_for_text(text_width: f32, pad_x: f32, min_w: f32) -> f32 {
    let min_w = min_w.clamp(0.0, TAB_CHIP_MAX_W);
    (text_width.max(0.0).ceil() + 2.0 * pad_x.max(0.0) + TAB_CHIP_TEXT_SLACK)
        .clamp(min_w, TAB_CHIP_MAX_W)
}

/// Width for an inner tab/chip labelled `label`.
///
/// The label is measured in the widest style it can be rendered in: inner
/// tabs switch to semibold when selected, so measuring the regular style
/// under-sizes the chip and the selected label gets ellipsised.
pub fn tab_chip_width_for(
    p: &Painter,
    label: &str,
    style: &TextStyle,
    pad_x: f32,
    min_w: f32,
) -> f32 {
    let widest = TextStyle {
        weight: style.weight.max(600),
        ..*style
    };
    tab_chip_width_for_text(p.text_width(label, &widest), pad_x, min_w)
}

/// X of a row's first inline action icon: just after `measured` text, capped
/// at `available`, the text width that leaves room for the icons.
pub fn inline_icon_x(text_x: f32, measured: f32, available: f32, gap: f32) -> f32 {
    text_x + measured.max(0.0).min(available.max(0.0)) + gap
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]

enum Family {
    Text,
    Icon,
    /// The other icon font (MDL2 when Fluent is primary), for a glyph the
    /// primary font does not have.
    IconAlt,
    Mono,
}

#[derive(Clone, Copy)]
struct FontFamilies {
    text: &'static str,
    icon: &'static str,
    icon_alt: &'static str,
}

/// Text formats are cached by (size, weight, family, align, single line).
/// Short strings' layouts are cached too: the desktop clock's numerals
/// and date, tab labels and list rows redraw the same text many times a
/// second, and `DrawText` would shape it again every time. Long text
/// (memo bodies, clipboard previews) is never kept.
#[derive(Default)]
pub struct TextCache {
    formats: RefCell<HashMap<(u32, u16, Family, Align, bool), IDWriteTextFormat>>,
    layouts: RefCell<
        HashMap<(String, u32, u16, Family, Align, bool, u32, u32), IDWriteTextLayout>,
    >,
    families: RefCell<Option<FontFamilies>>,
    /// Icon glyphs resolved against the installed icon fonts: the glyph
    /// and family to actually draw (see `choose_icon`).
    icons: RefCell<HashMap<char, (char, Family)>>,
}

/// Longest string whose layout is cached, and how many are kept before
/// the cache is emptied (bounded, like every other cache here).
const LAYOUT_CACHE_TEXT_MAX: usize = 128;
const LAYOUT_CACHE_MAX: usize = 512;

fn layout_cacheable(s: &str) -> bool {
    !s.is_empty() && s.len() <= LAYOUT_CACHE_TEXT_MAX
}

impl TextCache {
    fn families(&self, dwrite: &IDWriteFactory) -> FontFamilies {
        if let Some(families) = *self.families.borrow() {
            return families;
        }
        let preferred = FontFamilies {
            text: "Segoe UI Variable Text",
            icon: "Segoe Fluent Icons",
            icon_alt: "Segoe MDL2 Assets",
        };
        let families = unsafe {
            let mut collection = None;
            match dwrite.GetSystemFontCollection(&mut collection, false) {
                Ok(()) => match collection {
                    Some(collection) => {
                        let fluent = family_installed(&collection, preferred.icon);
                        let mdl2 = family_installed(&collection, preferred.icon_alt);
                        // Fluent first where it exists, MDL2 on a PC
                        // without it; the other stays as the per-glyph
                        // fallback when both are installed.
                        let (icon, icon_alt) = if fluent {
                            (
                                preferred.icon,
                                if mdl2 { preferred.icon_alt } else { preferred.icon },
                            )
                        } else {
                            (preferred.icon_alt, preferred.icon_alt)
                        };
                        FontFamilies {
                            text: installed_family(&collection, preferred.text, "Segoe UI"),
                            icon,
                            icon_alt,
                        }
                    }
                    None => preferred,
                },
                Err(_) => preferred,
            }
        };
        *self.families.borrow_mut() = Some(families);
        families
    }

    /// The glyph and icon family to draw for `glyph` on this PC, cached:
    /// a glyph the primary icon font lacks (the folder E8B7 on an
    /// MDL2-only PC drew as □ in captures) falls back to the other icon
    /// font, then to a substitute glyph both fonts carry.
    fn resolve_icon(&self, dwrite: &IDWriteFactory, glyph: char) -> (char, Family) {
        if let Some(found) = self.icons.borrow().get(&glyph) {
            return *found;
        }
        let families = self.families(dwrite);
        let chosen = choose_icon(glyph, families.icon == "Segoe MDL2 Assets", |ch, alt| {
            family_has_char(
                dwrite,
                if alt { families.icon_alt } else { families.icon },
                ch,
            )
        });
        self.icons.borrow_mut().insert(glyph, chosen);
        chosen
    }
}

/// A substitute for a glyph some icon fonts do not carry, in the same
/// icon set: Folder (E8B7) is missing from the MDL2 Assets on PCs
/// without Segoe Fluent Icons, while FolderOpen (E838) is in both.
/// MDL2 does carry an E8B7, but it is a different picture (a page
/// outline, the □ in captures), so on an MDL2-primary PC the folder
/// substitute is used even though `HasCharacter` says yes.
fn substitute_glyph(glyph: char) -> Option<char> {
    match glyph {
        '\u{E8B7}' => Some('\u{E838}'),
        _ => None,
    }
}

/// Which glyph and family to draw: the glyph in the primary icon font,
/// else the same glyph in the alternate font, else the substitute in
/// either. When nothing has it, the original in the primary font, as
/// before. `has(ch, alt)` says whether that font carries `ch`.
fn choose_icon(
    glyph: char,
    primary_is_mdl2: bool,
    has: impl Fn(char, bool) -> bool,
) -> (char, Family) {
    if primary_is_mdl2
        && let Some(substitute) = substitute_glyph(glyph)
        && has(substitute, false)
    {
        return (substitute, Family::Icon);
    }
    if has(glyph, false) {
        return (glyph, Family::Icon);
    }
    if has(glyph, true) {
        return (glyph, Family::IconAlt);
    }
    if let Some(substitute) = substitute_glyph(glyph) {
        if has(substitute, false) {
            return (substitute, Family::Icon);
        }
        if has(substitute, true) {
            return (substitute, Family::IconAlt);
        }
    }
    (glyph, Family::Icon)
}

/// Whether the installed `family` carries `ch`. Any failure reads as
/// "no", so `choose_icon` keeps the original glyph in the primary font.
fn family_has_char(dwrite: &IDWriteFactory, family: &str, ch: char) -> bool {
    unsafe {
        let mut collection = None;
        if dwrite.GetSystemFontCollection(&mut collection, false).is_err() {
            return false;
        }
        let Some(collection) = collection else {
            return false;
        };
        let name = HSTRING::from(family);
        let (mut index, mut exists) = (0, BOOL(0));
        if collection
            .FindFamilyName(&name, &mut index, &mut exists)
            .is_err()
            || !exists.as_bool()
        {
            return false;
        }
        let Ok(family) = collection.GetFontFamily(index) else {
            return false;
        };
        let Ok(font) = family.GetFirstMatchingFont(
            DWRITE_FONT_WEIGHT(400),
            DWRITE_FONT_STRETCH_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
        ) else {
            return false;
        };
        font.HasCharacter(ch as u32)
            .is_ok_and(|has| has.as_bool())
    }
}

fn family_installed(collection: &IDWriteFontCollection, name: &str) -> bool {
    let name = HSTRING::from(name);
    let mut index = 0;
    let mut exists = BOOL(0);
    unsafe {
        collection
            .FindFamilyName(&name, &mut index, &mut exists)
            .is_ok()
            && exists.as_bool()
    }
}

/// `preferred` when this PC has it, otherwise `fallback`.
fn installed_family(
    collection: &IDWriteFontCollection,
    preferred: &'static str,
    fallback: &'static str,
) -> &'static str {
    if family_installed(collection, preferred) {
        preferred
    } else {
        fallback
    }
}

fn d2d_color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.0 as f32 / 255.0,
        g: c.1 as f32 / 255.0,
        b: c.2 as f32 / 255.0,
        a: c.3 as f32 / 255.0,
    }
}

fn d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

/// One run of a rich text layout: text plus the formatting the sticky body
/// and other rich surfaces need. The painter owns nothing here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RichRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
}

impl RichRun {
    pub fn new(text: impl Into<String>) -> RichRun {
        RichRun {
            text: text.into(),
            ..RichRun::default()
        }
    }
}

/// Width and height of `layout` in DIPs.
pub fn layout_metrics(layout: &IDWriteTextLayout) -> (f32, f32) {
    let mut metrics = DWRITE_TEXT_METRICS::default();
    match unsafe { layout.GetMetrics(&mut metrics) } {
        Ok(()) => (metrics.widthIncludingTrailingWhitespace, metrics.height),
        Err(_) => (0.0, 0.0),
    }
}

/// The text position nearest a point of a layout, in UTF-16 code units.
pub fn layout_hit_test(layout: &IDWriteTextLayout, x: f32, y: f32) -> Option<u32> {
    let (mut trailing, mut inside, mut metrics) =
        (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
    unsafe { layout.HitTestPoint(x, y, &mut trailing, &mut inside, &mut metrics) }.ok()?;
    Some(metrics.textPosition + if trailing.as_bool() { metrics.length } else { 0 })
}

/// The caret rectangle for a UTF-16 text position in a layout.
pub fn layout_caret_rect(layout: &IDWriteTextLayout, position: u32) -> Option<RectF> {
    let (mut x, mut y, mut metrics) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
    unsafe { layout.HitTestTextPosition(position, false, &mut x, &mut y, &mut metrics) }.ok()?;
    Some(RectF {
        x,
        y,
        w: 1.5,
        h: metrics.height,
    })
}

/// One rectangle per line fragment of a UTF-16 range in a layout.
pub fn layout_range_rects(layout: &IDWriteTextLayout, from: u32, to: u32) -> Vec<RectF> {
    if to <= from {
        return Vec::new();
    }
    let mut count = 0u32;
    let _ = unsafe {
        layout.HitTestTextRange(from, to - from, 0.0, 0.0, None, &mut count)
    };
    if count == 0 {
        return Vec::new();
    }
    let mut found = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
    let mut actual = 0u32;
    if unsafe {
        layout.HitTestTextRange(from, to - from, 0.0, 0.0, Some(&mut found), &mut actual)
    }
    .is_err()
    {
        return Vec::new();
    }
    found
        .iter()
        .take(actual as usize)
        .map(|m| RectF {
            x: m.left,
            y: m.top,
            w: m.width.max(2.0),
            h: m.height,
        })
        .collect()
}

pub struct Painter<'a> {
    pub ctx: ID2D1DeviceContext,
    pub theme: &'a Theme,
    dwrite: &'a IDWriteFactory,
    cache: &'a TextCache,
    brush: ID2D1SolidColorBrush,
}

/// Sets `ctx` up for DIPs at `scale`. The surface may be an atlas: `offset`
/// (pixels) is where ours starts, another place each time. The scale is in the
/// transform, not the DPI: there Direct2D rounds text to whole DIPs of the
/// atlas, and it would shake from one frame to the next.
fn place(ctx: &ID2D1DeviceContext, scale: f32, offset: POINT) {
    unsafe {
        ctx.SetDpi(96.0, 96.0);
        ctx.SetTransform(&Matrix3x2 {
            m11: scale,
            m12: 0.0,
            m21: 0.0,
            m22: scale,
            m31: offset.x as f32,
            m32: offset.y as f32,
        });
    }
}

/// Aligns a text origin to a device pixel without changing its layout size.
fn snap_text_origin(ctx: &ID2D1DeviceContext, x: f32, y: f32) -> Vector2 {
    unsafe {
        let mut t = Matrix3x2::default();
        ctx.GetTransform(&mut t);
        Vector2 {
            x: (x * t.m11).round() / t.m11,
            y: (y * t.m22).round() / t.m22,
        }
    }
}

/// Begins drawing on a composition surface, runs `f`, ends drawing.
/// The surface is cleared to transparent first.
pub fn draw_on<F: FnOnce(&mut Painter)>(
    surface: &CompositionDrawingSurface,
    dwrite: &IDWriteFactory,
    cache: &TextCache,
    theme: &Theme,
    scale: f32,
    f: F,
) -> Result<()> {
    draw_on_region(surface, dwrite, cache, theme, scale, None, f)
}

/// Like `draw_on`, but only `region` (DIPs, in surface coordinates) is
/// updated. The caller must repaint every pixel in the region: the
/// previous contents there are not guaranteed to survive `BeginDraw`.
/// Drawing is clipped to the region, so the rest of the surface is left
/// exactly as it was. This is what lets a pen stroke appear segment by
/// segment without repainting a whole pinned capture on every mouse move.
pub fn draw_on_region<F: FnOnce(&mut Painter)>(
    surface: &CompositionDrawingSurface,
    dwrite: &IDWriteFactory,
    cache: &TextCache,
    theme: &Theme,
    scale: f32,
    region: Option<RectF>,
    f: F,
) -> Result<()> {
    unsafe {
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        let update = region.map(|r| RECT {
            left: (r.x * scale).floor() as i32,
            top: (r.y * scale).floor() as i32,
            right: ((r.x + r.w) * scale).ceil() as i32,
            bottom: ((r.y + r.h) * scale).ceil() as i32,
        });
        let mut offset = POINT::default();
        let ctx: ID2D1DeviceContext =
            interop.BeginDraw(update.as_ref().map(|rect| rect as *const RECT), &mut offset)?;
        // The offset names the update rectangle's top-left corner in the
        // atlas, so surface coordinates shift by the rectangle's origin.
        if let Some(rect) = update {
            offset.x -= rect.left;
            offset.y -= rect.top;
        }
        place(&ctx, scale, offset);
        configure_text(&ctx, dwrite);
        ctx.Clear(Some(&D2D1_COLOR_F::default()));
        let brush = ctx.CreateSolidColorBrush(&d2d_color(theme.text), None)?;
        let mut p = Painter {
            ctx,
            theme,
            dwrite,
            cache,
            brush,
        };
        if let Some(rect) = update {
            // Clip to the snapped update rectangle, not the fractional
            // region asked for: the pixels between the two were cleared
            // above, and clipping them out would leave them transparent
            // (a dark fringe along the patch edge).
            let snapped = RectF {
                x: rect.left as f32 / scale,
                y: rect.top as f32 / scale,
                w: (rect.right - rect.left) as f32 / scale,
                h: (rect.bottom - rect.top) as f32 / scale,
            };
            p.push_clip(snapped);
            f(&mut p);
            p.pop_clip();
        } else {
            f(&mut p);
        }
        interop.EndDraw()
    }
}

impl Painter<'_> {
    fn set(&self, c: Rgba) {
        unsafe { self.brush.SetColor(&d2d_color(c)) }
    }

    fn format(
        &self,
        size: f32,
        weight: u16,
        fam: Family,
        align: Align,
        single: bool,
    ) -> Option<IDWriteTextFormat> {
        let key = ((size * 10.0) as u32, weight, fam, align, single);
        if let Some(f) = self.cache.formats.borrow().get(&key) {
            return Some(f.clone());
        }
        let families = self.cache.families(self.dwrite);
        let custom = if fam == Family::Text {
            custom_font_collection(self.dwrite)
        } else {
            None
        };
        let (family, collection, format_weight) = match fam {
            Family::Text if custom.is_some() => (
                HSTRING::from(TEXT_FONT_FAMILY),
                custom,
                if weight <= 500 { 400 } else { 600 },
            ),
            Family::Text => (HSTRING::from(families.text), None, weight),
            Family::Icon => (HSTRING::from(families.icon), None, weight),
            Family::IconAlt => (HSTRING::from(families.icon_alt), None, weight),
            Family::Mono => (HSTRING::from("Consolas"), None, weight),
        };
        unsafe {
            let mut format = self.dwrite.CreateTextFormat(
                &family,
                collection,
                DWRITE_FONT_WEIGHT(format_weight as i32),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            );
            // A custom collection must never cost us text: fall back to the
            // same system family and weight resolution as before.
            if format.is_err() && custom.is_some() {
                let fallback = HSTRING::from(families.text);
                format = self.dwrite.CreateTextFormat(
                    &fallback,
                    None,
                    DWRITE_FONT_WEIGHT(weight as i32),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("en-us"),
                );
            }
            let f = format.ok()?;
            let _ = f.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            if single {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                if let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(&f) {
                    let trim = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        ..Default::default()
                    };
                    let _ = f.SetTrimming(&trim, &sign);
                }
            } else {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            }
            self.cache.formats.borrow_mut().insert(key, f.clone());
            Some(f)
        }
    }

    pub fn round_rect(&mut self, r: RectF, radius: f32, c: Rgba) {
        self.set(c);
        let rr = D2D1_ROUNDED_RECT {
            rect: d2d_rect(r),
            radiusX: radius,
            radiusY: radius,
        };
        unsafe { self.ctx.FillRoundedRectangle(&rr, &self.brush) }
    }

    /// The outline of a rounded rectangle, `width` DIPs, centred on its edge.
    pub fn round_rect_stroke(&mut self, r: RectF, radius: f32, width: f32, c: Rgba) {
        self.set(c);
        let rr = D2D1_ROUNDED_RECT {
            rect: d2d_rect(r),
            radiusX: radius,
            radiusY: radius,
        };
        unsafe { self.ctx.DrawRoundedRectangle(&rr, &self.brush, width, None) }
    }

    /// A circular arc from `from_deg` to `to_deg` clockwise (y points down),
    /// `width` DIPs, with round caps.
    pub fn arc(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        from_deg: f32,
        to_deg: f32,
        width: f32,
        c: Rgba,
    ) {
        if radius <= 0.0 || to_deg <= from_deg {
            return;
        }
        let point = |deg: f32| {
            let a = deg.to_radians();
            Vector2 {
                x: cx + radius * a.cos(),
                y: cy + radius * a.sin(),
            }
        };
        unsafe {
            let Ok(factory) = self.ctx.GetFactory() else {
                return;
            };
            let Ok(geo) = factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geo.Open() else {
                return;
            };
            sink.BeginFigure(point(from_deg), D2D1_FIGURE_BEGIN_HOLLOW);
            let arc = D2D1_ARC_SEGMENT {
                point: point(to_deg),
                size: D2D_SIZE_F {
                    width: radius,
                    height: radius,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            };
            sink.AddArc(&arc);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_err() {
                return;
            }
            self.set(c);
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                ..Default::default()
            };
            let style = factory.CreateStrokeStyle(&props, None).ok();
            self.ctx.DrawGeometry(&geo, &self.brush, width, style.as_ref());
        }
    }

    /// Clips drawing to `r` until `pop_clip`.
    pub fn push_clip(&mut self, r: RectF) {
        unsafe {
            self.ctx
                .PushAxisAlignedClip(&d2d_rect(r), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE)
        }
    }

    pub fn pop_clip(&mut self) {
        unsafe { self.ctx.PopAxisAlignedClip() }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, c: Rgba) {
        self.set(c);
        let e = D2D1_ELLIPSE {
            point: Vector2 { x: cx, y: cy },
            radiusX: radius,
            radiusY: radius,
        };
        unsafe { self.ctx.FillEllipse(&e, &self.brush) }
    }

    pub fn text(&mut self, s: &str, r: RectF, st: &TextStyle) {
        let fam = if st.mono { Family::Mono } else { Family::Text };
        self.draw_string(
            s,
            r,
            st.scaled_size(),
            st.weight,
            fam,
            st.align,
            st.ellipsis,
            st.color,
        );
    }

    /// The width `s` takes in style `st` (DIPs), on one line.
    pub fn text_width(&self, s: &str, st: &TextStyle) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        let fam = if st.mono { Family::Mono } else { Family::Text };
        let Some(f) = self.format(st.scaled_size(), st.weight, fam, Align::Left, true) else {
            return 0.0;
        };
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let Ok(layout) = self
                .dwrite
                .CreateTextLayout(&wide, &f, f32::MAX, st.scaled_size() * 2.0)
            else {
                return 0.0;
            };
            let mut m = windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
            match layout.GetMetrics(&mut m) {
                Ok(()) => m.widthIncludingTrailingWhitespace,
                Err(_) => 0.0,
            }
        }
    }
    /// Width and height of `s` wrapped at `w` (DIPs), from the top down.
    pub fn wrapped_size(&self, s: &str, w: f32, st: &TextStyle) -> (f32, f32) {
        if s.is_empty() {
            return (0.0, 0.0);
        }
        let fam = if st.mono { Family::Mono } else { Family::Text };
        let Some(f) = self.format(st.scaled_size(), st.weight, fam, Align::Left, false) else {
            return (0.0, 0.0);
        };
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let Ok(layout) = self
                .dwrite
                .CreateTextLayout(&wide, &f, w.max(1.0), 1_000_000.0)
            else {
                return (0.0, 0.0);
            };
            let mut m = windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
            match layout.GetMetrics(&mut m) {
                Ok(()) => (m.widthIncludingTrailingWhitespace, m.height),
                Err(_) => (0.0, 0.0),
            }
        }
    }

    /// One line that never wraps, as wide as the text: for fields that
    /// scroll sideways instead of folding.
    pub fn line(&self, s: &str, st: &TextStyle) -> Option<IDWriteTextLayout> {
        let fam = if st.mono { Family::Mono } else { Family::Text };
        let f = self.format(st.scaled_size(), st.weight, fam, Align::Left, true)?;
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let layout = self
                .dwrite
                .CreateTextLayout(&wide, &f, f32::MAX, st.scaled_size() * 2.0)
                .ok()?;
            layout
                .SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)
                .ok()?;
            Some(layout)
        }
    }

    /// Text of several lines, `w` wide, from the top down.
    pub fn lines(&self, s: &str, w: f32, st: &TextStyle) -> Option<IDWriteTextLayout> {
        let fam = if st.mono { Family::Mono } else { Family::Text };
        let f = self.format(st.scaled_size(), st.weight, fam, Align::Left, false)?;
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let layout = self.dwrite.CreateTextLayout(&wide, &f, w, 0.0).ok()?;
            layout
                .SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)
                .ok()?;
            Some(layout)
        }
    }

    /// A wrapped layout of formatted runs, for the sticky body and other
    /// rich text. Line height is about 1.35 times the font size.
    pub fn rich_layout(&self, runs: &[RichRun], w: f32, st: &TextStyle) -> Option<IDWriteTextLayout> {
        let text: String = runs.iter().map(|run| run.text.as_str()).collect();
        let fam = if st.mono { Family::Mono } else { Family::Text };
        let format = self.format(st.scaled_size(), st.weight, fam, st.align, false)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self
                .dwrite
                .CreateTextLayout(&wide, &format, w.max(1.0), 1_000_000.0)
                .ok()?;
            layout
                .SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)
                .ok()?;
            if let Ok(layout3) = layout.cast::<IDWriteTextLayout3>() {
                let spacing = DWRITE_LINE_SPACING {
                    method: DWRITE_LINE_SPACING_METHOD_UNIFORM,
                    height: st.scaled_size() * 1.35,
                    baseline: st.scaled_size() * 1.12,
                    leadingBefore: 0.0,
                    fontLineGapUsage: DWRITE_FONT_LINE_GAP_USAGE_DEFAULT,
                };
                let _ = layout3.SetLineSpacing(&spacing);
            }
            let mut at = 0u32;
            for run in runs {
                let len = run.text.encode_utf16().count() as u32;
                if len == 0 {
                    continue;
                }
                let range = DWRITE_TEXT_RANGE {
                    startPosition: at,
                    length: len,
                };
                if run.bold {
                    let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT(700), range);
                }
                if run.italic {
                    let _ = layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range);
                }
                if run.underline {
                    let _ = layout.SetUnderline(true, range);
                }
                if run.strikethrough {
                    let _ = layout.SetStrikethrough(true, range);
                }
                at += len;
            }
            Some(layout)
        }
    }

    /// The text position nearest a point of `layout` (UTF-16 code units).
    pub fn hit_test(&self, layout: &IDWriteTextLayout, x: f32, y: f32) -> Option<u32> {
        layout_hit_test(layout, x, y)
    }

    /// The caret rectangle for a UTF-16 text position of `layout`.
    pub fn caret_rect(&self, layout: &IDWriteTextLayout, position: u32) -> Option<RectF> {
        layout_caret_rect(layout, position)
    }

    /// Selection rectangles for a UTF-16 range of `layout`.
    pub fn selection_rects(&self, layout: &IDWriteTextLayout, from: u32, to: u32) -> Vec<RectF> {
        layout_range_rects(layout, from, to)
    }

    pub fn draw_lines(&mut self, lines: &IDWriteTextLayout, x: f32, y: f32, c: Rgba) {
        self.set(c);
        let at = snap_text_origin(&self.ctx, x, y);
        unsafe {
            self.ctx.DrawTextLayout(
                at,
                lines,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            )
        }
    }

    /// A Segoe Fluent Icons glyph centred in `r`. A glyph this PC's icon
    /// font does not carry is drawn from the fallback font or as its
    /// substitute (see `TextCache::resolve_icon`), never as □.
    pub fn icon(&mut self, glyph: char, r: RectF, size: f32, c: Rgba) {
        let (glyph, family) = self.cache.resolve_icon(self.dwrite, glyph);
        let mut buf = [0u8; 4];
        self.draw_string(
            glyph.encode_utf8(&mut buf),
            r,
            size,
            400,
            family,
            Align::Center,
            true,
            c,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_string(
        &mut self,
        s: &str,
        r: RectF,
        size: f32,
        weight: u16,
        fam: Family,
        align: Align,
        single: bool,
        c: Rgba,
    ) {
        let Some(f) = self.format(size, weight, fam, align, single) else {
            return;
        };
        let at = snap_text_origin(&self.ctx, r.x, r.y);
        let r = RectF { x: at.x, y: at.y, ..r };
        self.set(c);
        if layout_cacheable(s) {
            let key = (
                s.to_string(),
                size.to_bits(),
                weight,
                fam,
                align,
                single,
                r.w.to_bits(),
                r.h.to_bits(),
            );
            let cached = self.cache.layouts.borrow().get(&key).cloned();
            let layout = match cached {
                Some(layout) => Some(layout),
                None => {
                    let wide: Vec<u16> = s.encode_utf16().collect();
                    let made = unsafe {
                        self.dwrite
                            .CreateTextLayout(&wide, &f, r.w.max(0.0), r.h.max(0.0))
                            .ok()
                    };
                    if let Some(layout) = &made {
                        let mut layouts = self.cache.layouts.borrow_mut();
                        if layouts.len() >= LAYOUT_CACHE_MAX {
                            layouts.clear();
                        }
                        layouts.insert(key, layout.clone());
                    }
                    made
                }
            };
            if let Some(layout) = layout {
                unsafe {
                    self.ctx.DrawTextLayout(
                        at,
                        &layout,
                        &self.brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
                return;
            }
        }
        let wide = HSTRING::from(s);
        unsafe {
            self.ctx.DrawText(
                &wide,
                &f,
                &d2d_rect(r),
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Draws an icon bitmap at its own pixel size, centred in `r` and on
    /// whole device pixels, so its pixels land 1:1 (fetch it at the size
    /// it will show; see `icons::native_icon_px`).
    pub fn crisp_image(&mut self, bmp: &ID2D1Bitmap1, r: RectF) {
        unsafe {
            let mut t = Matrix3x2::default();
            self.ctx.GetTransform(&mut t);
            let px = bmp.GetPixelSize();
            let r = r.centred_pixels(px.width, px.height, t.m11);
            let _ = self.ctx.DrawBitmap(
                bmp,
                Some(&d2d_rect(r)),
                1.0,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                None,
                None,
            );
        }
    }

    /// Draws a bitmap scaled to exactly `r`.
    pub fn scaled_image(&mut self, bmp: &ID2D1Bitmap1, r: RectF) {
        unsafe {
            let _ = self.ctx.DrawBitmap(
                bmp,
                Some(&d2d_rect(r)),
                1.0,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                None,
                None,
            );
        }
    }

    /// Draws a bitmap scaled to fill `r`, with rounded corners.
    pub fn image(&mut self, bmp: &ID2D1Bitmap1, r: RectF, radius: f32) {
        unsafe {
            let size = bmp.GetSize();
            if size.width <= 0.0 || size.height <= 0.0 {
                return;
            }
            let Ok(brush) = self.ctx.CreateBitmapBrush(bmp, None, None) else {
                return;
            };
            // Cover: scale evenly to fill `r`, centred, cropping the overflow.
            let s = (r.w / size.width).max(r.h / size.height);
            let (dx, dy) = ((r.w - size.width * s) / 2.0, (r.h - size.height * s) / 2.0);
            brush.SetTransform(
                &(Matrix3x2 {
                    m11: s,
                    m12: 0.0,
                    m21: 0.0,
                    m22: s,
                    m31: r.x + dx,
                    m32: r.y + dy,
                }),
            );
            let rr = D2D1_ROUNDED_RECT {
                rect: d2d_rect(r),
                radiusX: radius,
                radiusY: radius,
            };
            self.ctx.FillRoundedRectangle(&rr, &brush);
        }
    }

    /// A path through `pts`: filled and closed, or stroked open with round
    /// caps and joins.
    fn geometry(&self, pts: &[Vector2], fill: bool) -> Option<ID2D1PathGeometry> {
        if pts.len() < 2 {
            return None;
        }
        unsafe {
            let geo = self.ctx.GetFactory().ok()?.CreatePathGeometry().ok()?;
            let sink = geo.Open().ok()?;
            let begin = if fill {
                D2D1_FIGURE_BEGIN_FILLED
            } else {
                D2D1_FIGURE_BEGIN_HOLLOW
            };
            sink.BeginFigure(pts[0], begin);
            sink.AddLines(&pts[1..]);
            sink.EndFigure(if fill {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            sink.Close().ok()?;
            Some(geo)
        }
    }

    fn path(&mut self, pts: &[Vector2], fill: bool, width: f32, c: Rgba) {
        let Some(geo) = self.geometry(pts, fill) else {
            return;
        };
        self.set(c);
        unsafe {
            let Ok(factory) = self.ctx.GetFactory() else {
                return;
            };
            if fill {
                self.ctx.FillGeometry(&geo, &self.brush, None);
                return;
            }
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                ..Default::default()
            };
            let style = factory.CreateStrokeStyle(&props, None).ok();
            self.ctx
                .DrawGeometry(&geo, &self.brush, width, style.as_ref());
        }
    }

    pub fn fill_polygon(&mut self, pts: &[Vector2], c: Rgba) {
        self.path(pts, true, 0.0, c);
    }

    /// A round-capped line (or polyline).
    pub fn stroke(&mut self, pts: &[Vector2], width: f32, c: Rgba) {
        self.path(pts, false, width, c);
    }

    /// A smooth area chart of values in 0..=1, oldest first. The newest value
    /// sits at the right edge; `capacity` readings span the full width, so a
    /// short history fills only the right-hand part.
    pub fn area_chart(&mut self, values: &[f32], capacity: usize, r: RectF, c: Rgba) {
        const PER_SEG: usize = 4;
        if values.len() < 2 || capacity < 2 {
            return;
        }
        let curve = crate::ui::curves::smooth(values, PER_SEG);
        let step = r.w / ((capacity - 1) * PER_SEG) as f32;
        let right = r.x + r.w;
        let last = curve.len() - 1;
        let pts: Vec<Vector2> = curve
            .iter()
            .enumerate()
            .map(|(i, v)| Vector2 {
                x: right - (last - i) as f32 * step,
                y: r.y + r.h - v * r.h,
            })
            .collect();
        let bottom = r.y + r.h;
        let mut area = pts.clone();
        area.push(Vector2 {
            x: right,
            y: bottom,
        });
        area.push(Vector2 {
            x: pts[0].x,
            y: bottom,
        });
        if let Some(fill) = self.fade_brush(r, c) {
            if let Some(geo) = self.geometry(&area, true) {
                unsafe { self.ctx.FillGeometry(&geo, &fill, None) }
            }
        }
        self.stroke(&pts, 1.6, c);
        let end = pts[last];
        self.circle(end.x, end.y, 2.4, c);
    }

    /// A line whose colour fades from `c` at `from` to clear at `to`.
    pub fn fading_stroke(
        &mut self,
        pts: &[Vector2],
        width: f32,
        c: Rgba,
        from: Vector2,
        to: Vector2,
    ) {
        if let (Some(geo), Some(brush)) =
            (self.geometry(pts, false), self.gradient(c, c.3, from, to))
        {
            unsafe { self.ctx.DrawGeometry(&geo, &brush, width, None) }
        }
    }

    /// A vertical gradient from `c` (faint) at the top of `r` to clear.
    fn fade_brush(&self, r: RectF, c: Rgba) -> Option<ID2D1LinearGradientBrush> {
        self.gradient(
            c,
            0x55,
            Vector2 { x: r.x, y: r.y },
            Vector2 {
                x: r.x,
                y: r.y + r.h,
            },
        )
    }

    /// `c` at `alpha` by `from`, clear by `to`.
    fn gradient(
        &self,
        c: Rgba,
        alpha: u8,
        from: Vector2,
        to: Vector2,
    ) -> Option<ID2D1LinearGradientBrush> {
        let stop = |position: f32, a: u8| D2D1_GRADIENT_STOP {
            position,
            color: d2d_color(Rgba(c.0, c.1, c.2, a)),
        };
        // The render-target overload (the device context's has more knobs).
        let rt: &ID2D1RenderTarget = &self.ctx;
        unsafe {
            let stops = rt
                .CreateGradientStopCollection(
                    &[stop(0.0, alpha), stop(1.0, 0x00)],
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                )
                .ok()?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: from,
                endPoint: to,
            };
            self.ctx
                .CreateLinearGradientBrush(&props, None, &stops)
                .ok()
        }
    }

    /// A soft round glow: `c` at the centre fading to clear at `radius`.
    pub fn glow(&mut self, cx: f32, cy: f32, radius: f32, c: Rgba) {
        let stop = |position: f32, a: u8| D2D1_GRADIENT_STOP {
            position,
            color: d2d_color(Rgba(c.0, c.1, c.2, a)),
        };
        let rt: &ID2D1RenderTarget = &self.ctx;
        unsafe {
            let Ok(stops) = rt.CreateGradientStopCollection(
                &[stop(0.0, c.3), stop(0.55, c.3 / 3), stop(1.0, 0)],
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) else {
                return;
            };
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { x: cx, y: cy },
                gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
                radiusX: radius,
                radiusY: radius,
            };
            if let Ok(b) = self.ctx.CreateRadialGradientBrush(&props, None, &stops) {
                let e = D2D1_ELLIPSE {
                    point: Vector2 { x: cx, y: cy },
                    radiusX: radius,
                    radiusY: radius,
                };
                self.ctx.FillEllipse(&e, &b);
            }
        }
    }

    /// A drawing in SVG, 24 by 24 as icons are.
    pub fn load_svg(&self, xml: &str) -> Result<ID2D1SvgDocument> {
        unsafe {
            let data = SHCreateMemStream(Some(xml.as_bytes()))
                .ok_or(windows::Win32::Foundation::E_OUTOFMEMORY)?;
            self.ctx.cast::<ID2D1DeviceContext5>()?.CreateSvgDocument(
                &data,
                D2D_SIZE_F {
                    width: SVG_SIDE,
                    height: SVG_SIDE,
                },
            )
        }
    }

    pub fn svg(&mut self, doc: &ID2D1SvgDocument, r: RectF) {
        let Ok(ctx) = self.ctx.cast::<ID2D1DeviceContext5>() else {
            return;
        };
        unsafe {
            let mut was = Matrix3x2::default();
            ctx.GetTransform(&mut was);
            let k = r.w.min(r.h) / SVG_SIDE;
            ctx.SetTransform(
                &(Matrix3x2 {
                    m11: k,
                    m12: 0.0,
                    m21: 0.0,
                    m22: k,
                    m31: r.x,
                    m32: r.y,
                } * was),
            );
            ctx.DrawSvgDocument(doc);
            ctx.SetTransform(&was);
        }
    }

    /// A horizontal bar filled to `value` (0..=1).
    pub fn progress(&mut self, r: RectF, value: f32, c: Rgba) {
        let track = Rgba(c.0, c.1, c.2, c.3 / 4);
        self.round_rect(r, r.h / 2.0, track);
        let w = (r.w * value.clamp(0.0, 1.0)).max(r.h.min(r.w));
        if value > 0.0 {
            self.round_rect(RectF { w, ..r }, r.h / 2.0, c);
        }
    }

    /// A slider: progress bar plus a round thumb.
    pub fn slider(&mut self, r: RectF, value: f32, c: Rgba) {
        let bar = RectF {
            y: r.y + r.h / 2.0 - 2.0,
            h: 4.0,
            ..r
        };
        self.progress(bar, value, c);
        let x = r.x + r.w * value.clamp(0.0, 1.0);
        self.circle(x, r.y + r.h / 2.0, (r.h / 2.0).min(8.0), self.theme.text);
    }
}

/// A text label centred in `r`. The caller draws the button's background
/// and hit rectangle.
pub fn draw_label_button(p: &mut Painter, r: RectF, label: &str, style: &TextStyle) {
    let centered = TextStyle {
        align: Align::Center,
        ..*style
    };
    p.text(label, r, &centered);
}

/// An icon and its label, centred as one group in `r`. `icon_size` is the
/// glyph size inside the reserved 18 DIP icon column.
pub fn draw_icon_label_button(
    p: &mut Painter,
    r: RectF,
    glyph: char,
    label: &str,
    style: &TextStyle,
    icon_size: f32,
    icon_color: Rgba,
) {
    let text_w = p.text_width(label, style).ceil();
    let group_w = text_w + LABEL_BUTTON_ICON_SLOT + LABEL_BUTTON_ICON_GAP;
    let icon = RectF {
        x: r.x + (r.w - group_w) / 2.0,
        w: LABEL_BUTTON_ICON_SLOT,
        ..r
    };
    let text = RectF {
        x: icon.x + LABEL_BUTTON_ICON_SLOT + LABEL_BUTTON_ICON_GAP,
        w: text_w,
        ..r
    };
    p.icon(glyph, icon, icon_size, icon_color);
    draw_label_button(p, text, label, style);
}
/// Draws without a window, for tests; a picture of it is kept in the folder
/// NP_SHOTS names (as BGRA, "name-WxH.raw").
#[cfg(test)]
pub mod shot {
    use super::*;
    use crate::panels::PanelId;
    use crate::ui::hit::HitRegion;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_TARGET,
        D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
        D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_MAP_OPTIONS_READ, D2D1CreateFactory, ID2D1Device,
        ID2D1Factory1,
    };
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
    };
    use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use windows::core::Interface;

    pub fn device() -> ID2D1Device {
        unsafe {
            let mut d3d = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )
            .unwrap();
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
            factory
                .CreateDevice(&d3d.unwrap().cast::<IDXGIDevice>().unwrap())
                .unwrap()
        }
    }

    /// The `w` by `h` pixels `f` draws, when Windows puts the surface at `offset`.
    pub fn drawn(
        dev: &ID2D1Device,
        (w, h): (u32, u32),
        scale: f32,
        offset: (i32, i32),
        back: Rgba,
        f: impl FnOnce(&mut Painter),
    ) -> Vec<u8> {
        unsafe {
            let ctx = dev
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .unwrap();
            let size = D2D_SIZE_U {
                width: w + 64,
                height: h + 64,
            };
            let mut how = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                ..Default::default()
            };
            let target = ctx.CreateBitmap(size, None, 0, &how).unwrap();
            how.bitmapOptions = D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
            let read = ctx.CreateBitmap(size, None, 0, &how).unwrap();
            ctx.SetTarget(&target);
            ctx.BeginDraw();
            place(
                &ctx,
                scale,
                POINT {
                    x: offset.0,
                    y: offset.1,
                },
            );
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            configure_text(&ctx, &dwrite);
            ctx.Clear(Some(&d2d_color(back)));
            let (theme, cache) = (Theme::default(), TextCache::default());
            let brush = ctx
                .CreateSolidColorBrush(&d2d_color(theme.text), None)
                .unwrap();
            f(&mut Painter {
                ctx: ctx.clone(),
                theme: &theme,
                dwrite: &dwrite,
                cache: &cache,
                brush,
            });
            ctx.EndDraw(None, None).unwrap();
            read.CopyFromBitmap(None, &target, None).unwrap();
            let map = read.Map(D2D1_MAP_OPTIONS_READ).unwrap();
            let row = |y: u32| {
                std::slice::from_raw_parts(
                    map.bits.add(
                        ((y as i32 + offset.1) as u32 * map.pitch) as usize + offset.0 as usize * 4,
                    ),
                    w as usize * 4,
                )
            };
            let out = (0..h).flat_map(|y| row(y).iter().copied()).collect();
            read.Unmap().unwrap();
            out
        }
    }

    const SCALE: u32 = 2;

    /// Draws `w` by `h` DIP.
    pub fn take(name: &str, w: u32, h: u32, f: impl FnOnce(&mut Painter)) {
        keep(name, w, h, Rgba(0x26, 0x2A, 0x2E, 0xFF), f);
    }

    /// The same without a background: for the README's pictures, which
    /// scripts\\pictures.py puts on glass.
    pub fn clear(name: &str, w: u32, h: u32, f: impl FnOnce(&mut Painter)) {
        keep(name, w, h, Rgba(0, 0, 0, 0), f);
    }

    /// A tab as it is in the open island (NP_WIDTH / NP_HEIGHT: another size).
    pub fn tab(id: PanelId, f: impl FnOnce(&mut Painter, RectF, &mut Vec<HitRegion>)) {
        tab_as(&format!("tab-{}", id.config_name()), id, f);
    }

    /// One of several of the same tab, for scripts/film.py.
    pub fn tab_as(
        name: &str,
        id: PanelId,
        f: impl FnOnce(&mut Painter, RectF, &mut Vec<HitRegion>),
    ) {
        let order = crate::panels::tab_order(&crate::config::Config::default().tabs);
        let island = crate::config::IslandCfg::default();
        let shoulders =
            2.0 * crate::layout::shoulder_dip(&island, crate::layout::SizeClass::Expanded);
        let w: f32 = std::env::var("NP_WIDTH")
            .ok()
            .and_then(|w| w.parse().ok())
            .unwrap_or(island.expanded_w)
            - shoulders;
        let h: f32 = std::env::var("NP_HEIGHT")
            .ok()
            .and_then(|h| h.parse().ok())
            .unwrap_or(island.expanded_h);
        clear(name, w as u32, h as u32, |p| {
            let mut hits = Vec::new();
            let full = RectF {
                x: 0.0,
                y: 0.0,
                w,
                h,
            };
            let mut bar = crate::ui::tabs::TabBar::default();
            let area = crate::ui::tabs::draw_tabs(p, full, &order, id, &mut bar, &mut hits);
            p.push_clip(area);
            f(p, area, &mut hits);
            p.pop_clip();
        });
    }

    /// A made-up app's icon, `px` large: `glyph` on a colour.
    pub fn app_icon(p: &mut Painter, px: u32, glyph: char, c: Rgba) -> ID2D1Bitmap1 {
        unsafe {
            let how = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                ..Default::default()
            };
            let icon = p
                .ctx
                .CreateBitmap(
                    D2D_SIZE_U {
                        width: px,
                        height: px,
                    },
                    None,
                    0,
                    &how,
                )
                .unwrap();
            let (before, mut at) = (p.ctx.GetTarget().unwrap(), Matrix3x2::default());
            p.ctx.GetTransform(&mut at);
            p.ctx.SetTarget(&icon);
            p.ctx.SetTransform(&Matrix3x2 {
                m11: 1.0,
                m22: 1.0,
                ..Default::default()
            });
            p.ctx.Clear(None);
            let all = RectF {
                x: 0.0,
                y: 0.0,
                w: px as f32,
                h: px as f32,
            };
            p.round_rect(all, all.w * 0.24, c);
            p.icon(glyph, all, all.w * 0.56, Rgba(0xFF, 0xFF, 0xFF, 0xFF));
            p.ctx.SetTarget(&before);
            p.ctx.SetTransform(&at);
            icon
        }
    }

    /// A made-up landscape in the evening; every `kind` looks different.
    pub fn landscape(p: &mut Painter, w: u32, h: u32, kind: usize) -> ID2D1Bitmap1 {
        // Sky above, sky below, sun, hills.
        const LOOKS: [[[f32; 3]; 4]; 6] = [
            [
                [38.0, 30.0, 92.0],
                [250.0, 140.0, 120.0],
                [255.0, 226.0, 170.0],
                [30.0, 22.0, 60.0],
            ],
            [
                [20.0, 70.0, 120.0],
                [160.0, 220.0, 220.0],
                [255.0, 255.0, 235.0],
                [16.0, 60.0, 70.0],
            ],
            [
                [10.0, 12.0, 40.0],
                [70.0, 50.0, 130.0],
                [230.0, 230.0, 255.0],
                [8.0, 8.0, 26.0],
            ],
            [
                [230.0, 120.0, 90.0],
                [255.0, 214.0, 150.0],
                [255.0, 250.0, 220.0],
                [110.0, 40.0, 50.0],
            ],
            [
                [90.0, 160.0, 150.0],
                [226.0, 240.0, 210.0],
                [255.0, 255.0, 255.0],
                [30.0, 80.0, 60.0],
            ],
            [
                [150.0, 90.0, 160.0],
                [250.0, 190.0, 210.0],
                [255.0, 240.0, 240.0],
                [60.0, 30.0, 80.0],
            ],
        ];
        let [top, low, sun, hill] = LOOKS[kind % LOOKS.len()];
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| {
            [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0))
        };
        let turn = kind as f32 * 1.7;
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (x as f32 / h as f32, y as f32 / h as f32);
                let mut c = mix(top, low, v * 1.4);
                let d = ((u - 0.35 - 0.12 * turn.sin().abs()).powi(2) + (v - 0.42).powi(2)).sqrt();
                c = mix(c, sun, (0.13 - d) * h as f32 * 0.7);
                c = mix(c, sun, (0.5 - d).max(0.0) * 0.5);
                for row in 0..3 {
                    let r = row as f32;
                    let edge = 0.58
                        + 0.13 * r
                        + 0.07 * (u * (3.0 + 1.3 * r) + turn + r * 2.0).sin()
                        + 0.02 * (u * 11.0 + r).sin();
                    let tone = mix(low, hill, 0.45 + 0.27 * r);
                    c = mix(c, tone, (v - edge) * h as f32);
                }
                px.extend([c[2] as u8, c[1] as u8, c[0] as u8, 0xFF]);
            }
        }
        let how = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            ..Default::default()
        };
        unsafe {
            p.ctx
                .CreateBitmap(
                    D2D_SIZE_U {
                        width: w,
                        height: h,
                    },
                    Some(px.as_ptr().cast()),
                    w * 4,
                    &how,
                )
                .unwrap()
        }
    }

    fn keep(name: &str, w: u32, h: u32, back: Rgba, f: impl FnOnce(&mut Painter)) {
        let px = drawn(
            &device(),
            (w * SCALE, h * SCALE),
            SCALE as f32,
            (0, 0),
            back,
            f,
        );
        if let Some(dir) = std::env::var_os("NP_SHOTS") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("{name}-{}x{}.raw", w * SCALE, h * SCALE)),
                px,
            )
            .unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct2D::ID2D1Device;

    const W: u32 = 700;
    const H: u32 = 40;

    #[test]
    fn a_folder_glyph_the_icon_font_lacks_falls_back_instead_of_tofu() {
        let folder = '\u{E8B7}';
        let folder_open = '\u{E838}';
        // Fluent carries it: drawn as-is, as before.
        assert_eq!(choose_icon(folder, false, |_, _| true), (folder, Family::Icon));
        // Only the alternate font carries it.
        assert_eq!(
            choose_icon(folder, false, |ch, alt| alt && ch == folder),
            (folder, Family::IconAlt)
        );
        // An MDL2-only PC without E8B7 (the □ in captures): FolderOpen.
        assert_eq!(
            choose_icon(folder, false, |ch, _| ch == folder_open),
            (folder_open, Family::Icon)
        );
        assert_eq!(
            choose_icon(folder, false, |ch, alt| alt && ch == folder_open),
            (folder_open, Family::IconAlt)
        );
        // MDL2 carries an E8B7, but it is a page outline, not a folder:
        // the substitute wins even though the glyph exists.
        assert_eq!(
            choose_icon(folder, true, |_, _| true),
            (folder_open, Family::Icon)
        );
        // Nothing carries either: the original glyph, no worse than before.
        assert_eq!(choose_icon(folder, false, |_, _| false), (folder, Family::Icon));
        // A glyph with no substitute never changes.
        assert_eq!(
            choose_icon('\u{E713}', false, |_, _| false),
            ('\u{E713}', Family::Icon)
        );
    }

    #[test]
    fn only_short_text_layouts_are_cached() {
        assert!(layout_cacheable("12"));
        assert!(layout_cacheable(&"a".repeat(LAYOUT_CACHE_TEXT_MAX)));
        assert!(!layout_cacheable(""));
        assert!(!layout_cacheable(&"a".repeat(LAYOUT_CACHE_TEXT_MAX + 1)));
    }

    fn drawn(
        dev: &ID2D1Device,
        scale: f32,
        offset: (i32, i32),
        f: &dyn Fn(&mut Painter),
    ) -> Vec<u8> {
        shot::drawn(dev, (W, H), scale, offset, Rgba(0, 0, 0, 0), f)
    }
    #[test]
    fn label_button_width_counts_text_padding_and_the_icon_slot() {
        assert_eq!(label_button_width(10.2, false), 31.0);
        assert_eq!(label_button_width(10.2, true), 55.0);
        assert_eq!(label_button_width_padded(10.2, 7.5, false), 26.0);
        assert_eq!(label_button_width_padded(10.2, 7.5, true), 50.0);
        assert_eq!(label_button_width(-4.0, false), LABEL_BUTTON_PAD_X * 2.0);
    }

    #[test]
    fn label_button_icon_slot_is_eighteen_plus_the_gap() {
        assert_eq!(LABEL_BUTTON_ICON_SLOT, 18.0);
        assert_eq!(
            label_button_width(10.0, true) - label_button_width(10.0, false),
            LABEL_BUTTON_ICON_SLOT + LABEL_BUTTON_ICON_GAP
        );
    }

    #[test]
    fn tab_chip_width_fits_short_names_and_caps_long_ones_at_150() {
        // A short semibold label measured at 31.2 DIP with 12 DIP pads:
        // the chip must leave the whole label room, plus slack, so the
        // painter does not ellipsise it.
        let short = tab_chip_width_for_text(31.2, 12.0, 34.0);
        assert_eq!(short, 58.0);
        assert!(short - 2.0 * 12.0 > 31.2);
        // Long names stop at the fixed 150 DIP cap at every text size:
        // the measured width already includes the text scale.
        for measured in [200.0, 200.0 * 1.15, 200.0 * 1.3] {
            assert_eq!(tab_chip_width_for_text(measured, 12.0, 34.0), TAB_CHIP_MAX_W);
        }
        assert_eq!(TAB_CHIP_MAX_W, 150.0);
        // Minimum widths are kept, but never above the cap.
        assert_eq!(tab_chip_width_for_text(4.0, 12.0, 44.0), 44.0);
        assert_eq!(tab_chip_width_for_text(4.0, 12.0, 400.0), TAB_CHIP_MAX_W);
    }

    #[test]
    fn inline_icons_follow_short_text_and_stop_at_the_cap() {
        assert_eq!(inline_icon_x(40.0, 50.0, 200.0, 4.0), 94.0);
        assert_eq!(inline_icon_x(40.0, 500.0, 200.0, 4.0), 244.0);
        assert_eq!(inline_icon_x(40.0, -5.0, 200.0, 4.0), 44.0);
        assert_eq!(inline_icon_x(40.0, 50.0, -1.0, 4.0), 44.0);
    }

    #[test]
    fn effective_text_scale_halves_for_big_display_numerals() {
        assert_eq!(effective_text_scale(13.0, 1.3), 1.3);
        assert_eq!(effective_text_scale(23.9, 0.9), 0.9);
        assert!((effective_text_scale(24.0, 1.3) - 1.15).abs() < 0.001);
        assert!((effective_text_scale(48.0, 0.9) - 0.95).abs() < 0.001);
        assert_eq!(effective_text_scale(48.0, 1.0), 1.0);
    }

    #[test]
    fn text_looks_the_same_wherever_windows_puts_the_surface() {
        let dev = shot::device();
        let mut moved = Vec::new();
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for tenth in 0..10 {
                let line = RectF {
                    x: 16.0,
                    y: 4.0 + tenth as f32 / 10.0,
                    w: 300.0,
                    h: 18.0,
                };
                let f = |p: &mut Painter| {
                    let st = TextStyle {
                        size: 12.5,
                        weight: 600,
                        mono: true,
                        ..TextStyle::default()
                    };
                    p.text("0:13", line, &st);
                    p.text(
                        "-1:15:48",
                        line,
                        &TextStyle {
                            align: Align::Right,
                            ..st
                        },
                    );
                };
                let first = drawn(&dev, scale, (0, 0), &f);
                assert!(first.iter().any(|b| *b != 0));
                for o in [(1, 1), (2, 3), (3, 2), (7, 5), (13, 11), (31, 29), (58, 61)] {
                    if drawn(&dev, scale, o, &f) != first {
                        moved.push((scale, tenth, o));
                    }
                }
            }
        }
        for scale in [1.0, 1.25, 1.5] {
            let at = |tenth: i32| {
                drawn(&dev, scale, (0, 0), &|p: &mut Painter| {
                    p.text(
                        "0:13",
                        RectF {
                            x: 16.0,
                            y: 4.0 + tenth as f32 / 10.0,
                            w: 300.0,
                            h: 18.0,
                        },
                        &TextStyle {
                            size: 12.5,
                            ..TextStyle::default()
                        },
                    )
                })
            };
            let mut all: Vec<Vec<u8>> = (0..10).map(at).collect();
            all.dedup();
            // Sharp: on whole pixels, not anywhere between them.
            assert!(all.len() <= 3, "{scale}");
        }
        assert!(
            moved.is_empty(),
            "{} of 350 differ: {:?}",
            moved.len(),
            &moved[..moved.len().min(12)]
        );
    }
}
