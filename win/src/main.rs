#![windows_subsystem = "windows"]

mod compress;
mod draw;
mod image;
mod queue;
mod shell;
#[cfg(test)]
mod tests;
mod updater;

use compress::{Mode, Report, Settings, SIZES};
use draw::Palette;
use queue::{Event, Job, Queue};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;
use windows::core::{w, Result, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const MODES: [(&str, Mode); 3] = [("Lossless", Mode::Lossless), ("Lossy", Mode::Lossy), ("Both", Mode::Both)];
const COLUMNS: [(PCWSTR, i32); 5] = [(w!("Image"), 200), (w!("Original"), 90), (w!("Lossless"), 135), (w!("Lossy"), 135), (w!("Status"), 0)];

// Sizes at 100% scaling.
const MARGIN: i32 = 16;
const TOOLBAR: i32 = 82;
const FOOTER: i32 = 56;
const BUTTON: i32 = 32;
const CELL: i32 = 6; // where list views start their text, their tooltips expect it there

// Control ids. The mode and size buttons take the ids after their base.
const MODE: i32 = 100;
const SIZES_ID: i32 = 110;
const SIZE_END: i32 = 119;
const CHOOSE: i32 = 1;
const AGAIN: i32 = 3;
const CLEAR: i32 = 4;
const UPDATE: i32 = 5;
const LIST: i32 = 6;
const ABOUT: usize = 0x10; // system menu ids below 0xF000 are free, the low 4 bits are not

// Not in the windows crate's Controls module.
const SS_CENTER: u32 = 0x1;
const SS_NOPREFIX: u32 = 0x80;
const SS_ENDELLIPSIS: u32 = 0x4000;
const TBM_GETPOS: u32 = WM_USER;

/// Results are waiting in `messages`.
const WM_NEWS: u32 = WM_APP + 1;
const MINUTE_TIMER: usize = 1;

enum Message {
    Files(Vec<PathBuf>, Settings),
    Job(Event),
    UpdateChecked,
    UpdateReady(std::result::Result<(), String>),
}

enum State {
    Waiting,
    Running,
    Done(Report),
    Failed(String),
}

struct Item {
    id: u64,
    path: PathBuf,
    settings: Settings,
    state: State,
}

impl Item {
    fn is_pending(&self) -> bool {
        matches!(self.state, State::Waiting | State::Running)
    }
}

struct App {
    window: HWND,
    modes: Vec<HWND>,
    sizes: Vec<HWND>,
    slider: HWND,
    mode_label: HWND,
    size_label: HWND,
    quality_label: HWND,
    list: HWND,
    hint: HWND,
    hint_button: HWND,
    summary: HWND,
    update: HWND,
    clear: HWND,
    again: HWND,
    choose: HWND,
    colors: Cell<Palette>,
    font: Cell<HFONT>,
    small_font: Cell<HFONT>,
    hint_font: Cell<HFONT>,
    queue: Queue,
    items: RefCell<Vec<Item>>,
    next_id: Cell<u64>,
    sender: Sender<Message>,
    messages: Receiver<Message>,
    last_used: Cell<Instant>,
    is_updating: Cell<bool>,
    update_title: RefCell<String>,
    /// The list no longer matches the chosen settings.
    is_outdated: Cell<bool>,
}

thread_local! {
    /// Set once, when the window has all its controls. Never freed.
    static APP: Cell<Option<&'static App>> = const { Cell::new(None) };
}

fn main() -> Result<()> {
    updater::clean_up();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let background = args.iter().any(|a| a == updater::BACKGROUND);
    let files: Vec<PathBuf> = std::env::args_os().skip(1).filter(|a| a != updater::BACKGROUND).filter_map(|p| std::path::absolute(p).ok()).collect();
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let controls = INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES | ICC_BAR_CLASSES | ICC_STANDARD_CLASSES };
        let _ = InitCommonControlsEx(&controls);
        draw::start();
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: LoadIconW(Some(instance), PCWSTR(1 as _))?,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("Imagecom"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let window = CreateWindowExW(WS_EX_ACCEPTFILES, class.lpszClassName, w!("Imagecom"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, 100, 100, None, None, Some(instance), None)?;
        let app: &'static App = Box::leak(Box::new(App::new(window, instance)?));
        APP.set(Some(app));
        app.fit_window();
        app.settings_changed();
        if background {
            let _ = SetWindowPos(window, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        } else {
            let _ = ShowWindow(window, SW_SHOWDEFAULT);
        }
        if !files.is_empty() {
            app.add(files);
        }
        SetTimer(Some(window), MINUTE_TIMER, if updater::unused_time().as_secs() < 60 { 1000 } else { 60_000 }, None);
        app.every_minute();

        let key = |c: u8, id: i32| ACCEL { fVirt: FCONTROL | FVIRTKEY, key: c as u16, cmd: id as u16 };
        let keys = CreateAcceleratorTableW(&[key(b'O', CHOOSE), key(b'R', AGAIN), key(b'K', CLEAR)])?;
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if TranslateAcceleratorW(window, keys, &message) == 0 && !IsDialogMessageW(window, &message).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        // Quitting also installs a new version that is ready.
        let _ = updater::replace_app();
    }
    Ok(())
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let default = || DefWindowProcW(window, message, wparam, lparam);
    let Some(app) = APP.get() else { return default() };
    match message {
        WM_SIZE => app.layout(),
        WM_GETMINMAXINFO => {
            let info = &mut *(lparam.0 as *mut MINMAXINFO);
            info.ptMinTrackSize = POINT { x: app.px(840), y: app.px(400) };
        }
        WM_DPICHANGED => {
            let r = &*(lparam.0 as *const RECT);
            app.set_fonts();
            let _ = SetWindowPos(window, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            app.layout();
        }
        WM_ERASEBKGND => {
            app.paint_background(HDC(wparam.0 as _));
            return LRESULT(1);
        }
        WM_CTLCOLORSTATIC => {
            let (dc, control, c) = (HDC(wparam.0 as _), HWND(lparam.0 as _), app.colors.get());
            let disabled = control == app.quality_label && app.settings().mode == Mode::Lossless;
            SetTextColor(dc, if disabled { c.faint } else if control == app.hint { c.text } else { c.gray });
            SetBkMode(dc, TRANSPARENT);
            return LRESULT(draw::brush(dc, if control == app.hint { c.list } else { c.panel }).0 as isize);
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => app.set_colors(),
        WM_COMMAND => app.command((wparam.0 & 0xFFFF) as i32),
        WM_HSCROLL => app.settings_changed(),
        WM_NOTIFY => return app.notify(lparam).unwrap_or_else(default),
        WM_SYSCOMMAND if wparam.0 & 0xFFF0 == ABOUT => app.about(),
        WM_DROPFILES => app.add(dropped(HDROP(wparam.0 as _))),
        WM_NEWS => app.receive(),
        WM_TIMER => app.every_minute(),
        WM_CLOSE => {
            if app.is_busy() && MessageBoxW(Some(window), w!("Images are still being compressed. Quit anyway?"), w!("Imagecom"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES {
                return LRESULT(0);
            }
            let _ = DestroyWindow(window);
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return default(),
    }
    LRESULT(0)
}

/// The header of the list reports to the list, not to the window.
unsafe extern "system" fn list_proc(list: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
    if let (WM_NOTIFY, Some(app)) = (message, APP.get()) {
        if (*(lparam.0 as *const NMHDR)).code == NM_CUSTOMDRAW {
            return app.draw_header(&*(lparam.0 as *const NMCUSTOMDRAW));
        }
    }
    DefSubclassProc(list, message, wparam, lparam)
}

unsafe fn dropped(drop: HDROP) -> Vec<PathBuf> {
    let count = DragQueryFileW(drop, u32::MAX, None);
    let paths = (0..count).map(|i| {
        let mut name = vec![0; DragQueryFileW(drop, i, None) as usize + 1];
        let len = DragQueryFileW(drop, i, Some(&mut name)) as usize;
        std::os::windows::ffi::OsStringExt::from_wide(&name[..len])
    });
    let paths = paths.map(|n: std::ffi::OsString| n.into()).collect();
    DragFinish(drop);
    paths
}

/// Like Explorer: 1 KB is 1024 bytes.
fn size_text(bytes: usize) -> String {
    let kb = bytes as f64 / 1024.0;
    match kb {
        _ if bytes < 1024 => format!("{bytes} bytes"),
        _ if kb < 1000.0 => format!("{kb:.0} KB"),
        _ if kb < 1000.0 * 1024.0 => format!("{:.1} MB", kb / 1024.0),
        _ => format!("{:.2} GB", kb / 1024.0 / 1024.0),
    }
}

/// Rounded toward zero, so a tiny file never reads as −100%.
fn change(before: usize, after: usize) -> String {
    format!("−{}%", (before as u64).saturating_sub(after as u64) * 100 / before.max(1) as u64)
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

unsafe fn set_text(control: HWND, text: &str) {
    let _ = SetWindowTextW(control, &HSTRING::from(text));
}

unsafe fn text_of(control: HWND) -> String {
    let mut text = [0u16; 64];
    let len = GetWindowTextW(control, &mut text) as usize;
    String::from_utf16_lossy(&text[..len])
}

unsafe fn send(control: HWND, message: u32, w: usize, l: isize) -> isize {
    SendMessageW(control, message, Some(WPARAM(w)), Some(LPARAM(l))).0
}

impl App {
    unsafe fn new(window: HWND, instance: HINSTANCE) -> Result<App> {
        let make = |class: PCWSTR, text: &str, style: u32, id: i32| {
            CreateWindowExW(WINDOW_EX_STYLE(0), class, &HSTRING::from(text), WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WINDOW_STYLE(style), 0, 0, 0, 0, Some(window), Some(HMENU(id as usize as _)), Some(instance), None)
        };
        let label = |text: &str| make(w!("STATIC"), text, SS_NOPREFIX, 0);
        let button = |text: &str, id: i32| make(w!("BUTTON"), text, WS_TABSTOP.0 | WS_GROUP.0 | BS_PUSHBUTTON as u32, id);
        // Radio buttons that look like joined push buttons.
        let segments = |names: Vec<String>, base: i32| -> Result<Vec<HWND>> {
            names.iter().enumerate().map(|(i, n)| {
                let first = if i == 0 { WS_GROUP.0 | WS_TABSTOP.0 } else { 0 };
                make(w!("BUTTON"), n, first | (BS_AUTORADIOBUTTON | BS_PUSHLIKE) as u32, base + i as i32)
            }).collect()
        };

        let mode_label = label("Compression")?;
        let modes = segments(MODES.iter().map(|m| m.0.to_string()).collect(), MODE)?;
        let size_label = label("Resize longest side")?;
        let sizes = segments(std::iter::once("Original".into()).chain(SIZES.map(|s| s.to_string())).collect(), SIZES_ID)?;
        let quality_label = label("Quality")?;
        let slider = make(TRACKBAR_CLASSW, "Quality", WS_TABSTOP.0 | WS_GROUP.0 | TBS_NOTICKS | TBS_HORZ, 0)?;
        send(slider, TBM_SETRANGE, 1, (100 << 16) | 30);
        send(slider, TBM_SETPAGESIZE, 0, 5);

        // The hint sits above the list, so it is created first.
        let hint = make(w!("STATIC"), "Drop images or folders here", SS_CENTER, 0)?;
        let hint_button = button("Choose Images…", CHOOSE)?;
        let list = make(WC_LISTVIEWW, "Images", WS_TABSTOP.0 | WS_GROUP.0 | LVS_REPORT | LVS_OWNERDATA | LVS_SHOWSELALWAYS | LVS_NOSORTHEADER, LIST)?;
        send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP) as isize);
        let _ = SetWindowSubclass(list, Some(list_proc), 0, 0);
        for (i, (title, _)) in COLUMNS.iter().enumerate() {
            let column = LVCOLUMNW { mask: LVCF_TEXT | LVCF_WIDTH, cx: 100, pszText: PWSTR(title.0 as _), ..Default::default() };
            send(list, LVM_INSERTCOLUMNW, i, &column as *const _ as isize);
        }

        let summary = make(w!("STATIC"), "", SS_NOPREFIX | SS_ENDELLIPSIS, 0)?;
        let update = button("", UPDATE)?;
        let clear = button("Clear List", CLEAR)?;
        let again = button("Compress Again", AGAIN)?;
        let choose = button("Choose Images…", CHOOSE)?;

        let menu = GetSystemMenu(window, false);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, ABOUT, w!("About Imagecom"));

        let mode = shell::load(w!("Mode")).unwrap_or(2).min(2) as usize;
        let size = shell::load(w!("LongEdge")).and_then(|s| SIZES.iter().position(|&n| n == s)).map_or(0, |i| i + 1);
        send(modes[mode], BM_SETCHECK, BST_CHECKED.0 as usize, 0);
        send(sizes[size], BM_SETCHECK, BST_CHECKED.0 as usize, 0);
        send(slider, TBM_SETPOS, 1, shell::load(w!("Quality")).unwrap_or(80).clamp(30, 100) as isize);

        let (sender, messages) = channel();
        let app = App {
            window, modes, sizes, slider, mode_label, size_label, quality_label, list, hint, hint_button, summary, update, clear, again, choose,
            colors: Cell::default(),
            font: Cell::default(),
            small_font: Cell::default(),
            hint_font: Cell::default(),
            queue: Queue::new({
                let post = poster(window, sender.clone());
                move |event| post(Message::Job(event))
            }),
            items: RefCell::default(),
            next_id: Cell::new(0),
            sender,
            messages,
            last_used: Cell::new(Instant::now()),
            is_updating: Cell::new(false),
            update_title: RefCell::default(),
            is_outdated: Cell::new(false),
        };
        app.set_fonts();
        app.set_colors();
        Ok(app)
    }

    fn px(&self, n: i32) -> i32 {
        n * unsafe { GetDpiForWindow(self.window) } as i32 / 96
    }

    /// Gives the window its first size, inside the screen's work area.
    unsafe fn fit_window(&self) {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(self.window, MONITOR_DEFAULTTONEAREST), &mut info);
        let area = info.rcWork;
        let (w, h) = (self.px(900).min(area.right - area.left), self.px(580).min(area.bottom - area.top));
        let (x, y) = ((area.left + area.right - w) / 2, (area.top + area.bottom - h) / 2);
        let _ = SetWindowPos(self.window, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }

    unsafe fn set_fonts(&self) {
        let mut metrics = NONCLIENTMETRICSW { cbSize: size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
        let _ = SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS.0, metrics.cbSize, Some(&mut metrics as *mut _ as _), 0, GetDpiForWindow(self.window));
        let mut font = metrics.lfMessageFont;
        let small = CreateFontIndirectW(&font);
        let height = font.lfHeight;
        font.lfHeight = height * 7 / 6;
        let normal = CreateFontIndirectW(&font);
        font.lfHeight = height * 5 / 3;
        let large = CreateFontIndirectW(&font);
        for control in [self.mode_label, self.size_label, self.quality_label, self.summary] {
            send(control, WM_SETFONT, small.0 as usize, 1);
        }
        for control in [self.list, self.hint_button, self.update, self.clear, self.again, self.choose].iter().chain(&self.modes).chain(&self.sizes) {
            send(*control, WM_SETFONT, normal.0 as usize, 1);
        }
        send(self.hint, WM_SETFONT, large.0 as usize, 1);
        for old in [self.small_font.replace(small), self.font.replace(normal), self.hint_font.replace(large)] {
            let _ = DeleteObject(old.into());
        }
        // Rows are as tall as the list's image list, so an empty one adds breathing room.
        if let Some(images) = Some(ImageList_Create(1, self.px(34), ILC_COLOR32, 0, 0)).filter(|i| !i.is_invalid()) {
            let old = send(self.list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, images.0 as isize);
            if old != 0 {
                let _ = ImageList_Destroy(Some(HIMAGELIST(old)));
            }
        }
        for (i, (_, width)) in COLUMNS.iter().enumerate().filter(|c| c.1 .1 > 0) {
            send(self.list, LVM_SETCOLUMNWIDTH, i, self.px(*width) as isize);
        }
    }

    unsafe fn set_colors(&self) {
        let colors = Palette::current();
        self.colors.set(colors);
        colors.apply_to_title_bar(self.window);
        for control in [self.list, HWND(send(self.list, LVM_GETTOOLTIPS, 0, 0) as _)] {
            let _ = SetWindowTheme(control, draw::theme(&colors), None);
        }
        send(self.list, LVM_SETBKCOLOR, 0, colors.list.0 as isize);
        let _ = RedrawWindow(Some(self.window), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
    }

    unsafe fn text_width(&self, control: HWND) -> i32 {
        let dc = GetDC(Some(self.window));
        let width = draw::text_width(dc, self.font.get(), &text_of(control));
        ReleaseDC(Some(self.window), dc);
        width
    }

    unsafe fn client(&self) -> RECT {
        let mut client = RECT::default();
        let _ = GetClientRect(self.window, &mut client);
        client
    }

    /// Between the toolbar and the footer.
    unsafe fn list_area(&self) -> RECT {
        let client = self.client();
        RECT { top: self.px(TOOLBAR), bottom: (client.bottom - self.px(FOOTER)).max(self.px(TOOLBAR)), ..client }
    }

    unsafe fn layout(&self) {
        let (area, height) = (self.list_area(), self.client().bottom);
        let width = area.right;
        let px = |n| self.px(n);
        let place = |control: HWND, x: i32, y: i32, w: i32, h: i32| {
            let _ = SetWindowPos(control, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        };
        let (margin, label_height, button_height) = (px(MARGIN), px(18), px(BUTTON));
        let (labels, controls) = (px(8), px(8) + label_height + px(6));

        let mut x = margin;
        for (label, buttons) in [(self.mode_label, &self.modes), (self.size_label, &self.sizes)] {
            place(label, x, labels, self.text_width(label), label_height);
            for b in buttons {
                let w = self.text_width(*b) + px(26);
                place(*b, x, controls, w, button_height);
                x += w;
            }
            x += px(24);
        }
        let slider = px(160);
        place(self.quality_label, width - margin - slider, labels, slider, label_height);
        place(self.slider, width - margin - slider, controls, slider, button_height);

        // Rows have a rounded background, which starts a bit outside the text.
        let left = margin - px(CELL);
        place(self.list, left, area.top + 1, width - left, (area.bottom - area.top - 2).max(0));
        let fixed: i32 = COLUMNS.iter().map(|c| px(c.1)).sum();
        let rest = width - left - fixed - GetSystemMetricsForDpi(SM_CXVSCROLL, GetDpiForWindow(self.window));
        send(self.list, LVM_SETCOLUMNWIDTH, COLUMNS.len() - 1, rest.max(px(120)) as isize);

        let middle = (area.top + area.bottom) / 2;
        place(self.hint, margin * 2, middle - px(18), width - margin * 4, px(28));
        let w = self.text_width(self.hint_button) + px(40);
        place(self.hint_button, (width - w) / 2, middle + px(26), w, px(34));

        let (mut right, y) = (width - margin, height - (px(FOOTER) + button_height) / 2);
        let is_empty = self.items.borrow().is_empty();
        for b in [self.choose, self.again, self.clear, self.update] {
            let hidden = if b == self.update { updater::failed().is_none() } else { is_empty };
            if hidden {
                continue;
            }
            let w = self.text_width(b) + px(28);
            right -= w;
            place(b, right, y, w, button_height);
            right -= px(8);
        }
        place(self.summary, margin, height - (px(FOOTER) + label_height) / 2, (right - margin).max(0), label_height);
        let _ = InvalidateRect(Some(self.window), None, true);
    }

    // Settings

    fn settings(&self) -> Settings {
        let checked = |buttons: &[HWND]| buttons.iter().position(|b| unsafe { send(*b, BM_GETCHECK, 0, 0) } == BST_CHECKED.0 as isize);
        Settings {
            mode: MODES[checked(&self.modes).unwrap_or(2)].1,
            size: checked(&self.sizes).filter(|&i| i > 0).map(|i| SIZES[i - 1]),
            quality: unsafe { send(self.slider, TBM_GETPOS, 0, 0) } as i32,
        }
    }

    unsafe fn settings_changed(&self) {
        let s = self.settings();
        shell::save(w!("Mode"), s.mode as u32);
        shell::save(w!("LongEdge"), s.size.unwrap_or(0));
        shell::save(w!("Quality"), s.quality as u32);
        let _ = EnableWindow(self.slider, s.mode != Mode::Lossless);
        set_text(self.quality_label, &format!("Quality {}", s.quality));
        self.refresh();
    }

    // Actions

    unsafe fn command(&self, id: i32) {
        match id {
            CHOOSE => {
                if let Ok(files) = shell::choose_images(self.window) {
                    self.add(files);
                }
            }
            AGAIN => self.compress_again(),
            CLEAR => {
                self.items.borrow_mut().retain(|i| i.is_pending());
                self.refresh();
            }
            UPDATE => self.update_now(),
            MODE..=SIZE_END => self.settings_changed(),
            _ => {}
        }
    }

    fn add(&self, paths: Vec<PathBuf>) {
        let (settings, post) = (self.settings(), poster(self.window, self.sender.clone()));
        std::thread::spawn(move || post(Message::Files(compress::collect(paths), settings)));
    }

    fn start(&self, files: Vec<PathBuf>, settings: Settings) {
        let mut items = self.items.borrow_mut();
        for path in files {
            if items.iter().any(|i| i.is_pending() && i.path == path) {
                continue;
            }
            let id = self.next_id.replace(self.next_id.get() + 1);
            self.queue.add(Job { id, path: path.clone(), settings, previous: None });
            items.push(Item { id, path, settings, state: State::Waiting });
        }
    }

    unsafe fn compress_again(&self) {
        let settings = self.settings();
        for item in self.items.borrow_mut().iter_mut().filter(|i| !i.is_pending()) {
            let previous = match std::mem::replace(&mut item.state, State::Waiting) {
                State::Done(report) => Some(report),
                _ => None,
            };
            item.settings = settings;
            self.queue.add(Job { id: item.id, path: item.path.clone(), settings, previous });
        }
        self.refresh();
    }

    unsafe fn receive(&self) {
        while let Ok(message) = self.messages.try_recv() {
            match message {
                Message::Files(files, settings) => self.start(files, settings),
                Message::Job(event) => {
                    let (id, state) = match event {
                        Event::Started(id) => (id, State::Running),
                        Event::Finished(id, Ok(report)) => (id, State::Done(report)),
                        Event::Finished(id, Err(message)) => (id, State::Failed(message)),
                    };
                    if let Some(item) = self.items.borrow_mut().iter_mut().find(|i| i.id == id) {
                        item.state = state;
                    }
                }
                Message::UpdateChecked => {} // refreshed below
                Message::UpdateReady(result) => self.finish_update(result),
            }
        }
        self.refresh();
    }

    fn is_busy(&self) -> bool {
        self.items.borrow().iter().any(|i| i.is_pending())
    }

    unsafe fn reveal(&self, row: usize) {
        let items = self.items.borrow();
        let Some(item) = items.get(row) else { return };
        let mut files = vec![item.path.clone()];
        if let State::Done(r) = &item.state {
            if r.outputs().next().is_some() {
                files = r.outputs().map(|o| o.path.clone()).collect();
            }
        }
        drop(items); // Explorer may call back into this window
        shell::reveal(&files.iter().map(|f| f.as_path()).collect::<Vec<_>>());
    }

    // Updates

    unsafe fn every_minute(&self) {
        let post = poster(self.window, self.sender.clone());
        updater::check_if_due(move || post(Message::UpdateChecked));
        // A disabled window has a dialog open.
        if GetForegroundWindow() == self.window || self.is_busy() || self.is_updating.get() || !IsWindowEnabled(self.window).as_bool() {
            self.last_used.set(Instant::now());
        }
        if updater::is_ready() && self.last_used.get().elapsed() > updater::unused_time() {
            self.restart(true);
        }
    }

    /// Replaces the exe before quitting: if that fails, keep running instead of restarting over and over.
    unsafe fn restart(&self, background: bool) {
        let exe = std::env::current_exe();
        match (updater::replace_app(), exe) {
            (Ok(true), Ok(exe)) => {
                updater::reopen(&exe, background);
                let _ = DestroyWindow(self.window);
            }
            (Err(e), _) => {
                self.refresh();
                if !background {
                    self.update_failed(&e);
                }
            }
            _ => {}
        }
    }

    unsafe fn update_now(&self) {
        self.is_updating.set(true);
        self.refresh();
        let post = poster(self.window, self.sender.clone());
        std::thread::spawn(move || post(Message::UpdateReady(updater::check())));
    }

    unsafe fn finish_update(&self, result: std::result::Result<(), String>) {
        self.is_updating.set(false);
        match result {
            Ok(()) => self.restart(false),
            Err(e) => {
                self.refresh();
                self.update_failed(&e);
            }
        }
    }

    unsafe fn update_failed(&self, reason: &str) {
        let text = format!("Couldn’t update Imagecom\n\n{reason}\n\nYou can download the new version and replace the app yourself. Open the download page?");
        if MessageBoxW(Some(self.window), &HSTRING::from(text), w!("Imagecom"), MB_YESNO | MB_ICONWARNING) == IDYES {
            shell::open(updater::PAGE);
        }
    }

    unsafe fn about(&self) {
        let text = format!(
            "{}\n\nFree software under the GNU General Public License v3.0.\n<a href=\"{url}\">{url}</a>\n\nThis software is based in part on the work of the Independent JPEG Group.\n\nShow the licenses of the libraries it includes?",
            shell::copyright(),
            url = "https://github.com/rilwis/imagecom"
        );
        if shell::show(self.window, w!("About Imagecom"), &format!("Imagecom {}", updater::VERSION), &text, TDCBF_YES_BUTTON | TDCBF_NO_BUTTON, IDNO) == IDYES {
            let file = std::env::temp_dir().join("Imagecom licenses.txt");
            if std::fs::write(&file, include_str!("../../shared/Licenses.txt").replace('\n', "\r\n")).is_ok() {
                shell::open(&file.to_string_lossy());
            }
        }
    }

    // Display

    unsafe fn refresh(&self) {
        let items = self.items.borrow();
        let (count, pending) = (items.len(), items.iter().filter(|i| i.is_pending()).count());
        let current = self.settings();
        let outdated = items.iter().any(|i| !i.is_pending() && i.settings != current);
        let (mut before, mut after) = (0, 0);
        for item in items.iter() {
            if let State::Done(r) = &item.state {
                if let Some(best) = r.outputs().map(|o| o.bytes).min() {
                    before += r.original_bytes;
                    after += best;
                }
            }
        }
        drop(items); // the calls below can ask for list content

        let mut parts = vec![match count {
            0 => "Images are compressed as soon as you drop them".into(),
            1 => "1 image".into(),
            _ => format!("{count} images"),
        }];
        if pending > 0 {
            parts.push(format!("compressing {pending}"));
        }
        if before > 0 {
            parts.push(format!("smallest versions: {} → {} ({})", size_text(before), size_text(after), change(before, after)));
        }
        set_text(self.summary, &parts.join(" · "));

        let show = |control: HWND, visible: bool| {
            let _ = ShowWindow(control, if visible { SW_SHOWNA } else { SW_HIDE });
        };
        if IsWindowVisible(self.list).as_bool() != (count > 0) {
            self.layout();
        }
        if count > 0 && GetFocus() == self.hint_button {
            let _ = SetFocus(Some(self.list));
        }
        for control in [self.list, self.clear, self.again, self.choose] {
            show(control, count > 0);
        }
        show(self.hint, count == 0);
        show(self.hint_button, count == 0);
        let failed = updater::failed();
        let title = match failed {
            Some(_) if self.is_updating.get() => "Updating…".into(),
            Some(version) => format!("Update to {version}"),
            None => String::new(),
        };
        if title != self.update_title.replace(title.clone()) {
            set_text(self.update, &title);
            self.layout();
        }
        show(self.update, !title.is_empty());
        let _ = EnableWindow(self.update, pending == 0 && !self.is_updating.get());
        let _ = EnableWindow(self.clear, count > pending);
        let _ = EnableWindow(self.again, count > pending);
        if self.is_outdated.replace(outdated) != outdated {
            let _ = InvalidateRect(Some(self.again), None, false);
        }
        send(self.list, LVM_SETITEMCOUNT, count, (LVSICF_NOINVALIDATEALL | LVSICF_NOSCROLL) as isize);
        let _ = InvalidateRect(Some(self.list), None, false);
    }

    unsafe fn notify(&self, lparam: LPARAM) -> Option<LRESULT> {
        let header = &*(lparam.0 as *const NMHDR);
        if header.hwndFrom != self.list {
            let draw = (header.code == NM_CUSTOMDRAW).then(|| &*(lparam.0 as *const NMCUSTOMDRAW))?;
            // Buttons also ask before erasing. Skipping that would skip the painting too.
            if draw.dwDrawStage != CDDS_PREPAINT {
                return Some(LRESULT(CDRF_DODEFAULT as isize));
            }
            match header.hwndFrom == self.slider {
                true => self.draw_slider(draw),
                false => self.draw_button(draw),
            }
            return Some(LRESULT(CDRF_SKIPDEFAULT as isize));
        }
        match header.code {
            LVN_GETDISPINFOW => {
                let info = &mut *(lparam.0 as *mut NMLVDISPINFOW);
                if info.item.mask.contains(LVIF_TEXT) && info.item.cchTextMax > 0 {
                    let text = self.content(info.item.iItem as usize, info.item.iSubItem as usize).iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(" ");
                    let out = std::slice::from_raw_parts_mut(info.item.pszText.0, info.item.cchTextMax as usize);
                    let mut len = 0;
                    for (to, from) in out.iter_mut().take(info.item.cchTextMax as usize - 1).zip(text.encode_utf16()) {
                        *to = from;
                        len += 1;
                    }
                    out[len] = 0;
                }
                Some(LRESULT(0))
            }
            NM_CUSTOMDRAW => {
                let draw = &*(lparam.0 as *const NMCUSTOMDRAW);
                Some(LRESULT(if draw.dwDrawStage == CDDS_PREPAINT {
                    CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT
                } else if draw.dwDrawStage == CDDS_ITEMPREPAINT {
                    self.draw_row(draw);
                    CDRF_SKIPDEFAULT
                } else {
                    if draw.dwDrawStage == CDDS_POSTPAINT {
                        self.draw_below_rows(draw.hdc);
                    }
                    CDRF_DODEFAULT
                } as isize))
            }
            NM_DBLCLK | NM_RETURN => {
                let row = if header.code == NM_DBLCLK { (*(lparam.0 as *const NMITEMACTIVATE)).iItem as isize } else { send(self.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize) };
                if row >= 0 {
                    self.reveal(row as usize);
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    /// The parts of a cell with their colors.
    fn content(&self, row: usize, column: usize) -> Vec<(String, COLORREF)> {
        const STATUS: usize = COLUMNS.len() - 1;
        let c = self.colors.get();
        let Ok(items) = self.items.try_borrow() else { return vec![] };
        let Some(item) = items.get(row) else { return vec![] };
        vec![match (&item.state, column) {
            (_, 0) => (name(&item.path), c.text),
            (State::Waiting, STATUS) => ("Waiting".into(), c.faint),
            (State::Running, STATUS) => ("Compressing…".into(), c.accent),
            (State::Failed(message), STATUS) => (message.clone(), c.red),
            (State::Done(r), STATUS) => {
                let saved = r.outputs().map(|o| if o.replaced_original { "Replaced".into() } else { name(&o.path) });
                (saved.chain((!r.note.is_empty()).then(|| r.note.clone())).collect::<Vec<_>>().join(" · "), c.gray)
            }
            (State::Done(r), 1) => (size_text(r.original_bytes), c.text),
            (State::Done(r), _) => match if column == 2 { &r.lossless } else { &r.lossy } {
                Some(o) => return vec![(size_text(o.bytes), c.text), (change(r.original_bytes, o.bytes), c.accent)],
                None => ("–".into(), c.faint),
            },
            _ => return vec![],
        }]
    }

    // Drawing

    unsafe fn paint_background(&self, dc: HDC) {
        let (c, area) = (self.colors.get(), self.list_area());
        draw::fill(dc, self.client(), c.panel);
        draw::fill(dc, area, c.line);
        draw::fill(dc, RECT { top: area.top + 1, bottom: area.bottom - 1, ..area }, c.list);
        if !self.items.borrow().is_empty() {
            return;
        }
        draw::outline(dc, draw::inset(area, self.px(MARGIN)), self.px(8), c.border, self.px(1).max(1), true);
        let size = self.px(48);
        let (x, y) = ((area.right - size) / 2, (area.top + area.bottom) / 2 - self.px(80));
        if let Ok(instance) = GetModuleHandleW(None) {
            if let Ok(icon) = LoadImageW(Some(instance.into()), PCWSTR(1 as _), IMAGE_ICON, size, size, LR_SHARED) {
                let _ = DrawIconEx(dc, x, y, HICON(icon.0), size, size, 0, None, DI_NORMAL);
            }
        }
    }

    /// Only for the keyboard: Windows hides the focus from people who use the mouse.
    unsafe fn has_visible_focus(&self, control: HWND) -> bool {
        GetFocus() == control && send(control, WM_QUERYUISTATE, 0, 0) as u32 & UISF_HIDEFOCUS == 0
    }

    unsafe fn draw_button(&self, draw: &NMCUSTOMDRAW) {
        let (c, dc, r, button) = (self.colors.get(), draw.hdc, draw.rc, draw.hdr.hwndFrom);
        let (hot, pressed, enabled) = (draw.uItemState.contains(CDIS_HOT), draw.uItemState.contains(CDIS_SELECTED), IsWindowEnabled(button).as_bool());
        let (radius, line) = (self.px(5), self.px(1).max(1));
        let label;
        draw::fill(dc, r, if button == self.hint_button { c.list } else { c.panel });
        if let Some(group) = [&self.modes, &self.sizes].into_iter().find(|g| g.contains(&button)) {
            // Each button draws its part of the shared background.
            let (mut first, mut last, mut own) = (RECT::default(), RECT::default(), RECT::default());
            for (control, rect) in [(group[0], &mut first), (group[group.len() - 1], &mut last), (button, &mut own)] {
                let _ = GetWindowRect(control, rect);
            }
            let whole = RECT { left: first.left - own.left, right: last.right - own.left, ..r };
            draw::round(dc, whole, radius, c.track);
            let checked = send(button, BM_GETCHECK, 0, 0) == BST_CHECKED.0 as isize;
            let pill = draw::inset(r, self.px(2));
            if checked && c.is_high_contrast {
                draw::round(dc, pill, radius - line, c.accent);
            } else if checked {
                draw::round(dc, pill, radius - line, c.border);
                draw::round(dc, draw::inset(pill, line), radius - line * 2, c.button);
            }
            if c.is_high_contrast {
                draw::outline(dc, whole, radius, c.border, line, false);
            }
            label = match checked {
                true if c.is_high_contrast => c.on_accent,
                true => c.text,
                false if hot => c.text,
                false => c.gray,
            };
        } else {
            let primary = enabled && (button == self.hint_button || button == self.update || button == self.again && self.is_outdated.get());
            let (border, back) = match primary {
                true if hot || pressed => (c.accent_hot, c.accent_hot),
                true => (c.accent, c.accent),
                false if !enabled => (c.line, c.panel),
                false => (c.border, if pressed { c.button_pressed } else if hot { c.button_hot } else { c.button }),
            };
            draw::round(dc, r, radius, border);
            draw::round(dc, draw::inset(r, line), radius - line, back);
            label = if primary { c.on_accent } else if enabled { c.text } else { c.faint };
        }
        draw::text(dc, self.font.get(), &text_of(button), r, label, DT_CENTER);
        if self.has_visible_focus(button) {
            draw::outline(dc, r, radius, c.text, line * 2, false);
        }
    }

    unsafe fn draw_slider(&self, draw: &NMCUSTOMDRAW) {
        let (c, dc) = (self.colors.get(), draw.hdc);
        let mut r = RECT::default();
        let _ = GetClientRect(self.slider, &mut r);
        let settings = self.settings();
        let accent = if settings.mode == Mode::Lossless { c.faint } else { c.accent };
        draw::fill(dc, r, c.panel);
        let (radius, half_line) = (self.px(9), self.px(2));
        let (x, y) = (radius + (r.right - radius * 2) * (settings.quality - 30) / 70, r.bottom / 2);
        let line = RECT { left: 0, top: y - half_line, right: r.right, bottom: y + half_line };
        draw::round(dc, line, half_line, if c.is_high_contrast { c.gray } else { c.border });
        draw::round(dc, RECT { right: x, ..line }, half_line, accent);
        let circle = |radius: i32, color| draw::round(dc, RECT { left: x - radius, top: y - radius, right: x + radius, bottom: y + radius }, radius, color);
        circle(radius, c.border);
        circle(radius - self.px(1).max(1), c.button);
        circle(self.px(if GetCapture() == self.slider { 4 } else { 5 }), accent);
        if self.has_visible_focus(self.slider) {
            draw::outline(dc, r, self.px(5), c.text, self.px(2), false);
        }
    }

    unsafe fn draw_header(&self, draw: &NMCUSTOMDRAW) -> LRESULT {
        let (c, header, dc) = (self.colors.get(), draw.hdr.hwndFrom, draw.hdc);
        let mut client = RECT::default();
        let _ = GetClientRect(header, &mut client);
        let background = |r: RECT| {
            draw::fill(dc, r, c.list);
            draw::fill(dc, RECT { left: r.left.max(self.px(CELL)), top: r.bottom - 1, ..r }, c.line);
        };
        LRESULT(if draw.dwDrawStage == CDDS_PREPAINT {
            CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT
        } else if draw.dwDrawStage == CDDS_ITEMPREPAINT {
            background(draw.rc);
            if let Some((title, _)) = COLUMNS.get(draw.dwItemSpec) {
                let r = RECT { left: draw.rc.left + self.px(CELL), ..draw.rc };
                draw::text(dc, self.small_font.get(), &title.to_string().unwrap_or_default(), r, c.gray, DT_LEFT);
            }
            CDRF_SKIPDEFAULT
        } else {
            if draw.dwDrawStage == CDDS_POSTPAINT {
                let mut last = RECT::default();
                send(header, HDM_GETITEMRECT, COLUMNS.len() - 1, &mut last as *mut _ as isize);
                background(RECT { left: last.right, ..client });
            }
            CDRF_DODEFAULT
        } as isize)
    }

    unsafe fn row_rect(&self, row: usize) -> RECT {
        let mut r = RECT { left: LVIR_BOUNDS as i32, ..Default::default() };
        send(self.list, LVM_GETITEMRECT, row, &mut r as *mut _ as isize);
        r
    }

    unsafe fn draw_row(&self, draw: &NMCUSTOMDRAW) {
        let (c, dc, row) = (self.colors.get(), draw.hdc, draw.dwItemSpec);
        let bounds = self.row_rect(row);
        let mut client = RECT::default();
        let _ = GetClientRect(self.list, &mut client);
        let line = RECT { left: 0, right: client.right, ..bounds };
        draw::fill(dc, line, c.list);
        let selected = send(self.list, LVM_GETITEMSTATE, row, LVIS_SELECTED.0 as isize) != 0;
        let pill = RECT { left: 0, top: line.top + self.px(1), right: line.right - self.px(MARGIN - CELL), bottom: line.bottom - self.px(1) };
        if selected || draw.uItemState.contains(CDIS_HOT) {
            draw::round(dc, pill, self.px(5), if selected { c.row_selected } else { c.row_hot });
            if c.is_high_contrast {
                draw::outline(dc, pill, self.px(5), if selected { c.accent } else { c.border }, self.px(if selected { 2 } else { 1 }), false);
            }
        }
        // Nothing was compressed, so the reason gets the space of the sizes too.
        let is_failed = matches!(self.items.borrow().get(row), Some(Item { state: State::Failed(_), .. }));
        let (mut left, mut right) = (bounds.left, bounds.left);
        for column in 0..COLUMNS.len() {
            right += send(self.list, LVM_GETCOLUMNWIDTH, column, 0) as i32;
            let mut cell = RECT { left: left + self.px(CELL), right: (right - self.px(CELL)).min(pill.right - self.px(CELL)), ..line };
            for (text, color) in self.content(row, column) {
                draw::text(dc, self.font.get(), &text, cell, color, DT_LEFT);
                cell.left += draw::text_width(dc, self.font.get(), &text) + self.px(6);
            }
            if !(is_failed && column > 0) {
                left = right;
            }
        }
    }

    /// Hides the column lines that the Explorer theme draws there.
    unsafe fn draw_below_rows(&self, dc: HDC) {
        let count = send(self.list, LVM_GETITEMCOUNT, 0, 0) as usize;
        let mut rest = RECT::default();
        let _ = GetClientRect(self.list, &mut rest);
        if count > 0 {
            rest.top = self.row_rect(count - 1).bottom;
        }
        if rest.top < rest.bottom {
            draw::fill(dc, rest, self.colors.get().list);
        }
    }
}

/// Sends a message to the window from any thread.
fn poster(window: HWND, sender: Sender<Message>) -> impl Fn(Message) + Clone + Send + 'static {
    let window = window.0 as usize;
    move |message| {
        if sender.send(message).is_ok() {
            let _ = unsafe { PostMessageW(Some(HWND(window as _)), WM_NEWS, WPARAM(0), LPARAM(0)) };
        }
    }
}
