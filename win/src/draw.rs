//! Colors for light, dark and high contrast, and smooth rounded shapes, which plain GDI cannot draw.

use crate::shell;
use std::ptr::null_mut;
use windows::core::{w, BOOL, PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Default)]
pub struct Palette {
    pub is_dark: bool,
    pub is_high_contrast: bool,
    /// Behind the controls.
    pub panel: COLORREF,
    /// Behind the images.
    pub list: COLORREF,
    /// Between the panels.
    pub line: COLORREF,
    /// Behind the choices of a segmented control, and the empty part of the slider.
    pub track: COLORREF,
    pub button: COLORREF,
    pub button_hot: COLORREF,
    pub button_pressed: COLORREF,
    pub border: COLORREF,
    pub row_hot: COLORREF,
    pub row_selected: COLORREF,
    pub text: COLORREF,
    pub gray: COLORREF,
    pub faint: COLORREF,
    pub accent: COLORREF,
    pub accent_hot: COLORREF,
    pub on_accent: COLORREF,
    pub red: COLORREF,
}

const fn rgb(hex: u32) -> COLORREF {
    COLORREF((hex >> 16) & 0xFF | hex & 0xFF00 | (hex & 0xFF) << 16)
}

const LIGHT: Palette = Palette {
    is_dark: false,
    is_high_contrast: false,
    panel: rgb(0xF3F3F3),
    list: rgb(0xFFFFFF),
    line: rgb(0xE5E5E5),
    track: rgb(0xE4E4E4),
    button: rgb(0xFFFFFF),
    button_hot: rgb(0xF9F9F9),
    button_pressed: rgb(0xEFEFEF),
    border: rgb(0xD1D1D1),
    row_hot: rgb(0xF5F5F5),
    row_selected: rgb(0xE3F1F0),
    text: rgb(0x1B1B1B),
    gray: rgb(0x616161),
    faint: rgb(0x9E9E9E),
    accent: rgb(0x12807A),
    accent_hot: rgb(0x0E6D68),
    on_accent: rgb(0xFFFFFF),
    red: rgb(0xC42B1C),
};

const DARK: Palette = Palette {
    is_dark: true,
    is_high_contrast: false,
    panel: rgb(0x202020),
    list: rgb(0x282828),
    line: rgb(0x353535),
    track: rgb(0x303030),
    button: rgb(0x3A3A3A),
    button_hot: rgb(0x434343),
    button_pressed: rgb(0x333333),
    border: rgb(0x4A4A4A),
    row_hot: rgb(0x313131),
    row_selected: rgb(0x24423F),
    text: rgb(0xF5F5F5),
    gray: rgb(0xB4B4B4),
    faint: rgb(0x7A7A7A),
    accent: rgb(0x4CC9BF),
    accent_hot: rgb(0x68D5CC),
    on_accent: rgb(0x06302D),
    red: rgb(0xFF99A4),
};

impl Palette {
    /// The colors that fit the user's Windows settings.
    pub unsafe fn current() -> Palette {
        let mut contrast = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
        let _ = SystemParametersInfoW(SPI_GETHIGHCONTRAST, contrast.cbSize, Some(&mut contrast as *mut _ as _), Default::default());
        if contrast.dwFlags.contains(HCF_HIGHCONTRASTON) {
            let color = |index| COLORREF(GetSysColor(index));
            let (back, text, gray) = (color(COLOR_WINDOW), color(COLOR_WINDOWTEXT), color(COLOR_GRAYTEXT));
            let (accent, on_accent) = (color(COLOR_HIGHLIGHT), color(COLOR_HIGHLIGHTTEXT));
            return Palette {
                is_dark: false,
                is_high_contrast: true,
                panel: back, list: back, track: back, button: back, button_hot: back, button_pressed: back, row_hot: back, row_selected: back,
                line: text, border: text, text, gray: text, faint: gray, accent, accent_hot: accent, on_accent, red: text,
            };
        }
        match shell::load_from(w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme")) {
            Some(0) => DARK,
            _ => LIGHT,
        }
    }

    /// Gives the title bar the color of the panel under it. Windows 10 only knows light and dark.
    pub unsafe fn apply_to_title_bar(&self, window: HWND) {
        let dark = BOOL::from(self.is_dark);
        let _ = DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let color = if self.is_high_contrast { DWMWA_COLOR_DEFAULT } else { self.panel.0 };
        let _ = DwmSetWindowAttribute(window, DWMWA_CAPTION_COLOR, &color as *const _ as _, 4);
    }
}

/// Call once, before creating windows.
pub unsafe fn start() {
    let input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
    let mut token = 0;
    GdiplusStartup(&mut token, &input, null_mut());
    // SetPreferredAppMode(AllowDark) has no name, but dark scroll bars and menus need it.
    if let Some(allow_dark) = LoadLibraryW(w!("uxtheme.dll")).ok().and_then(|m| GetProcAddress(m, PCSTR(135 as _))) {
        let allow_dark: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(allow_dark);
        allow_dark(1);
    }
}

/// The theme that gives a control scroll bars in the right colors.
pub fn theme(palette: &Palette) -> PCWSTR {
    if palette.is_dark { w!("DarkMode_Explorer") } else { w!("Explorer") }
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
