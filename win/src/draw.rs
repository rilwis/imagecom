//! The colors, and smooth rounded shapes, which plain GDI cannot draw.

use std::ptr::null_mut;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus::*;

const fn rgb(hex: u32) -> COLORREF {
    COLORREF((hex >> 16) & 0xFF | hex & 0xFF00 | (hex & 0xFF) << 16)
}

/// Behind the controls.
pub const PANEL: COLORREF = rgb(0xF3F3F3);
/// Behind the images.
pub const LIST: COLORREF = rgb(0xFFFFFF);
/// Between the panels.
pub const LINE: COLORREF = rgb(0xE5E5E5);
/// Behind the choices of a segmented control.
pub const TRACK: COLORREF = rgb(0xE4E4E4);
pub const BUTTON: COLORREF = rgb(0xFFFFFF);
pub const BUTTON_HOT: COLORREF = rgb(0xF9F9F9);
pub const BUTTON_PRESSED: COLORREF = rgb(0xEFEFEF);
pub const BORDER: COLORREF = rgb(0xD1D1D1);
pub const ROW_HOT: COLORREF = rgb(0xF5F5F5);
pub const ROW_SELECTED: COLORREF = rgb(0xE3F1F0);
pub const TEXT: COLORREF = rgb(0x1B1B1B);
pub const GRAY: COLORREF = rgb(0x616161);
pub const FAINT: COLORREF = rgb(0x9E9E9E);
pub const ACCENT: COLORREF = rgb(0x12807A);
pub const ACCENT_HOT: COLORREF = rgb(0x0E6D68);
pub const ON_ACCENT: COLORREF = rgb(0xFFFFFF);
pub const RED: COLORREF = rgb(0xC42B1C);

/// Call once, before creating windows.
pub unsafe fn start() {
    let input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
    let mut token = 0;
    GdiplusStartup(&mut token, &input, null_mut());
}

/// A brush that lives as long as `dc` keeps this color.
pub unsafe fn brush(dc: HDC, color: COLORREF) -> HBRUSH {
    SetDCBrushColor(dc, color);
    HBRUSH(GetStockObject(DC_BRUSH).0)
}

pub unsafe fn fill(dc: HDC, rect: RECT, color: COLORREF) {
    FillRect(dc, &rect, brush(dc, color));
}

pub fn inset(r: RECT, n: i32) -> RECT {
    RECT { left: r.left + n, top: r.top + n, right: r.right - n, bottom: r.bottom - n }
}

/// One line of text, cut with "…" if it does not fit.
pub unsafe fn text(dc: HDC, font: HFONT, text: &str, mut rect: RECT, color: COLORREF, align: DRAW_TEXT_FORMAT) {
    let mut text: Vec<u16> = text.encode_utf16().collect();
    if text.is_empty() || rect.right <= rect.left {
        return;
    }
    let old = SelectObject(dc, font.into());
    SetTextColor(dc, color);
    SetBkMode(dc, TRANSPARENT);
    DrawTextW(dc, &mut text, &mut rect, align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
    SelectObject(dc, old);
}

pub unsafe fn text_width(dc: HDC, font: HFONT, text: &str) -> i32 {
    let text: Vec<u16> = text.encode_utf16().collect();
    let old = SelectObject(dc, font.into());
    let mut size = SIZE::default();
    let _ = GetTextExtentPoint32W(dc, &text, &mut size);
    SelectObject(dc, old);
    size.cx
}

pub unsafe fn round(dc: HDC, rect: RECT, radius: i32, color: COLORREF) {
    shape(dc, rect, radius as f32, 0.0, |graphics, path| {
        let mut brush = null_mut();
        GdipCreateSolidFill(argb(color), &mut brush);
        GdipFillPath(graphics, brush as _, path);
        GdipDeleteBrush(brush as _);
    });
}

pub unsafe fn outline(dc: HDC, rect: RECT, radius: i32, color: COLORREF, width: i32, dashed: bool) {
    let width = width as f32;
    shape(dc, rect, radius as f32 - width / 2.0, width / 2.0, |graphics, path| {
        let mut pen = null_mut();
        GdipCreatePen1(argb(color), width, UnitPixel, &mut pen);
        if dashed {
            GdipSetPenDashStyle(pen, DashStyleDash);
        }
        GdipDrawPath(graphics, pen, path);
        GdipDeletePen(pen);
    });
}

fn argb(c: COLORREF) -> u32 {
    0xFF000000 | (c.0 & 0xFF) << 16 | c.0 & 0xFF00 | (c.0 >> 16) & 0xFF
}

unsafe fn shape(dc: HDC, r: RECT, radius: f32, inset: f32, paint: impl FnOnce(*mut GpGraphics, *mut GpPath)) {
    let (mut graphics, mut path) = (null_mut(), null_mut());
    GdipCreateFromHDC(dc, &mut graphics);
    GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(graphics, PixelOffsetModeHalf);
    GdipCreatePath(FillModeAlternate, &mut path);
    let (left, top, right, bottom) = (r.left as f32 + inset, r.top as f32 + inset, r.right as f32 - inset, r.bottom as f32 - inset);
    let d = (radius * 2.0).min(right - left).min(bottom - top).max(0.1);
    for (x, y, angle) in [(left, top, 180.0), (right - d, top, 270.0), (right - d, bottom - d, 0.0), (left, bottom - d, 90.0)] {
        GdipAddPathArc(path, x, y, d, d, angle, 90.0);
    }
    GdipClosePathFigure(path);
    paint(graphics, path);
    GdipDeletePath(path);
    GdipDeleteGraphics(graphics);
}
