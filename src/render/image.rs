//! Album art and app icons: decode once with WIC, scale down, upload as a D2D bitmap, and
//! pick an accent colour from it.

use windows::Win32::Graphics::Direct2D::Common::{D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, ID2D1Bitmap1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapEncoderNoCache, WICBitmapUsePremultipliedAlpha, WICRect,
    WICBitmapInterpolationModeFant, WICBitmapInterpolationModeHighQualityCubic, WICBitmapPaletteTypeMedianCut,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::Foundation::{GENERIC_WRITE, SIZE};
use windows::Win32::Graphics::Gdi::{DeleteObject, HPALETTE};
use windows::Win32::System::Com::StructuredStorage::PROPBAG2;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW, SIIGBF, SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW};
use windows::core::{HSTRING, Interface, PCWSTR, Result};

use crate::config::Rgba;
use crate::render::device::RenderDevice;

/// Below this average saturation the art counts as grey (no accent).
const MIN_SATURATION: f32 = 0.18;
const ACCENT_MIN_S: f32 = 0.55;
const ACCENT_MIN_V: f32 = 0.92;
/// High enough that a wallpaper shows no blocks.
const JPEG_QUALITY: f32 = 0.93;

pub fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, if max == 0.0 { 0.0 } else { d / max }, max)
}

pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h as u32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (r + m, g + m, b + m)
}

/// A bright, saturated accent from BGRA pixels, or None for grey/dark art.
/// Each pixel counts by its saturation squared, so colourful parts win over
/// grey backgrounds.
pub fn accent_from_pixels(bgra: &[u8]) -> Option<Rgba> {
    let (mut sr, mut sg, mut sb, mut sw, mut sat_sum, mut n) = (0f32, 0f32, 0f32, 0f32, 0f32, 0f32);
    for px in bgra.chunks_exact(4) {
        let (b, g, r) = (px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0);
        let (_, s, v) = rgb_to_hsv(r, g, b);
        let w = s * s * v;
        sr += r * w;
        sg += g * w;
        sb += b * w;
        sw += w;
        sat_sum += s;
        n += 1.0;
    }
    if n == 0.0 || sw == 0.0 || sat_sum / n < MIN_SATURATION {
        return None;
    }
    let (h, s, v) = rgb_to_hsv(sr / sw, sg / sw, sb / sw);
    let (r, g, b) = hsv_to_rgb(h, s.max(ACCENT_MIN_S), v.max(ACCENT_MIN_V));
    let to8 = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(Rgba(to8(r), to8(g), to8(b), 0xFF))
}

/// Decoded art ready to draw.
pub struct Art {
    pub bitmap: ID2D1Bitmap1,
    pub accent: Option<Rgba>,
}

/// Decodes encoded image bytes, scales to fit `max_px` square, and uploads
/// to the D2D device (bitmaps are device-wide, so any surface can draw it).
pub fn decode_art(dev: &RenderDevice, bytes: &[u8], max_px: u32) -> Result<Art> {
    let (w, h, px) = decode_pixels(bytes, max_px)?;
    Ok(Art { bitmap: upload_pbgra(dev, w, h, &px)?, accent: accent_from_pixels(&px) })
}

/// The same decode without the accent colour, for a picture that only needs
/// to be drawn: (bitmap, width, height).
pub fn decode_bitmap(dev: &RenderDevice, bytes: &[u8], max_px: u32) -> Result<(ID2D1Bitmap1, u32, u32)> {
    let (w, h, px) = decode_pixels(bytes, max_px)?;
    Ok((upload_pbgra(dev, w, h, &px)?, w, h))
}

/// Encoded image bytes as premultiplied BGRA, scaled to fit `max_px` square:
/// (width, height, pixels). Works on any COM thread.
pub fn decode_pixels(bytes: &[u8], max_px: u32) -> Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let scale = (max_px as f32 / w.max(h).max(1) as f32).min(1.0);
        let (tw, th) = (((w as f32 * scale) as u32).max(1), ((h as f32 * scale) as u32).max(1));
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&frame, tw, th, WICBitmapInterpolationModeFant)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let stride = tw * 4;
        let mut px = vec![0u8; (stride * th) as usize];
        conv.CopyPixels(std::ptr::null(), stride, &mut px)?;
        Ok((tw, th, px))
    }
}

/// The part of a `w`×`h` picture to keep so that it has the shape of `to`:
/// the middle, as large as fits (x, y, width, height).
fn middle((w, h): (u32, u32), to: (u32, u32)) -> (u32, u32, u32, u32) {
    let (tw, th) = (u64::from(to.0.max(1)), u64::from(to.1.max(1)));
    let fit_w = (u64::from(h) * tw / th).clamp(1, u64::from(w.max(1))) as u32;
    let fit_h = (u64::from(w) * th / tw).clamp(1, u64::from(h.max(1))) as u32;
    ((w - fit_w.min(w)) / 2, (h - fit_h.min(h)) / 2, fit_w, fit_h)
}

/// Cuts an encoded picture to exactly `to` pixels and saves it as a JPEG.
pub fn save_cut(bytes: &[u8], to: (u32, u32), file: &std::path::Path) -> Result<()> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let (x, y, cw, ch) = middle((w, h), to);
        let cut = wic.CreateBitmapClipper()?;
        cut.Initialize(&frame, &WICRect { X: x as i32, Y: y as i32, Width: cw as i32, Height: ch as i32 })?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&cut, &GUID_WICPixelFormat24bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&conv, to.0, to.1, WICBitmapInterpolationModeFant)?;

        let out = wic.CreateStream()?;
        out.InitializeFromFilename(&windows::core::HSTRING::from(file), GENERIC_WRITE.0)?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        encoder.Initialize(&out, WICBitmapEncoderNoCache)?;
        let (mut page, mut options) = (None, None);
        encoder.CreateNewFrame(&mut page, &mut options)?;
        let page = page.ok_or_else(windows::core::Error::from_thread)?;
        if let Some(o) = &options {
            let mut name = windows::core::w!("ImageQuality").as_wide().iter().copied().chain([0]).collect::<Vec<u16>>();
            let quality = PROPBAG2 { pstrName: windows::core::PWSTR(name.as_mut_ptr()), ..Default::default() };
            o.Write(1, &quality, &VARIANT::from(JPEG_QUALITY))?;
        }
        page.Initialize(options.as_ref())?;
        page.SetSize(to.0, to.1)?;
        page.SetPixelFormat(&mut GUID_WICPixelFormat24bppBGR.clone())?;
        page.WriteSource(&scaler, std::ptr::null())?;
        page.Commit()?;
        encoder.Commit()
    }
}

/// Uploads premultiplied BGRA pixels as a device-wide D2D bitmap.
pub(crate) fn upload_pbgra(dev: &RenderDevice, w: u32, h: u32, px: &[u8]) -> Result<ID2D1Bitmap1> {
    unsafe {
        let ctx = dev.d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: std::mem::ManuallyDrop::new(None),
        };
        ctx.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr() as *const _), w * 4, &props)
    }
}

/// BGRA pixels with their colour multiplied by their alpha. The shell hands
/// out both kinds without saying which; only plain alpha has a colour
/// brighter than its alpha.
fn premultiplied(px: Vec<u8>) -> Vec<u8> {
    let brightest = |p: &[u8]| p[0].max(p[1]).max(p[2]);
    if px.chunks_exact(4).all(|p| brightest(p) <= p[3]) {
        return px;
    }
    if px.chunks_exact(4).all(|p| p[3] == 0) {
        // No alpha kept at all: a solid picture.
        return px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    }
    let times = |c: u8, a: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
    px.chunks_exact(4).flat_map(|p| [times(p[0], p[3]), times(p[1], p[3]), times(p[2], p[3]), p[3]]).collect()
}

/// The icon of a file, program or `shell:AppsFolder\<id>` as premultiplied
/// BGRA pixels, `px` square: (width, height, pixels).
pub fn icon_pixels(source: &str, px: i32) -> Result<(u32, u32, Vec<u8>)> {
    let own = std::env::current_exe().map(|p| p.to_string_lossy().eq_ignore_ascii_case(source)).unwrap_or(false);
    let side = px.max(1) as u32;
    let wic: IWICImagingFactory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
    let (w, h, buf) = if own { own_icon(&wic, px)? } else { shell_pixels(&wic, source, px, SIIGBF_ICONONLY)? };
    if (w, h) == (side, side) {
        return Ok((w, h, buf));
    }
    // Not the size asked for: resize once, smoothly.
    unsafe {
        let src = wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppPBGRA, w * 4, &buf)?;
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&src, side, side, WICBitmapInterpolationModeHighQualityCubic)?;
        let mut out = vec![0u8; (side * side * 4) as usize];
        scaler.CopyPixels(std::ptr::null(), side * 4, &mut out)?;
        Ok((side, side, out))
    }
}

/// Windows' picture of what is in a file (a video's, a document's first
/// page), at most `px` square. Fails for files it has none of.
pub fn thumbnail_pixels(path: &str, px: i32) -> Result<(u32, u32, Vec<u8>)> {
    let wic: IWICImagingFactory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
    shell_pixels(&wic, path, px, SIIGBF_THUMBNAILONLY)
}

/// Our own program's icon, as premultiplied pixels.
fn own_icon(wic: &IWICImagingFactory, px: i32) -> Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let h = LoadImageW(Some(GetModuleHandleW(None)?.into()), PCWSTR(1 as _), IMAGE_ICON, px, px, LR_DEFAULTCOLOR)?;
        let icon = HICON(h.0);
        let bmp = wic.CreateBitmapFromHICON(icon);
        let _ = DestroyIcon(icon);
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&bmp?, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        pixels_of(&conv.cast()?)
    }
}

/// The shell's icon or thumbnail, asked for at `px`, as premultiplied pixels.
fn shell_pixels(wic: &IWICImagingFactory, source: &str, px: i32, what: SIIGBF) -> Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(source), None)?;
        let hbm = factory.GetImage(SIZE { cx: px, cy: px }, what)?;
        // The bytes exactly as the shell made them.
        let bmp = wic.CreateBitmapFromHBITMAP(hbm, HPALETTE::default(), WICBitmapUsePremultipliedAlpha);
        let _ = DeleteObject(hbm.into());
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&bmp?, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let (w, h, buf) = pixels_of(&conv.cast()?)?;
        Ok((w, h, premultiplied(buf)))
    }
}

fn pixels_of(src: &IWICBitmapSource) -> Result<(u32, u32, Vec<u8>)> {
    let (mut w, mut h) = (0u32, 0u32);
    unsafe {
        src.GetSize(&mut w, &mut h)?;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        src.CopyPixels(std::ptr::null(), w * 4, &mut buf)?;
        Ok((w, h, buf))
    }
}

/// The exe's shell icon (32 px, so it stays sharp on high-DPI screens) as
/// premultiplied BGRA pixels: (width, height, pixels). Shell calls can
/// stall on a network or missing path, so this belongs off the UI thread;
/// the caller uploads the pixels.
pub fn exe_icon_pixels(path: &str) -> Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut info = SHFILEINFOW::default();
        let wide = windows::core::HSTRING::from(path);
        let ok = SHGetFileInfoW(
            &wide,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ok == 0 || info.hIcon.is_invalid() {
            return Err(windows::core::Error::from_thread());
        }
        let result = hicon_pixels(info.hIcon, u32::MAX);
        let _ = DestroyIcon(info.hIcon);
        result
    }
}

/// An icon as premultiplied BGRA pixels at its own size, or shrunk
/// (smoothly) to `max_px` when it is larger. The icon stays the caller's.
fn hicon_pixels(icon: HICON, max_px: u32) -> Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let src = wic.CreateBitmapFromHICON(icon)?;
        let (mut w, mut h) = (0u32, 0u32);
        src.GetSize(&mut w, &mut h)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        if w.max(h) <= max_px {
            let mut px = vec![0u8; (w * h * 4) as usize];
            conv.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
            return Ok((w, h, px));
        }
        let (sw, sh) = ((w * max_px / w.max(h)).max(1), (h * max_px / w.max(h)).max(1));
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&conv, sw, sh, WICBitmapInterpolationModeHighQualityCubic)?;
        let mut px = vec![0u8; (sw * sh * 4) as usize];
        scaler.CopyPixels(std::ptr::null(), sw * 4, &mut px)?;
        Ok((sw, sh, px))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(b: u8, g: u8, r: u8, n: usize) -> Vec<u8> {
        [b, g, r, 255].repeat(n)
    }

    #[test]
    fn vivid_art_gives_a_bright_accent_of_the_same_hue() {
        let c = accent_from_pixels(&fill(20, 20, 160, 64)).expect("red art has an accent");
        assert!(c.0 > 200 && c.1 < 120 && c.2 < 120, "{c:?}");
    }

    #[test]
    fn cutting_keeps_the_middle_in_the_screens_shape() {
        assert_eq!(middle((3840, 2160), (1920, 1080)), (0, 0, 3840, 2160));
        // Too wide: the sides go. Too tall: top and bottom.
        assert_eq!(middle((3440, 1440), (1920, 1080)), (440, 0, 2560, 1440));
        assert_eq!(middle((1920, 1200), (1920, 1080)), (0, 60, 1920, 1080));
        assert_eq!(middle((1, 1), (1920, 1080)), (0, 0, 1, 1));
    }

    #[test]
    fn a_cut_picture_is_saved_at_the_screens_size() {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        // A 30×30 white bitmap file, cut to 16×9.
        let (n, head) = (30u32, 54u32);
        let mut bmp = b"BM".to_vec();
        for v in [head + n * n * 4, 0, head, 40, n, n] {
            bmp.extend(v.to_le_bytes());
        }
        bmp.extend([1, 0, 32, 0]);
        bmp.extend([0u8; 24]);
        bmp.extend(vec![0xFF; (n * n * 4) as usize]);
        let file = std::env::temp_dir().join(format!("scrollpocket2-cut-{}.jpg", std::process::id()));
        save_cut(&bmp, (16, 9), &file).expect("saved");
        let got = decode_pixels(&std::fs::read(&file).unwrap(), 100).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!((got.0, got.1), (16, 9));
        assert!(got.2.iter().all(|c| *c > 250));
    }

    #[test]
    fn grey_art_gives_no_accent() {
        assert_eq!(accent_from_pixels(&fill(128, 128, 128, 64)), None);
        assert_eq!(accent_from_pixels(&[]), None);
    }

    #[test]
    fn colourful_pixels_outweigh_a_grey_background() {
        let mut px = fill(200, 200, 200, 90);
        px.extend(fill(220, 60, 10, 30)); // blue-ish
        let c = accent_from_pixels(&px).expect("accent");
        assert!(c.2 > c.0, "blue wins: {c:?}");
    }
}
