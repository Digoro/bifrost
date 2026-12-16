//! Thin anti-aliased drawing helpers on top of the GDI+ flat API
//! (GDI has no smooth edges for rounded shapes). GDI+ starts lazily.

use std::ptr::null_mut;
use std::sync::Once;

use windows_sys::Win32::Graphics::Gdi::HDC;
use windows_sys::Win32::Graphics::GdiPlus::*;

pub type G = *mut GpGraphics;

static INIT: Once = Once::new();

/// COLORREF (0x00BBGGRR) + alpha → GDI+ ARGB.
pub fn argb(c: u32, a: u8) -> u32 {
    ((a as u32) << 24) | ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
}

pub unsafe fn begin(hdc: HDC) -> *mut GpGraphics {
    INIT.call_once(|| {
        let mut token = 0usize;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            DebugEventCallback: 0,
            SuppressBackgroundThread: 0,
            SuppressExternalCodecs: 0,
        };
        GdiplusStartup(&mut token, &input, null_mut());
    });
    let mut g: *mut GpGraphics = null_mut();
    GdipCreateFromHDC(hdc, &mut g);
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    g
}

pub unsafe fn end(g: *mut GpGraphics) {
    GdipDeleteGraphics(g);
}

pub unsafe fn fill_round(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.5);
    let d = r * 2.0;
    let mut p: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut p);
    GdipAddPathArc(p, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(p, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(p, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(p, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(p);
    let mut b: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(color, &mut b);
    GdipFillPath(g, b as *mut GpBrush, p);
    GdipDeleteBrush(b as *mut GpBrush);
    GdipDeletePath(p);
}

pub unsafe fn fill_ellipse(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, color: u32) {
    let mut b: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(color, &mut b);
    GdipFillEllipse(g, b as *mut GpBrush, x, y, w, h);
    GdipDeleteBrush(b as *mut GpBrush);
}


/// 1px-bordered rounded box (border colour first, fill inset by one pixel).
pub unsafe fn bordered(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, r: f32, border: u32, fill: u32) {
    fill_round(g, x, y, w, h, r, border);
    fill_round(g, x + 1.0, y + 1.0, w - 2.0, h - 2.0, (r - 1.0).max(0.5), fill);
}

pub unsafe fn line(g: *mut GpGraphics, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: u32) {
    let mut pen: *mut GpPen = null_mut();
    GdipCreatePen1(color, width, UnitWorld, &mut pen);
    GdipSetPenStartCap(pen, LineCapRound);
    GdipSetPenEndCap(pen, LineCapRound);
    GdipDrawLine(g, pen, x1, y1, x2, y2);
    GdipDeletePen(pen);
}

/// Fills an SVG path made of absolute M/L/H/V/Q/Z commands (how the brand
/// wordmark is stored), scaled by `sc` and moved to (`tx`, `ty`).
pub unsafe fn fill_svg_path(g: G, d: &str, tx: f32, ty: f32, sc: f32, color: u32) {
    let b = d.as_bytes();
    let (mut i, mut cmd) = (0usize, b'M');
    let (mut cx, mut cy, mut sx, mut sy) = (0f32, 0f32, 0f32, 0f32);
    let mut p: *mut GpPath = null_mut();
    GdipCreatePath(FillModeWinding, &mut p);
    let num = |i: &mut usize| -> Option<f32> {
        while *i < b.len() && (b[*i] == b' ' || b[*i] == b',') {
            *i += 1;
        }
        let st = *i;
        while *i < b.len() && (b[*i].is_ascii_digit() || matches!(b[*i], b'.' | b'-' | b'e' | b'E')) {
            if (b[*i] == b'-') && *i > st && !matches!(b[*i - 1], b'e' | b'E') {
                break;
            }
            *i += 1;
        }
        d[st..*i].parse::<f32>().ok()
    };
    let (mx, my) = (|x: f32| x * sc + tx, |y: f32| y * sc + ty);
    while i < b.len() {
        while i < b.len() && (b[i] == b' ' || b[i] == b',') {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        if b[i].is_ascii_alphabetic() {
            cmd = b[i];
            i += 1;
            if cmd == b'Z' {
                GdipClosePathFigure(p);
                (cx, cy) = (sx, sy);
                continue;
            }
        }
        match cmd {
            b'M' | b'L' => {
                let (Some(x), Some(y)) = (num(&mut i), num(&mut i)) else { break };
                if cmd == b'M' {
                    GdipStartPathFigure(p);
                    (sx, sy) = (x, y);
                    cmd = b'L'; // further pairs are implicit lineto
                } else {
                    GdipAddPathLine(p, mx(cx), my(cy), mx(x), my(y));
                }
                (cx, cy) = (x, y);
            }
            b'H' | b'V' => {
                let Some(v) = num(&mut i) else { break };
                let (x, y) = if cmd == b'H' { (v, cy) } else { (cx, v) };
                GdipAddPathLine(p, mx(cx), my(cy), mx(x), my(y));
                (cx, cy) = (x, y);
            }
            b'Q' => {
                let (Some(x1), Some(y1), Some(x), Some(y)) = (num(&mut i), num(&mut i), num(&mut i), num(&mut i)) else { break };
                // quadratic → cubic
                let (c1x, c1y) = (cx + 2.0 / 3.0 * (x1 - cx), cy + 2.0 / 3.0 * (y1 - cy));
                let (c2x, c2y) = (x + 2.0 / 3.0 * (x1 - x), y + 2.0 / 3.0 * (y1 - y));
                GdipAddPathBezier(p, mx(cx), my(cy), mx(c1x), my(c1y), mx(c2x), my(c2y), mx(x), my(y));
                (cx, cy) = (x, y);
            }
            _ => break,
        }
    }
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(color, &mut br);
    GdipFillPath(g, br as *mut GpBrush, p);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(p);
}

/// Brand mark (docs/bifrost/mark.svg) drawn as vectors in a `size`×`size` box at (x, y):
/// one round-capped 14-wide stroke with the #2530F5 → #9AA3FF horizontal gradient.
pub unsafe fn draw_mark(g: G, x: f32, y: f32, size: f32) {
    let sc = size / 100.0;
    GdipTranslateWorldTransform(g, x, y, MatrixOrderPrepend);
    GdipScaleWorldTransform(g, sc, sc, MatrixOrderPrepend);

    let mut p: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut p);
    // M8 76 A42 42 0 0 1 92 76 H72 A22 22 0 0 0 28 76, shifted up by 5
    GdipAddPathArc(p, 8.0, 71.0 - 42.0, 84.0, 84.0, 180.0, 180.0);
    GdipAddPathLine(p, 92.0, 71.0, 72.0, 71.0);
    GdipAddPathArc(p, 28.0, 71.0 - 22.0, 44.0, 44.0, 0.0, -180.0);

    let rect = RectF { X: 4.0, Y: 0.0, Width: 92.0, Height: 100.0 };
    let mut br: *mut GpLineGradient = null_mut();
    GdipCreateLineBrushFromRect(&rect, 0xFF2530F5, 0xFF9AA3FF, LinearGradientModeHorizontal, WrapModeTileFlipX, &mut br);
    let mut pen: *mut GpPen = null_mut();
    GdipCreatePen2(br as *mut GpBrush, 14.0, UnitWorld, &mut pen);
    GdipSetPenStartCap(pen, LineCapRound);
    GdipSetPenEndCap(pen, LineCapRound);
    GdipSetPenLineJoin(pen, LineJoinRound);
    GdipDrawPath(g, pen, p);
    GdipDeletePen(pen);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(p);
    GdipResetWorldTransform(g);
}

pub type Bmp = *mut GpBitmap;

/// Starts GDI+ if it is not running yet.
pub fn init() {
    INIT.call_once(|| unsafe {
        let mut token = 0usize;
        let input = GdiplusStartupInput { GdiplusVersion: 1, DebugEventCallback: 0, SuppressBackgroundThread: 0, SuppressExternalCodecs: 0 };
        GdiplusStartup(&mut token, &input, null_mut());
    });
}

pub unsafe fn bitmap_from_icon(h: windows_sys::Win32::UI::WindowsAndMessaging::HICON) -> Bmp {
    init();
    let mut b: Bmp = null_mut();
    GdipCreateBitmapFromHICON(h, &mut b);
    b
}

pub unsafe fn dispose(b: Bmp) {
    if !b.is_null() {
        GdipDisposeImage(b as *mut GpImage);
    }
}

/// Draws an icon bitmap scaled with high-quality bicubic filtering (GDI's DrawIconEx is blocky).
pub unsafe fn draw_bitmap(g: G, b: Bmp, x: i32, y: i32, size: i32) {
    GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    GdipDrawImageRectI(g, b as *mut GpImage, x, y, size, size);
}

/// Writes `bmp` (not selected into any DC) as a 24-bit BMP file.
pub unsafe fn save_bmp(dc: HDC, bmp: windows_sys::Win32::Graphics::Gdi::HBITMAP, w: i32, h: i32, path: &str) {
    use windows_sys::Win32::Graphics::Gdi::*;
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 24;
    let stride = ((w * 3 + 3) / 4 * 4) as usize;
    let mut px = vec![0u8; stride * h as usize];
    GetDIBits(dc, bmp, 0, h as u32, px.as_mut_ptr() as *mut std::ffi::c_void, &mut bi, DIB_RGB_COLORS);
    let mut out = Vec::new();
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + px.len()) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    out.extend_from_slice(&px);
    let _ = std::fs::write(path, out);
}
