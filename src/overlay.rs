//! Win32 video overlay button (IDM-style): a native topmost window
//! positioned over the browser's video element. The browser extension
//! sends the video's screen coordinates via the native messaging host;
//! the GUI creates this overlay window to show a "Download this video"
//! button that floats above the video, exactly like IDMan.exe does.
//!
//! The overlay is a borderless topmost window with:
//!   - A blue button face showing "Download this video (FORMAT)"
//!   - A dropdown menu on click showing available resolutions/qualities
//!   - Win32-painted (GDI), no egui dependency — matches IDM's native look
//!
//! Visibility rules (important):
//!   - The overlay only ever shows over a video that is playing in a web
//!     browser: the window physically on top of the video must belong to a
//!     known browser process. When another program covers the video (or the
//!     browser is minimized / behind other windows) the overlay hides - it
//!     never floats over unrelated apps or screens.
//!   - The pill auto-hides until hovered: idle it is fully transparent and
//!     click-through (`WS_EX_TRANSPARENT` + alpha 0), so it covers nothing
//!     and blocks no video clicks; moving the cursor into its rectangle
//!     wakes it (alpha 230, clickable), leaving re-hides it. An open
//!     dropdown always keeps it visible.
//!   - The reported geometry must be plausible; stale or zeroed
//!     coordinates are rejected instead of being clamped to (0, 0).
//!   - The extension heartbeat must be fresh. When updates stop (video
//!     paused/closed, browser closed, app relaunched with a leftover
//!     `overlay.json`) the overlay hides itself.
//!   - Repaints/repositions are skipped when nothing changed so the
//!     button cannot flicker.

#![cfg(windows)]
#![allow(dead_code, unused_variables, unused_imports)]

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// Shared state between the GUI thread and the overlay window thread.

/// One selectable stream in the dropdown. The extension supplies the label
/// ("1080p", "Audio"), a detail line ("HLS · 5.0 Mbps · 84 MB") and the URL
/// that must be queued when the row is clicked.
#[derive(Clone, PartialEq)]
pub struct QualityRow {
    pub label: String,
    pub detail: String,
    pub url: String,
    pub kind: String,
    pub height: i32,
    pub format: String,
    pub container: String,
}

/// Decoded preview frame (BGRA, top-down) shown in the menu header.
pub struct Poster {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

pub struct OverlayUpdate {
    pub url: String,
    pub referer: String,
    pub title: String,
    pub format: String,
    pub site: String,
    pub duration: String,
    pub qualities: Vec<QualityRow>,
    pub poster: Option<Poster>,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub dpr: f32,
}

pub struct OverlayState {
    /// Whether the overlay should be visible (data present + fresh).
    pub visible: AtomicBool,
    /// Screen-space rect of the video element: (x, y, width, height).
    pub x: AtomicI32,
    pub y: AtomicI32,
    pub w: AtomicI32,
    pub h: AtomicI32,
    /// Video URL to download when clicked.
    pub url: std::sync::Mutex<String>,
    /// Page URL to send as the download referrer.
    pub referer: std::sync::Mutex<String>,
    /// Friendly title / file name shown in the menu header.
    pub title: std::sync::Mutex<String>,
    /// Video format label (MP4, M3U8, WEBM, etc).
    pub format: std::sync::Mutex<String>,
    /// Page host shown under the title ("youtube.com").
    pub site: std::sync::Mutex<String>,
    /// Playing duration ("1:24:03"), when the page reports one.
    pub duration: std::sync::Mutex<String>,
    /// Available qualities (label, detail, url, kind, height, format, container).
    pub qualities: std::sync::Mutex<Vec<QualityRow>>,
    /// Preview frame for the header thumbnail.
    pub poster: std::sync::Mutex<Option<Arc<Poster>>>,
    /// Currently selected quality index (-1 = show main button).
    pub menu_open: AtomicBool,
    /// Overlay window handle.
    pub hwnd: AtomicI32,
    /// Stop signal for the overlay thread.
    pub shutdown: AtomicBool,
    /// Time of the last fresh video update from the extension.
    last_feed: Mutex<Option<Instant>>,
    /// When a `videoOverlayHide` was received but not acted on yet (debounce).
    pending_hide: Mutex<Option<Instant>>,
    /// Whether the native window is currently shown.
    shown: AtomicBool,
    /// Last geometry pushed to the window (avoids needless repaints).
    last_x: AtomicI32,
    last_y: AtomicI32,
    last_w: AtomicI32,
    last_h: AtomicI32,
}

impl Default for OverlayState {
    fn default() -> Self {
        Self {
            visible: AtomicBool::new(false),
            x: AtomicI32::new(0),
            y: AtomicI32::new(0),
            w: AtomicI32::new(0),
            h: AtomicI32::new(0),
            url: std::sync::Mutex::new(String::new()),
            referer: std::sync::Mutex::new(String::new()),
            title: std::sync::Mutex::new(String::new()),
            format: std::sync::Mutex::new(String::new()),
            site: std::sync::Mutex::new(String::new()),
            duration: std::sync::Mutex::new(String::new()),
            qualities: std::sync::Mutex::new(Vec::new()),
            poster: std::sync::Mutex::new(None),
            menu_open: AtomicBool::new(false),
            hwnd: AtomicI32::new(0),
            shutdown: AtomicBool::new(false),
            last_feed: Mutex::new(None),
            pending_hide: Mutex::new(None),
            shown: AtomicBool::new(false),
            last_x: AtomicI32::new(i32::MIN),
            last_y: AtomicI32::new(i32::MIN),
            last_w: AtomicI32::new(0),
            last_h: AtomicI32::new(0),
        }
    }
}

/// IDM-style "Download this video" panel. The button is a labelled pill -
/// download glyph, the words "Download this video" and a dropdown chevron -
/// so the option is unmistakably visible over the video. Clicking it opens a
/// dropdown box under the pill with a preview frame, the page title and one
/// row per stream (resolution + bitrate); clicking a row starts that stream.
const BTN_W: i32 = 190;
const BTN_H: i32 = 32;
const MENU_W: i32 = 420;
const MENU_HEADER_H: i32 = 92;
const MENU_ITEM_H: i32 = 40;
/// How many detected streams the dropdown lists. IDM/VDH list the whole set of
/// detected qualities; twelve 40 px rows (32 + 92 + 480 = 604 px) still fit a
/// 768 px work area and the panel clamps to the monitor anyway.
const MAX_MENU_ITEMS: usize = 12;
/// Preview thumbnail box inside the menu header (16:9 fitted).
const POSTER_W: i32 = 120;
const POSTER_H: i32 = 68;

/// A video smaller than this is not "playing in a browser window" - it is
/// usually a thumbnail, an ad slot or a bad coordinate report.
const MIN_VIDEO_W: i32 = 160;
const MIN_VIDEO_H: i32 = 90;
/// Hide when no heartbeat arrived for this long (extension sends every ~2 s).
const STALE_AFTER: Duration = Duration::from_millis(6000);
/// A `videoOverlayHide` is only honoured after this grace, so a hide that races
/// with the next show does not make the panel blink (pages with many autoplaying
/// previews and separate audio frames send hide/show pairs close together).
const HIDE_GRACE: Duration = Duration::from_millis(700);
/// How often the overlay thread re-checks freshness and the foreground app.
const TIMER_MS: u32 = 250;
/// Auto-hide alphas: an idle pill is fully transparent, an engaged one uses
/// the semi-transparency it always had.
const ACTIVE_ALPHA: u8 = 230;
const IDLE_ALPHA: u8 = 0;
/// Cursor polling interval while the pill is hidden (fast enough to feel
/// instant) versus while it is shown (the ordinary freshness tick).
const IDLE_POLL_MS: u32 = 80;
const ACTIVE_POLL_MS: u32 = TIMER_MS;
/// Grace before the overlay is hidden after the video stops being visible on
/// screen, so Alt-Tab / snap-layout transitions cannot make it blink.
const OCCLUDE_GRACE: Duration = Duration::from_millis(600);

const COLOR_BTN_FACE: u32 = 0x00A94F1A; // #1A4FAC in BGR
const COLOR_BTN_FACE_HOVER: u32 = 0x00D96325; // #2563D9 in BGR
const COLOR_BTN_TEXT: u32 = 0x00FFFFFF;
const COLOR_MENU_FACE: u32 = 0x00FFFFFF;
const COLOR_MENU_ROW_ALT: u32 = 0x00F7F8FA;
const COLOR_MENU_HEADER: u32 = 0x00F1F3F5;
const COLOR_MENU_BORDER: u32 = 0x00D8DCE1;
const COLOR_MENU_TEXT: u32 = 0x002E2E2E;
const COLOR_MENU_MUTED: u32 = 0x00686868;
const COLOR_MENU_ITEM_HOVER: u32 = 0x00D96325;
const COLOR_BADGE_4K: u32 = 0x008B4FD9; // purple
const COLOR_BADGE_FHD: u32 = 0x00AC4F1A; // blue
const COLOR_BADGE_HD: u32 = 0x008D7A17; // teal
const COLOR_BADGE_SD: u32 = 0x00808080; // grey
const COLOR_BADGE_AUDIO: u32 = 0x002A6FB0; // amber-blue

/// Executables that host a playing video. Anything else (the DM Ultra
/// window, Explorer, a media player, the desktop) never gets the button.
const BROWSER_EXES: &[&str] = &[
    "chrome.exe",
    "chrome_proxy.exe",
    "msedge.exe",
    "msedgewebview2.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "opera_gx.exe",
    "vivaldi.exe",
    "chromium.exe",
    "thorium.exe",
    "librewolf.exe",
    "waterfox.exe",
    "floorp.exe",
    "zen.exe",
    "arc.exe",
];

// Win32 FFI
#[link(name = "user32")]
extern "system" {
    fn CreateWindowExW(
        dw_ex_style: u32,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: u32,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        hwnd_parent: isize,
        h_menu: isize,
        h_instance: isize,
        lp_param: *const core::ffi::c_void,
    ) -> isize;
    fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn DestroyWindow(hwnd: isize) -> i32;
    fn RegisterClassExW(lp_wnd_class: *const WNDCLASSEXW) -> u16;
    fn ShowWindow(hwnd: isize, n_cmd_show: i32) -> i32;
    fn UpdateWindow(hwnd: isize) -> i32;
    fn BeginPaint(hwnd: isize, paint: *mut PAINTSTRUCT) -> isize;
    fn EndPaint(hwnd: isize, paint: *const PAINTSTRUCT) -> i32;
    fn SetWindowPos(
        hwnd: isize,
        hwnd_insert_after: isize,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        u_flags: u32,
    ) -> i32;
    fn SetLayeredWindowAttributes(hwnd: isize, cr_key: u32, b_alpha: u8, dw_flags: u32) -> i32;
    fn GetSystemMetrics(n_index: i32) -> i32;
    fn SetFocus(hwnd: isize) -> isize;
    fn InvalidateRect(hwnd: isize, lp_rect: *const core::ffi::c_void, b_erase: i32) -> i32;
    fn TrackMouseEvent(lp_event_track: *const TRACKMOUSEEVENT) -> i32;
    fn GetCursorPos(lp_point: *mut POINT) -> i32;
    fn ScreenToClient(hwnd: isize, lp_point: *mut POINT) -> i32;

    fn GetForegroundWindow() -> isize;
    fn WindowFromPoint(pt: POINT) -> isize;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn GetWindowLongPtrW(hwnd: isize, n_index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: isize, n_index: i32, dw_new_long: isize) -> isize;
    fn SetTimer(
        hwnd: isize,
        n_id_event: usize,
        u_elapse: u32,
        lp_timer_func: *const core::ffi::c_void,
    ) -> usize;
    fn EnumWindows(lp_enum_func: extern "system" fn(isize, isize) -> i32, l_param: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
    fn GetClassNameW(hwnd: isize, lp_class_name: *mut u16, n_max_count: i32) -> i32;
    fn GetWindowRect(hwnd: isize, lp_rect: *mut RECT) -> i32;
    fn IsIconic(hwnd: isize) -> i32;
    fn MonitorFromRect(lprc: *const RECT, dw_flags: u32) -> isize;
    fn GetMonitorInfoW(hmonitor: isize, lpmi: *mut MONITORINFO) -> i32;

    fn GetMessageW(
        lp_msg: *mut MSG,
        hwnd: isize,
        w_msg_filter_min: u32,
        w_msg_filter_max: u32,
    ) -> isize;
    fn TranslateMessage(lp_msg: *const MSG) -> i32;
    fn DispatchMessageW(lp_msg: *const MSG) -> isize;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> isize;
    fn DeleteObject(hObject: isize) -> i32;
    fn FillRect(hdc: isize, lp_rect: *const RECT, h_brush: isize) -> i32;
    fn FrameRect(hdc: isize, lp_rect: *const RECT, h_brush: isize) -> i32;
    fn SetBkMode(hdc: isize, mode: i32) -> i32;
    fn SetTextColor(hdc: isize, color: u32) -> u32;
    fn TextOutW(hdc: isize, x: i32, y: i32, lp_string: *const u16, c: i32) -> i32;
    fn DrawTextW(
        hdc: isize,
        lpch_text: *const u16,
        cch_text: i32,
        lp_rect: *mut RECT,
        format: u32,
    ) -> i32;
    fn StretchDIBits(
        hdc: isize,
        x_dest: i32,
        y_dest: i32,
        dest_width: i32,
        dest_height: i32,
        x_src: i32,
        y_src: i32,
        src_width: i32,
        src_height: i32,
        lp_bits: *const core::ffi::c_void,
        lp_bits_info: *const BITMAPINFO,
        usage: u32,
        rop: u32,
    ) -> i32;
    fn CreateFontW(
        c_height: i32,
        c_width: i32,
        c_escapement: i32,
        c_orientation: i32,
        c_weight: i32,
        b_italic: u32,
        b_underline: u32,
        b_strike_out: u32,
        i_char_set: u32,
        i_out_precision: u32,
        i_clip_precision: u32,
        i_quality: u32,
        i_pitch_and_family: u32,
        lpsz_face: *const u16,
    ) -> isize;
    fn SelectObject(hdc: isize, hgdiobj: isize) -> isize;
    fn Rectangle(hdc: isize, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    fn SetDCPenColor(hdc: isize, color: u32) -> u32;
    fn GetStockObject(fn_object: i32) -> isize;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> isize;
    fn CreateThread(
        lp_thread_attributes: *const core::ffi::c_void,
        dw_stack_size: usize,
        lp_start_address: usize,
        lp_parameter: *const core::ffi::c_void,
        dw_creation_flags: u32,
        lp_thread_id: *mut u32,
    ) -> isize;
    fn GetCurrentThreadId() -> u32;
    fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> isize;
    fn QueryFullProcessImageNameW(
        h_process: isize,
        dw_flags: u32,
        lp_exe_name: *mut u16,
        lpdw_size: *mut u32,
    ) -> i32;
    fn CloseHandle(h_object: isize) -> i32;
}

#[repr(C)]
struct WNDCLASSEXW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(isize, u32, usize, isize) -> isize>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: isize,
    h_icon: isize,
    h_cursor: isize,
    hbr_background: isize,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: isize,
}

#[repr(C)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct BITMAPINFOHEADER {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
struct BITMAPINFO {
    bmi_header: BITMAPINFOHEADER,
    bmi_colors: [u32; 1],
}

#[repr(C)]
struct PAINTSTRUCT {
    hdc: isize,
    erase: i32,
    paint: RECT,
    restore: i32,
    inc_update: i32,
    reserved: [u8; 32],
}

#[repr(C)]
struct MONITORINFO {
    cb_size: u32,
    rc_monitor: RECT,
    rc_work: RECT,
    dw_flags: u32,
}

#[repr(C)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
struct MSG {
    hwnd: isize,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: POINT,
    l_private: u32,
}

#[repr(C)]
struct TRACKMOUSEEVENT {
    cb_size: u32,
    dw_flags: u32,
    hwnd_track: isize,
    dw_hover_time: u32,
}

const WM_PAINT: u32 = 0x000F;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DESTROY: u32 = 0x0002;
const WM_TIMER: u32 = 0x0113;
const WS_POPUP: u32 = 0x8000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SWP_FRAMECHANGED: u32 = 0x0020;
/// Window-long index of the extended style bits (GWL_EXSTYLE).
const GWL_EXSTYLE: i32 = -20;
const HWND_TOPMOST: isize = -1;
const LWA_COLORKEY: u32 = 0x0000_0001;
const LWA_ALPHA: u32 = 0x0000_0002;
/// Pixels painted with this exact colour render fully transparent (colour-key
/// layering). Used for the strip left of the pill when the menu is open, so it
/// shows the video through instead of stale pixels from the old layout.
const COLOR_KEY_TRANSPARENT: u32 = 0x00FF_00FF; // RGB(255,0,255) as COLORREF (BGR order)
const SM_CXSCREEN: i32 = 0;
const SM_CYSCREEN: i32 = 1;
const SM_XVIRTUALSCREEN: i32 = 76;
const SM_YVIRTUALSCREEN: i32 = 77;
const SM_CXVIRTUALSCREEN: i32 = 78;
const SM_CYVIRTUALSCREEN: i32 = 79;
const TRANSPARENT_BK: i32 = 1;
const TME_LEAVE: u32 = 0x0000_0002;
const SW_HIDE: i32 = 0;
const SW_SHOWNOACTIVATE: i32 = 4;
const MONITOR_DEFAULTTONEAREST: u32 = 2;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
/// Stock GDI object index for the default GUI font (wingdi.h).
const DEFAULT_GUI_FONT: i32 = 17;
const NULL_BRUSH: i32 = 5;

// DrawTextW flags.
const DT_CENTER: u32 = 0x0000_0001;
const DT_RIGHT: u32 = 0x0000_0002;
const DT_VCENTER: u32 = 0x0000_0004;
const DT_WORDBREAK: u32 = 0x0000_0010;
const DT_SINGLELINE: u32 = 0x0000_0020;
const DT_NOPREFIX: u32 = 0x0000_0800;
const DT_END_ELLIPSIS: u32 = 0x0000_8000;

// StretchDIBits.
const BI_RGB: u32 = 0;
const DIB_RGB_COLORS: u32 = 0;
const SRCCOPY: u32 = 0x00CC_0020;

// CreateFontW.
const FW_NORMAL: i32 = 400;
const FW_SEMIBOLD: i32 = 600;
const DEFAULT_CHARSET: u32 = 1;
const CLEARTYPE_QUALITY: u32 = 5;

static FONT_NORMAL: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
static FONT_BOLD: std::sync::OnceLock<isize> = std::sync::OnceLock::new();

/// Cached UI fonts (created once; GDI fonts live for the process lifetime).
fn ui_font(bold: bool) -> isize {
    let cell = if bold { &FONT_BOLD } else { &FONT_NORMAL };
    *cell.get_or_init(|| unsafe {
        let face: Vec<u16> = "Segoe UI".encode_utf16().chain(std::iter::once(0)).collect();
        CreateFontW(
            -14,
            0,
            0,
            0,
            if bold { FW_SEMIBOLD } else { FW_NORMAL },
            0,
            0,
            0,
            DEFAULT_CHARSET,
            0,
            0,
            CLEARTYPE_QUALITY,
            0,
            face.as_ptr(),
        )
    })
}

static OVERLAY_STATE: std::sync::OnceLock<Arc<OverlayState>> = std::sync::OnceLock::new();
static HOVERED: AtomicBool = AtomicBool::new(false);
static HOVERED_MENU_ITEM: AtomicI32 = AtomicI32::new(-1);
/// True while the pill is in its auto-hidden state: fully transparent and
/// click-through (`WS_EX_TRANSPARENT` + alpha 0). It keeps its position and
/// size, so waking it on hover is just a style + alpha flip.
static IDLE: AtomicBool = AtomicBool::new(true);
/// When the video first stopped being visible on screen. The overlay keeps
/// showing for `OCCLUDE_GRACE` afterwards so transient states (Alt-Tab,
/// snap-layout assist) cannot make it blink.
static OCCLUDED_SINCE: Mutex<Option<Instant>> = Mutex::new(None);
/// Last heartbeat modification time we parsed (nanoseconds since the epoch).
/// The GUI acts only on a changed `overlay.json` (D-012); re-parsing an
/// unchanged file every frame used to spam `OVERLAY ignored update` and
/// re-drive the window needlessly.
static LAST_HEARTBEAT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn state() -> &'static Arc<OverlayState> {
    OVERLAY_STATE.get_or_init(|| Arc::new(OverlayState::default()))
}

/// Is the video rectangle plausible for a browser video? Rejects the
/// zeroed / tiny / off-screen coordinates that used to make the button
/// flash at the top-left of the screen.
fn geometry_ok(x: i32, y: i32, w: i32, h: i32) -> bool {
    if w < MIN_VIDEO_W || h < MIN_VIDEO_H {
        return false;
    }
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if vw <= 0 || vh <= 0 {
            return true; // no virtual-screen info: fall back to the size check
        }
        // Require a meaningful part of the video to be on-screen.
        let ix = (x + w).min(vx + vw) - x.max(vx);
        let iy = (y + h).min(vy + vh) - y.max(vy);
        ix > 0 && iy > 0 && (ix as i64 * iy as i64) * 4 >= (w as i64 * h as i64)
    }
}

/// Update the overlay with new video info from the browser extension.
pub fn update_overlay(update: OverlayUpdate) {
    let OverlayUpdate {
        url,
        referer,
        title,
        format,
        site,
        duration,
        qualities,
        poster,
        x,
        y,
        w,
        h,
        dpr,
    } = update;

    // The extension reports the video rect in CSS pixels. Win32 (and this
    // process, which is per-monitor DPI aware) works in device pixels, so on a
    // scaled display every coordinate must be multiplied by the device pixel
    // ratio before the geometry checks. Without this the rect missed the
    // browser window and the panel could never appear.
    let scale = if dpr.is_finite() && (0.5..=4.0).contains(&dpr) {
        dpr
    } else {
        1.0
    };
    let screen_x = (x as f32 * scale).round() as i32;
    let screen_y = (y as f32 * scale).round() as i32;
    let width = (w as f32 * scale).round() as i32;
    let height = (h as f32 * scale).round() as i32;
    // Never show the button for an empty URL or nonsense geometry.
    if url.trim().is_empty() || !geometry_ok(screen_x, screen_y, width, height) {
        crate::logfile::log(
            "OVERLAY",
            &format!(
                "ignored update: url_empty={} rect=({screen_x},{screen_y}) {width}x{height}",
                url.trim().is_empty()
            ),
        );
        hide_overlay();
        return;
    }

    let st = state();
    let was_visible = st.visible.load(Ordering::Relaxed);
    // Derive a friendly title from the URL if none was supplied.
    let title = if title.trim().is_empty() {
        url.rsplit('/').next().unwrap_or(&url).split('?').next().unwrap_or(&url).to_string()
    } else {
        title
    };
    let video_changed = {
        let mut u = st.url.lock().unwrap();
        let mut r = st.referer.lock().unwrap();
        let mut t = st.title.lock().unwrap();
        let mut f = st.format.lock().unwrap();
        let mut s = st.site.lock().unwrap();
        let mut d = st.duration.lock().unwrap();
        let changed = *u != url
            || *r != referer
            || *t != title
            || *f != format
            || *s != site
            || *d != duration;
        *u = url.clone();
        *r = referer;
        *t = title;
        *f = format.clone();
        *s = site;
        *d = duration;
        changed
    };
    // Ensure at least one selectable entry.
    let mut qualities = qualities;
    if qualities.is_empty() {
        qualities.push(QualityRow {
            label: format.to_uppercase() + " - Original",
            detail: String::new(),
            url: url.clone(),
            kind: "video".into(),
            height: 0,
            format: format.clone(),
            container: String::new(),
        });
    }
    let qualities_changed = {
        let mut current = st.qualities.lock().unwrap();
        let changed = *current != qualities;
        *current = qualities;
        changed
    };
    let poster_changed = match poster {
        Some(frame) => {
            crate::logfile::log(
                "OVERLAY",
                &format!("preview frame decoded: {}x{}", frame.width, frame.height),
            );
            let mut current = st.poster.lock().unwrap();
            *current = Some(Arc::new(frame));
            true
        }
        None => false,
    };
    st.x.store(screen_x, Ordering::Relaxed);
    st.y.store(screen_y, Ordering::Relaxed);
    st.w.store(width, Ordering::Relaxed);
    st.h.store(height, Ordering::Relaxed);
    st.visible.store(true, Ordering::Relaxed);
    // A fresh show cancels any pending hide, so a hide/show pair sent close
    // together keeps the panel visible instead of making it blink.
    if let Ok(mut g) = st.pending_hide.lock() {
        *g = None;
    }
    *st.last_feed.lock().unwrap() = Some(Instant::now());
    if !was_visible {
        crate::logfile::log(
            "OVERLAY",
            &format!("show candidate: {} ({format}) at ({screen_x},{screen_y}) {width}x{height}", url),
        );
    }

    // If the overlay thread hasn't started yet, start it; otherwise
    // re-evaluate visibility (the foreground app may have changed).
    if st.hwnd.load(Ordering::Relaxed) == 0 {
        spawn_overlay_thread();
    } else {
        let hwnd = st.hwnd.load(Ordering::Relaxed) as isize;
        refresh_window(hwnd, video_changed || qualities_changed || poster_changed);
    }
}

/// Hide the overlay (when the page changes or the video goes away).
pub fn hide_overlay() {
    let st = state();
    let was_visible = st.visible.swap(false, Ordering::Relaxed);
    st.menu_open.store(false, Ordering::Relaxed);
    if let Ok(mut g) = st.pending_hide.lock() {
        *g = None;
    }
    *st.last_feed.lock().unwrap() = None;
    st.url.lock().unwrap().clear();
    st.referer.lock().unwrap().clear();
    st.format.lock().unwrap().clear();
    st.site.lock().unwrap().clear();
    st.duration.lock().unwrap().clear();
    st.qualities.lock().unwrap().clear();
    *st.poster.lock().unwrap() = None;
    let hwnd = st.hwnd.load(Ordering::Relaxed) as isize;
    if hwnd != 0 {
        hide_window(hwnd);
    }
    if was_visible {
        crate::logfile::log("OVERLAY", "hidden");
    }
}

/// Turn a page title into a safe file stem (`<>:"/\|?*` removed, dots and
/// spaces trimmed, length capped so the full name stays under MAX_PATH).
fn sanitize_file_stem(value: &str) -> String {
    let mut stem: String = value
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if (c as u32) < 0x20 => ' ',
            c => c,
        })
        .collect();
    stem = stem.split_whitespace().collect::<Vec<_>>().join(" ");
    let stem = stem.trim_matches(|c: char| c == '.' || c == ' ').to_string();
    if stem.chars().count() > 110 {
        stem.chars().take(110).collect::<String>().trim_end().to_string()
    } else {
        stem
    }
}

/// Container extension for the queued file. HLS media playlists are MPEG-TS
/// unless the playlist carried `#EXT-X-MAP` (fMP4); naming the file after the
/// real container keeps the download playable without a remux step.
fn quality_extension(row: &QualityRow) -> String {
    if row.kind == "audio" {
        return "m4a".into();
    }
    match row.container.as_str() {
        "mp4" => return "mp4".into(),
        "ts" => return "ts".into(),
        _ => {}
    }
    match row.format.to_ascii_lowercase().as_str() {
        "m3u8" => "ts".into(),
        "mpd" => "mp4".into(),
        "webm" | "mkv" | "mov" | "flv" | "avi" | "mp4" => row.format.to_ascii_lowercase(),
        "mp3" | "m4a" | "aac" | "ogg" | "opus" | "wav" | "flac" => row.format.to_ascii_lowercase(),
        _ => "mp4".into(),
    }
}

/// Short quality tag used inside the file name ("1080p", "Audio"). Only
/// resolution-derived tags are emitted - labels like "MP4 - Original" or
/// "2500 kbps" stay out of the file name.
fn quality_short_label(row: &QualityRow) -> String {
    if row.height > 0 {
        return format!("{}p", row.height);
    }
    if row.kind == "audio" {
        return "Audio".into();
    }
    let m = row
        .label
        .split(|c: char| !(c.is_ascii_digit() || c == 'x' || c == 'X'))
        .find(|part| part.contains('x') || part.contains('X'));
    if let Some(part) = m {
        if let Some((_, h)) = part.split_once(|c: char| c == 'x' || c == 'X') {
            if let Ok(height) = h.parse::<i32>() {
                if height > 0 {
                    return format!("{height}p");
                }
            }
        }
    }
    // "720p" / "1080p60" style tags inside the label (IDM writes them).
    let bytes = row.label.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let run = i - start;
            if (3..=4).contains(&run)
                && i < bytes.len()
                && (bytes[i] == b'p' || bytes[i] == b'P')
                && (i + 1 >= bytes.len() || !bytes[i + 1].is_ascii_digit())
            {
                if let Ok(height) = row.label[start..i].parse::<i32>() {
                    return format!("{height}p");
                }
            }
        } else {
            i += 1;
        }
    }
    String::new()
}

/// Minimal standard base64 decoder (the extension sends the preview frame as a
/// `data:image/jpeg;base64,...` URL; no crate dependency is needed for this).
fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for byte in input.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buffer = (buffer << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xFF) as u8);
            buffer &= (1u32 << bits) - 1;
        }
    }
    Some(out)
}

/// Decode the preview JPEG/PNG and scale it into the header thumbnail box.
fn decode_poster(data_url: &str) -> Option<Poster> {
    let payload = data_url.split_once(',')?.1;
    let bytes = base64_decode(payload)?;
    if bytes.len() < 64 {
        return None;
    }
    let image = image::load_from_memory(&bytes).ok()?;
    let rgba = image.to_rgba8();
    let (src_w, src_h) = rgba.dimensions();
    if src_w == 0 || src_h == 0 {
        return None;
    }
    let scale = (POSTER_W as f32 / src_w as f32)
        .min(POSTER_H as f32 / src_h as f32)
        .min(1.0);
    let width = ((src_w as f32 * scale).round() as u32).max(1);
    let height = ((src_h as f32 * scale).round() as u32).max(1);
    let resized = image::imageops::resize(&rgba, width, height, image::imageops::FilterType::Triangle);
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for pixel in resized.pixels() {
        // GDI 32-bpp BI_RGB expects BGRA, top-down (negative DIB height).
        bgra.push(pixel[2]);
        bgra.push(pixel[1]);
        bgra.push(pixel[0]);
        bgra.push(255);
    }
    Some(Poster { width, height, bgra })
}

/// File name for a queued stream: the page title as the stem (falling back to
/// the URL's last segment, then "video"), the quality tag in parentheses when
/// one exists, and the real container extension - "<title> (1080p).ts".
fn suggested_filename(title: &str, row: &QualityRow) -> String {
    let mut stem = sanitize_file_stem(title);
    if stem.is_empty() {
        stem = sanitize_file_stem(
            row.url
                .rsplit('/')
                .next()
                .unwrap_or("video")
                .split('?')
                .next()
                .unwrap_or("video"),
        );
    }
    if stem.is_empty() {
        stem = "video".into();
    }
    let quality = quality_short_label(row);
    let extension = quality_extension(row);
    // A URL-derived stem often already ends in the extension ("clip.mp4");
    // never append it twice.
    let stem = if stem
        .to_ascii_lowercase()
        .ends_with(&format!(".{extension}"))
    {
        stem[..stem.len() - extension.len() - 1].to_string()
    } else {
        stem
    };
    if quality.is_empty() {
        format!("{stem}.{extension}")
    } else {
        format!("{stem} ({quality}).{extension}")
    }
}

fn queue_video_download(row: &QualityRow) {
    let label = if row.label.is_empty() {
        row.url.clone()
    } else {
        row.label.clone()
    };
    let pending = crate::state::state_dir().join("pending");
    if let Err(error) = std::fs::create_dir_all(&pending) {
        crate::logfile::log(
            "OVERLAY",
            &format!("could not queue {label}: create pending directory: {error}"),
        );
        return;
    }

    let stamp = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => duration.as_nanos(),
        Err(error) => {
            crate::logfile::log(
                "OVERLAY",
                &format!("could not queue {label}: system clock error: {error}"),
            );
            return;
        }
    };
    let st = state();
    let referer = st.referer.lock().unwrap().clone();
    let title = st.title.lock().unwrap().clone();
    let filename = suggested_filename(&title, row);
    // The GUI honours `filename` when it creates the download, so the saved
    // file is a video name, not "index.m3u8" or "master".
    let payload = serde_json::json!({
        "url": row.url,
        "referer": referer,
        "filename": filename,
    })
    .to_string();
    let path = pending.join(format!("{stamp}.json"));
    if let Err(error) = std::fs::write(&path, payload) {
        crate::logfile::log(
            "OVERLAY",
            &format!("could not queue {label} at {}: {error}", path.display()),
        );
        return;
    }
    crate::logfile::log("OVERLAY", &format!("queued: {label} -> {filename}"));
}

/// Called periodically by the GUI while it is alive. Hides the button as
/// soon as the heartbeat goes stale or the browser is no longer in front.
pub fn tick() {
    let st = state();
    // A `videoOverlayHide` is only honoured after HIDE_GRACE. Pages with many
    // autoplaying previews (and separate audio frames) send a hide moments
    // after each show; acting on it immediately made the button blink on and
    // off so fast it looked like it never appeared. A genuine pause/close stops
    // the heartbeat, so this grace plus STALE_AFTER still hides the button.
    if st.visible.load(Ordering::Relaxed) {
        let due = st
            .pending_hide
            .lock()
            .ok()
            .and_then(|g| *g)
            .map(|t| t.elapsed() >= HIDE_GRACE)
            .unwrap_or(false);
        if due {
            if let Ok(mut g) = st.pending_hide.lock() {
                *g = None;
            }
            hide_overlay();
            return;
        }
    } else if let Ok(mut g) = st.pending_hide.lock() {
        *g = None;
    }
    let hwnd = st.hwnd.load(Ordering::Relaxed) as isize;
    if hwnd != 0 {
        refresh_window(hwnd, false);
    }
}

fn heartbeat_nanos(mtime: std::time::SystemTime) -> u64 {
    mtime
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

/// Poll `pending/overlay.json`, the heartbeat the native-messaging host writes
/// while a browser reports a playing video. Call once per GUI frame (the caller
/// skips it while the main window is being dragged).
///
/// Only a **changed** heartbeat is parsed (D-012); a heartbeat that went stale
/// hides the button. This replaces the old per-frame parse, which re-applied the
/// same payload every frame (log spam and needless window work).
pub fn poll_file() {
    let path = crate::state::state_dir().join("pending").join("overlay.json");
    let now = std::time::SystemTime::now();
    let fresh = std::fs::metadata(&path)
        .ok()
        .and_then(|m| m.modified().ok())
        .filter(|m| now.duration_since(*m).map(|d| d <= STALE_AFTER).unwrap_or(false));
    match fresh {
        Some(mtime) => {
            let stamp = heartbeat_nanos(mtime);
            let changed = LAST_HEARTBEAT.swap(stamp, Ordering::Relaxed) != stamp;
            if changed {
                if let Some(v) = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|data| serde_json::from_str::<serde_json::Value>(&data).ok())
                {
                    let action = v.get("action").and_then(|s| s.as_str()).unwrap_or("");
                    if action == "videoOverlayHide" {
                        // Debounce: schedule the hide instead of acting on it at
                        // once, so a hide that races with the next show does not
                        // make the panel flicker (handled in `tick`).
                        if let Ok(mut g) = state().pending_hide.lock() {
                            *g = Some(Instant::now());
                        }
                    } else {
                        let url = v.get("url").and_then(|s| s.as_str()).unwrap_or("");
                        let referer = v.get("referer").and_then(|s| s.as_str()).unwrap_or("");
                        let title = v.get("title").and_then(|s| s.as_str()).unwrap_or("");
                        let format = v.get("format").and_then(|s| s.as_str()).unwrap_or("");
                        let x = v.get("x").and_then(|n| n.as_i64()).unwrap_or(0) as i32;
                        let y = v.get("y").and_then(|n| n.as_i64()).unwrap_or(0) as i32;
                        let w = v.get("w").and_then(|n| n.as_i64()).unwrap_or(0) as i32;
                        let h = v.get("h").and_then(|n| n.as_i64()).unwrap_or(0) as i32;
                        let dpr = v
                            .get("dpr")
                            .and_then(|n| n.as_f64())
                            .map(|d| d as f32)
                            .unwrap_or(1.0);
                        let mut qualities = Vec::new();
                        if let Some(qs) = v.get("qualities").and_then(|q| q.as_array()) {
                            for q in qs {
                                let label = q.get("label").and_then(|s| s.as_str()).unwrap_or("");
                                let u = q.get("url").and_then(|s| s.as_str()).unwrap_or("");
                                if u.is_empty() {
                                    continue;
                                }
                                qualities.push(QualityRow {
                                    label: label.to_string(),
                                    detail: q
                                        .get("detail")
                                        .and_then(|s| s.as_str())
                                        .unwrap_or("")
                                        .to_string(),
                                    url: u.to_string(),
                                    kind: q
                                        .get("kind")
                                        .and_then(|s| s.as_str())
                                        .unwrap_or("video")
                                        .to_string(),
                                    height: q.get("height").and_then(|n| n.as_i64()).unwrap_or(0)
                                        as i32,
                                    format: q
                                        .get("format")
                                        .and_then(|s| s.as_str())
                                        .unwrap_or("")
                                        .to_string(),
                                    container: q
                                        .get("container")
                                        .and_then(|s| s.as_str())
                                        .unwrap_or("")
                                        .to_string(),
                                });
                            }
                        }
                        let site = v.get("site").and_then(|s| s.as_str()).unwrap_or("");
                        let duration = v.get("duration").and_then(|s| s.as_str()).unwrap_or("");
                        let poster = v
                            .get("poster")
                            .and_then(|s| s.as_str())
                            .filter(|data| data.starts_with("data:image/"))
                            .and_then(decode_poster);
                        update_overlay(OverlayUpdate {
                            url: url.to_string(),
                            referer: referer.to_string(),
                            title: title.to_string(),
                            format: format.to_string(),
                            site: site.to_string(),
                            duration: duration.to_string(),
                            qualities,
                            poster,
                            x,
                            y,
                            w,
                            h,
                            dpr,
                        });
                    }
                }
            } else {
                // Heartbeat unchanged but still fresh: keep the button alive
                // without repainting (the payload is identical to the last one).
                let st = state();
                *st.last_feed.lock().unwrap() = Some(Instant::now());
            }
        }
        None => {
            // Missing or older than STALE_AFTER: the video stopped playing,
            // the browser was closed, or the tab lost the heartbeat.
            let st = state();
            if st.visible.load(Ordering::Relaxed) || st.shown.load(Ordering::Relaxed) {
                hide_overlay();
            }
        }
    }
    tick();
}

/// Poll `pending/overlay.json` from a dedicated background thread.
///
/// `poll_file()` used to run only from the eframe `update()` loop. Once the
/// user minimized DM Ultra to the system tray the main window is parked
/// off-screen (or hidden), and eframe stops scheduling frames for it, so
/// `poll_file()` stopped running: the extension heartbeat went stale and the
/// floating button vanished over a still-playing video. This thread keeps the
/// overlay following the browser independently of the GUI frame loop and of
/// the window's visibility. Idempotent: only the first call starts the thread.
#[cfg(windows)]
pub fn spawn_poller() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("overlay-poller".into())
        .spawn(|| loop {
            std::thread::sleep(Duration::from_millis(300));
            // Cheap when nothing changed: a metadata() stat plus, at most,
            // one parse per new heartbeat (guarded by LAST_HEARTBEAT).
            poll_file();
        });
}

fn feed_is_fresh(st: &OverlayState) -> bool {
    st.last_feed
        .lock()
        .map(|g| g.map_or(false, |t| t.elapsed() <= STALE_AFTER))
        .unwrap_or(false)
}

/// The overlay is shown only while the video is actually on screen inside a
/// browser window: a fresh heartbeat AND `video_screen_active` (a browser is
/// the window physically on top of the video). Another program covering the
/// video, a minimized browser or a stale feed hides the button - it must never
/// float over unrelated apps or screens. `OCCLUDE_GRACE` keeps Alt-Tab /
/// snap-layout transitions from making it blink.
fn should_show(st: &OverlayState) -> bool {
    if !st.visible.load(Ordering::Relaxed) {
        return false;
    }
    if !feed_is_fresh(st) {
        st.visible.store(false, Ordering::Relaxed);
        return false;
    }
    if video_screen_active(st) {
        if let Ok(mut g) = OCCLUDED_SINCE.lock() {
            *g = None;
        }
        return true;
    }
    let mut g = OCCLUDED_SINCE.lock().unwrap();
    match *g {
        Some(since) => since.elapsed() < OCCLUDE_GRACE,
        None => {
            *g = Some(Instant::now());
            true
        }
    }
}

/// True when the video is actually visible on screen inside a browser window.
/// Focus is not required: the button is shown over the video whenever the
/// window physically on top of the video belongs to a browser (respecting
/// occlusion), so it works when another window (e.g. a terminal on a second
/// monitor) has keyboard focus. There is deliberately NO fallback that shows
/// the button just because some browser window exists somewhere - that
/// fallback used to pin the panel on top of every app and screen.
fn video_screen_active(st: &OverlayState) -> bool {
    unsafe {
        let vx = st.x.load(Ordering::Relaxed);
        let vy = st.y.load(Ordering::Relaxed);
        let vw = st.w.load(Ordering::Relaxed);
        let vh = st.h.load(Ordering::Relaxed);
        if vw <= 0 || vh <= 0 {
            return false;
        }
        let our_pid = std::process::id();

        // Fast path: the focused window is the browser showing the video.
        let fg = GetForegroundWindow();
        if fg != 0 && IsIconic(fg) == 0 && window_is_browser(fg) {
            let mut wr = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if GetWindowRect(fg, &mut wr) != 0 {
                let ix = (vx + vw).min(wr.right) - vx.max(wr.left);
                let iy = (vy + vh).min(wr.bottom) - vy.max(wr.top);
                if ix > 0 && iy > 0 {
                    return true;
                }
            }
        }

        // General path: the video must actually be visible on screen. Sampling
        // points inside it and checking that the window on top there belongs to
        // a browser keeps the button on the video when focus is elsewhere while
        // still hiding it when a non-browser window really covers the video.
        // Our own overlay window (if it is at a sample point) is skipped.
        let samples = [
            (vx + vw / 2, vy + vh / 2),
            (vx + (vw * 3) / 4, vy + vh / 2),
            (vx + vw / 2, vy + vh / 4),
            (vx + vw / 4, vy + vh / 2),
            (vx + vw / 2, vy + (vh * 3) / 4),
        ];
        for (px, py) in samples {
            let h = WindowFromPoint(POINT { x: px, y: py });
            if h == 0 {
                continue;
            }
            if window_pid(h) == our_pid {
                continue;
            }
            if window_is_browser(h) {
                return true;
            }
        }

        // Fallback: check if any visible browser window contains the video rect.
        // This handles cases where the browser is visible but not at the exact
        // sample points (e.g., the video is in a corner of the browser window).
        if visible_browser_contains(vx, vy, vw, vh) {
            return true;
        }

        // No "any browser window exists" fallback here on purpose: when the
        // sampling above found no browser on top of the video, another program
        // covers it (or the browser is gone) and the button must hide.
        fg_diag(&format!(
            "video {vx},{vy} {vw}x{vh} not visible within a browser; fg_exe={:?}",
            window_exe_name(fg)
        ));
        false
    }
}

/// Check if any visible browser window's rectangle contains the video rect.
/// This is a fallback for when the sample points don't hit the browser but
/// the browser is still visible and showing the video.
fn visible_browser_contains(vx: i32, vy: i32, vw: i32, vh: i32) -> bool {
    struct BrowserProbe {
        vx: i32,
        vy: i32,
        vw: i32,
        vh: i32,
        found: bool,
    }

    extern "system" fn probe_browser_window(hwnd: isize, lparam: isize) -> i32 {
        unsafe {
            let probe = &mut *(lparam as *mut BrowserProbe);
            if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                return 1; // continue enumeration
            }
            if !window_is_browser(hwnd) {
                return 1; // continue enumeration
            }
            let mut wr = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if GetWindowRect(hwnd, &mut wr) == 0 {
                return 1; // continue enumeration
            }
            // Check if the browser window contains a meaningful part of the video.
            let ix = (probe.vx + probe.vw).min(wr.right) - probe.vx.max(wr.left);
            let iy = (probe.vy + probe.vh).min(wr.bottom) - probe.vy.max(wr.top);
            if ix > 0 && iy > 0 {
                probe.found = true;
                return 0; // stop enumeration
            }
            1 // continue enumeration
        }
    }

    let mut probe = BrowserProbe { vx, vy, vw, vh, found: false };
    unsafe {
        EnumWindows(probe_browser_window, &mut probe as *mut BrowserProbe as isize);
    }
    probe.found
}

fn window_is_browser(hwnd: isize) -> bool {
    match window_exe_name(hwnd) {
        Some(exe) => BROWSER_EXES.contains(&exe.as_str()),
        None => {
            // OpenProcess was denied (the browser may run elevated or at a
            // different integrity level). Fall back to the window class, which
            // a Firefox/Waterfox window ("MozillaWindowClass") or a Chromium
            // window ("Chrome_WidgetWin_1") reports reliably.
            let class = window_class_name(hwnd).to_ascii_lowercase();
            class == "mozillawindowclass"
                || class == "chrome_widgetwin_1"
                || class == "chrome_widgetwin_0"
        }
    }
}

/// Lower-cased executable name of the process owning `hwnd`, if readable.
fn window_pid(hwnd: isize) -> u32 {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        pid
    }
}

fn window_exe_name(hwnd: isize) -> Option<String> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return None;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 || len == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        Some(
            path.rsplit(|c| c == '\\' || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase(),
        )
    }
}

/// Window class name of `hwnd` (empty when it cannot be read).
fn window_class_name(hwnd: isize) -> String {
    unsafe {
        let mut buf = [0u16; 256];
        let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

/// Throttled (once per 2 s) diagnostic explaining why the overlay is hidden, so
/// a rejected browser can be identified from the log.
fn fg_diag(reason: &str) {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let prev = LAST.load(Ordering::Relaxed);
    if now.saturating_sub(prev) >= 2000
        && LAST
            .compare_exchange(prev, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        crate::logfile::log("OVERLAY", &format!("hidden: {reason}"));
    }
}

fn hide_window(hwnd: isize) {
    let st = state();
    if st.shown.swap(false, Ordering::Relaxed) {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

/// True while the cursor is inside the overlay window's rectangle. The idle
/// pill is click-through (`WS_EX_TRANSPARENT`), so it never receives mouse
/// messages; the only way to wake it is to poll the cursor position.
fn cursor_in_overlay(hwnd: isize, st: &OverlayState) -> bool {
    let w = st.last_w.load(Ordering::Relaxed);
    let h = st.last_h.load(Ordering::Relaxed);
    if w <= 0 || h <= 0 {
        return false;
    }
    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut pt) == 0 {
            return false;
        }
        let mut local = pt;
        if ScreenToClient(hwnd, &mut local) == 0 {
            return false;
        }
        local.x >= 0 && local.y >= 0 && local.x < w && local.y < h
    }
}

/// Switch the pill between its auto-hidden state (alpha 0 + `WS_EX_TRANSPARENT`,
/// so it covers nothing and blocks no video clicks) and the engaged state
/// (fully painted, clickable). The window keeps its position and size in both
/// states, so waking it is just a style + alpha flip - no reposition, no
/// flicker. The cursor poll rate follows the state: fast while hidden so the
/// pill appears instantly, ordinary while shown.
fn set_engaged(hwnd: isize, engaged: bool) {
    let was_idle = IDLE.load(Ordering::Relaxed);
    if !engaged == was_idle {
        return; // already in the requested state
    }
    IDLE.store(!engaged, Ordering::Relaxed);
    unsafe {
        let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if engaged {
            ex &= !WS_EX_TRANSPARENT;
        } else {
            ex |= WS_EX_TRANSPARENT;
            HOVERED.store(false, Ordering::Relaxed);
            HOVERED_MENU_ITEM.store(-1, Ordering::Relaxed);
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
        let alpha = if engaged { ACTIVE_ALPHA } else { IDLE_ALPHA };
        SetLayeredWindowAttributes(
            hwnd,
            COLOR_KEY_TRANSPARENT,
            alpha,
            LWA_ALPHA | LWA_COLORKEY,
        );
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
        SetTimer(
            hwnd,
            1,
            if engaged { ACTIVE_POLL_MS } else { IDLE_POLL_MS },
            std::ptr::null(),
        );
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

/// Re-evaluate visibility and only touch the window when something
/// actually changed (prevents the repaint/ShowWindow flicker).
fn refresh_window(hwnd: isize, force_paint: bool) {
    let st = state();
    if should_show(st) {
        reposition_window(hwnd, force_paint);
        // Auto-hide: the pill only appears while the cursor is over it (or the
        // dropdown is open); otherwise it stays transparent and click-through.
        let engaged = st.menu_open.load(Ordering::Relaxed) || cursor_in_overlay(hwnd, st);
        set_engaged(hwnd, engaged);
    } else {
        IDLE.store(true, Ordering::Relaxed);
        hide_window(hwnd);
    }
}

fn monitor_work_area(x: i32, y: i32, w: i32, h: i32, height: i32) -> Option<RECT> {
    unsafe {
        let probe = RECT {
            left: x,
            top: y,
            right: x + w.max(1),
            bottom: y + h.max(1),
        };
        let mon = MonitorFromRect(&probe, MONITOR_DEFAULTTONEAREST);
        if mon == 0 {
            return None;
        }
        let mut mi = MONITORINFO {
            cb_size: std::mem::size_of::<MONITORINFO>() as u32,
            rc_monitor: RECT { left: 0, top: 0, right: 0, bottom: 0 },
            rc_work: RECT { left: 0, top: 0, right: 0, bottom: 0 },
            dw_flags: 0,
        };
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return None;
        }
        Some(mi.rc_work)
    }
}

fn reposition_window(hwnd: isize, force: bool) {
    let st = state();
    let vx = st.x.load(Ordering::Relaxed);
    let vy = st.y.load(Ordering::Relaxed);
    let vw = st.w.load(Ordering::Relaxed);
    let vh = st.h.load(Ordering::Relaxed);

    // Position the panel at the top-right of the video, inset by 12px.
    let mut bx = vx + vw - BTN_W - 12;
    let mut by = vy + 12;

    let menu_open = st.menu_open.load(Ordering::Relaxed);
    let height = if menu_open {
        BTN_H + MENU_HEADER_H + MENU_ITEM_H * st.qualities.lock().unwrap().len().min(MAX_MENU_ITEMS) as i32
    } else {
        BTN_H
    };
    let width = if menu_open { MENU_W } else { BTN_W };
    if menu_open {
        // The dropdown paints the pill at the window's right edge, so keep the
        // pill's right edge where it was and grow the panel leftward over the
        // video - the button must not teleport sideways when it opens.
        bx -= MENU_W - BTN_W;
    }

    // Keep the button inside the work area of the monitor that holds the
    // video (multi-monitor safe; never clamp to a phantom (0, 0)).
    if let Some(work) = monitor_work_area(vx, vy, vw, vh, height) {
        bx = bx.max(work.left).min((work.right - width).max(work.left));
        by = by.max(work.top).min((work.bottom - height).max(work.top));
    } else {
        let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let screen_h = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        bx = bx.max(0).min((screen_w - width).max(0));
        by = by.max(0).min((screen_h - height).max(0));
    }

    let shown = st.shown.load(Ordering::Relaxed);
    let same_pos = st.last_x.load(Ordering::Relaxed) == bx
        && st.last_y.load(Ordering::Relaxed) == by;
    let same_size = st.last_w.load(Ordering::Relaxed) == width
        && st.last_h.load(Ordering::Relaxed) == height;
    if shown && same_pos && same_size && !force {
        return; // nothing moved -> do not repaint (no flicker)
    }

    st.last_x.store(bx, Ordering::Relaxed);
    st.last_y.store(by, Ordering::Relaxed);
    st.last_w.store(width, Ordering::Relaxed);
    st.last_h.store(height, Ordering::Relaxed);

    unsafe {
        let flags = SWP_NOACTIVATE | if shown { 0 } else { SWP_SHOWWINDOW };
        SetWindowPos(hwnd, HWND_TOPMOST, bx, by, width, height, flags);
        if !shown {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            st.shown.store(true, Ordering::Relaxed);
        }
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

unsafe extern "system" fn overlay_wndproc(
    hwnd: isize,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let st = state();
    match msg {
        WM_PAINT => {
            paint_window(hwnd, st);
            0
        }
        WM_MOUSEMOVE => {
            // Track mouse leave.
            let mut tme = TRACKMOUSEEVENT {
                cb_size: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dw_flags: TME_LEAVE,
                hwnd_track: hwnd,
                dw_hover_time: 0,
            };
            unsafe { TrackMouseEvent(&tme) };
            let packed = lparam as u32;
            let y = ((packed >> 16) as u16 as i16) as i32;
            let menu_open = st.menu_open.load(Ordering::Relaxed);
            let item_count = st.qualities.lock().unwrap().len().min(MAX_MENU_ITEMS) as i32;
            let hovered_item = if menu_open && y >= BTN_H + MENU_HEADER_H {
                (y - BTN_H - MENU_HEADER_H) / MENU_ITEM_H
            } else {
                -1
            };
            let hovered_item = if hovered_item >= 0 && hovered_item < item_count {
                hovered_item
            } else {
                -1
            };
            let menu_item_changed =
                HOVERED_MENU_ITEM.swap(hovered_item, Ordering::Relaxed) != hovered_item;
            let button_hover_changed = !HOVERED.swap(true, Ordering::Relaxed);
            if menu_item_changed || button_hover_changed {
                unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
            }
            0
        }
        WM_MOUSELEAVE => {
            HOVERED.store(false, Ordering::Relaxed);
            HOVERED_MENU_ITEM.store(-1, Ordering::Relaxed);
            // Auto-hide: leaving the pill hides it again at once (unless the
            // dropdown is open, which keeps the panel alive).
            if !st.menu_open.load(Ordering::Relaxed) {
                set_engaged(hwnd, false);
            }
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
            0
        }
        WM_LBUTTONDOWN => {
            let packed = lparam as u32;
            let x = (packed as u16 as i16) as i32;
            let y = ((packed >> 16) as u16 as i16) as i32;
            let menu_open = st.menu_open.load(Ordering::Relaxed);
            if menu_open {
                // A click on the pill or the preview header closes the panel;
                // clicks on the quality rows are handled on button-up.
                if y < BTN_H + MENU_HEADER_H {
                    st.menu_open.store(false, Ordering::Relaxed);
                    HOVERED_MENU_ITEM.store(-1, Ordering::Relaxed);
                    reposition_window(hwnd, true);
                }
            } else {
                if y < BTN_H {
                    // The whole pill opens the dropdown box under it; nothing
                    // is downloaded until a quality row is picked there.
                    let rows = st.qualities.lock().unwrap().len().min(MAX_MENU_ITEMS);
                    st.menu_open.store(true, Ordering::Relaxed);
                    crate::logfile::log("OVERLAY", &format!("menu open: {rows} streams"));
                    reposition_window(hwnd, true);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if st.menu_open.load(Ordering::Relaxed) {
                let packed = lparam as u32;
                let y = ((packed >> 16) as u16 as i16) as i32;
                if y >= BTN_H + MENU_HEADER_H {
                    let index = (y - BTN_H - MENU_HEADER_H) / MENU_ITEM_H;
                    let selected = st.qualities.lock().unwrap().get(index as usize).cloned();
                    if let Some(row) = selected {
                        queue_video_download(&row);
                        st.menu_open.store(false, Ordering::Relaxed);
                        HOVERED_MENU_ITEM.store(-1, Ordering::Relaxed);
                        reposition_window(hwnd, true);
                    }
                }
            }
            0
        }
        WM_TIMER => {
            // Re-check freshness and that a browser is still in front.
            refresh_window(hwnd, false);
            0
        }
        WM_DESTROY => {
            st.hwnd.store(0, Ordering::Relaxed);
            st.shown.store(false, Ordering::Relaxed);
            unsafe { DestroyWindow(hwnd) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Remove the "M3U8 - " style prefix the extension puts in front of a quality
/// label; the panel already shows the container in the detail column.
fn strip_label_prefix(label: &str) -> String {
    label
        .split_once(" - ")
        .map(|(_, rest)| rest)
        .unwrap_or(label)
        .trim()
        .to_string()
}

fn quality_title(row: &QualityRow) -> String {
    if row.kind == "audio" {
        let short = strip_label_prefix(&row.label);
        if short.is_empty() || short.eq_ignore_ascii_case("audio") {
            return "Audio only".into();
        }
        return format!("Audio · {short}");
    }
    if row.height > 0 {
        return format!("{}p", row.height);
    }
    let short = strip_label_prefix(&row.label);
    if short.is_empty() {
        "Original".into()
    } else {
        short
    }
}

fn quality_detail(row: &QualityRow) -> String {
    if !row.detail.is_empty() {
        return row.detail.clone();
    }
    let mut parts: Vec<String> = Vec::new();
    if !row.format.is_empty() {
        parts.push(row.format.to_uppercase());
    }
    if row.kind == "audio" {
        parts.push("audio track".into());
    }
    parts.join(" · ")
}

fn quality_badge(row: &QualityRow) -> (String, u32) {
    if row.kind == "audio" {
        return ("A".into(), COLOR_BADGE_AUDIO);
    }
    match row.height {
        h if h >= 2160 => ("4K".into(), COLOR_BADGE_4K),
        h if h >= 1080 => ("FHD".into(), COLOR_BADGE_FHD),
        h if h >= 720 => ("HD".into(), COLOR_BADGE_HD),
        h if h > 0 => ("SD".into(), COLOR_BADGE_SD),
        _ => ("VID".into(), COLOR_BADGE_SD),
    }
}

fn draw_text(hdc: isize, text: &str, mut rect: RECT, color: u32, flags: u32, bold: bool) {
    if text.is_empty() {
        return;
    }
    unsafe {
        let font = ui_font(bold);
        let old_font = if font != 0 { SelectObject(hdc, font) } else { 0 };
        SetBkMode(hdc, TRANSPARENT_BK);
        SetTextColor(hdc, color);
        let wide: Vec<u16> = text.encode_utf16().collect();
        DrawTextW(hdc, wide.as_ptr(), wide.len() as i32, &mut rect, flags);
        if old_font != 0 {
            SelectObject(hdc, old_font);
        }
    }
}

/// Paint the decoded preview frame into `rect`, preserving its aspect ratio.
fn draw_poster(hdc: isize, poster: &Poster, rect: &RECT) {
    if poster.width == 0 || poster.height == 0 || poster.bgra.is_empty() {
        return;
    }
    let box_w = rect.right - rect.left;
    let box_h = rect.bottom - rect.top;
    if box_w <= 0 || box_h <= 0 {
        return;
    }
    let scale = (box_w as f32 / poster.width as f32)
        .min(box_h as f32 / poster.height as f32);
    let width = ((poster.width as f32 * scale).round() as i32).max(1).min(box_w);
    let height = ((poster.height as f32 * scale).round() as i32).max(1).min(box_h);
    let x = rect.left + (box_w - width) / 2;
    let y = rect.top + (box_h - height) / 2;
    let info = BITMAPINFO {
        bmi_header: BITMAPINFOHEADER {
            bi_size: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            bi_width: poster.width as i32,
            // Negative height = top-down rows, matching the decoded BGRA data.
            bi_height: -(poster.height as i32),
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: BI_RGB,
            bi_size_image: poster.width * poster.height * 4,
            bi_x_pels_per_meter: 0,
            bi_y_pels_per_meter: 0,
            bi_clr_used: 0,
            bi_clr_important: 0,
        },
        bmi_colors: [0],
    };
    unsafe {
        StretchDIBits(
            hdc,
            x,
            y,
            width,
            height,
            0,
            0,
            poster.width as i32,
            poster.height as i32,
            poster.bgra.as_ptr() as *const core::ffi::c_void,
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}

fn paint_window(hwnd: isize, st: &OverlayState) {
    unsafe {
        let mut paint: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut paint);
        if hdc == 0 {
            return;
        }

        let menu_open = st.menu_open.load(Ordering::Relaxed);
        let qual_count = st.qualities.lock().unwrap().len().min(MAX_MENU_ITEMS) as i32;
        let total_h = if menu_open {
            BTN_H + MENU_HEADER_H + MENU_ITEM_H * qual_count
        } else {
            BTN_H
        };
        // When menu is open, window is MENU_W wide; button sits at right edge.
        let win_w = if menu_open { MENU_W } else { BTN_W };
        let btn_left = win_w - BTN_W;
        let btn_right = win_w;

        // When the menu is open the window grows leftward over the video and
        // the pill sits at the right edge. The leftover top-left strip is never
        // covered by other paints, so fill it with the colour-key colour to make
        // it fully transparent instead of showing stale pixels from the previous
        // (narrower) layout - that ghost was the redundant "Download this video"
        // box appearing next to the real button.
        if menu_open && btn_left > 0 {
            let key_brush = CreateSolidBrush(COLOR_KEY_TRANSPARENT);
            let key_rc = RECT { left: 0, top: 0, right: btn_left, bottom: BTN_H };
            FillRect(hdc, &key_rc, key_brush);
            DeleteObject(key_brush);
        }

        // Draw button face.
        let face_color = if HOVERED.load(Ordering::Relaxed) {
            COLOR_BTN_FACE_HOVER
        } else {
            COLOR_BTN_FACE
        };
        let brush = CreateSolidBrush(face_color);
        let btn_rc = RECT { left: btn_left, top: 0, right: btn_right, bottom: BTN_H };
        FillRect(hdc, &btn_rc, brush);
        DeleteObject(brush);

        #[link(name = "gdi32")]
        extern "system" {
            fn CreatePen(fn_pen_style: i32, n_width: i32, cr_color: u32) -> isize;
            fn MoveToEx(hdc: isize, x: i32, y: i32, lp_point: *mut POINT) -> i32;
            fn LineTo(hdc: isize, x: i32, y: i32) -> i32;
        }
        const PS_SOLID: i32 = 0;
        let arrow_color = COLOR_BTN_TEXT;
        let cy = BTN_H / 2;

        // Download glyph (a down arrow over a floor line) on the left.
        let icon_cx = btn_left + 16;
        let pen = CreatePen(PS_SOLID, 2, arrow_color);
        let old_pen = SelectObject(hdc, pen);
        MoveToEx(hdc, icon_cx, cy - 7, std::ptr::null_mut());
        LineTo(hdc, icon_cx, cy + 2);
        MoveToEx(hdc, icon_cx, cy + 2, std::ptr::null_mut());
        LineTo(hdc, icon_cx - 4, cy - 2);
        MoveToEx(hdc, icon_cx, cy + 2, std::ptr::null_mut());
        LineTo(hdc, icon_cx + 4, cy - 2);
        MoveToEx(hdc, icon_cx - 6, cy + 6, std::ptr::null_mut());
        LineTo(hdc, icon_cx + 6, cy + 6);

        // Dropdown chevron on the right edge.
        let chev = btn_right - 14;
        MoveToEx(hdc, chev, cy - 2, std::ptr::null_mut());
        LineTo(hdc, chev + 4, cy + 3);
        MoveToEx(hdc, chev + 4, cy + 3, std::ptr::null_mut());
        LineTo(hdc, chev + 8, cy - 2);
        SelectObject(hdc, old_pen);
        DeleteObject(pen);

        // Label text in the stock GUI font, vertically centred.
        let label = if menu_open { "Download" } else { "Download this video" };
        let label_text: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
        let font = GetStockObject(DEFAULT_GUI_FONT);
        let old_font = if font != 0 { SelectObject(hdc, font) } else { 0 };
        SetBkMode(hdc, TRANSPARENT_BK);
        SetTextColor(hdc, COLOR_BTN_TEXT);
        TextOutW(hdc, btn_left + 28, cy - 8, label_text.as_ptr(), (label_text.len() - 1) as i32);
        if old_font != 0 {
            SelectObject(hdc, old_font);
        }

        // Draw dropdown menu if open.
        if menu_open {
            // Menu background and hairline border.
            let menu_brush = CreateSolidBrush(COLOR_MENU_FACE);
            let menu_rc = RECT { left: 0, top: BTN_H, right: MENU_W, bottom: total_h };
            FillRect(hdc, &menu_rc, menu_brush);
            DeleteObject(menu_brush);

            // Header: preview frame + title + duration/site.
            let header_brush = CreateSolidBrush(COLOR_MENU_HEADER);
            let header_rc = RECT {
                left: 0,
                top: BTN_H,
                right: MENU_W,
                bottom: BTN_H + MENU_HEADER_H,
            };
            FillRect(hdc, &header_rc, header_brush);
            DeleteObject(header_brush);

            let poster_rc = RECT {
                left: 10,
                top: BTN_H + 12,
                right: 10 + POSTER_W,
                bottom: BTN_H + 12 + POSTER_H,
            };
            let placeholder = CreateSolidBrush(0x00E2E6EA);
            FillRect(hdc, &poster_rc, placeholder);
            DeleteObject(placeholder);
            let poster = st.poster.lock().unwrap().clone();
            if let Some(frame) = poster.as_ref() {
                draw_poster(hdc, frame, &poster_rc);
            }
            let border = CreateSolidBrush(COLOR_MENU_BORDER);
            FrameRect(hdc, &poster_rc, border);
            DeleteObject(border);

            let title = st.title.lock().unwrap().clone();
            let site = st.site.lock().unwrap().clone();
            let duration = st.duration.lock().unwrap().clone();
            let text_left = poster_rc.right + 12;
            let title_rect = RECT {
                left: text_left,
                top: BTN_H + 10,
                right: MENU_W - 12,
                bottom: BTN_H + 52,
            };
            draw_text(
                hdc,
                &title,
                title_rect,
                COLOR_MENU_TEXT,
                DT_WORDBREAK | DT_NOPREFIX,
                true,
            );
            let meta = [duration, site]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let meta_rect = RECT {
                left: text_left,
                top: BTN_H + 56,
                right: MENU_W - 12,
                bottom: BTN_H + 78,
            };
            draw_text(
                hdc,
                &meta,
                meta_rect,
                COLOR_MENU_MUTED,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                false,
            );

            let quals = st.qualities.lock().unwrap().clone();
            for i in 0..qual_count as usize {
                let Some(row) = quals.get(i) else { break };
                let top = BTN_H + MENU_HEADER_H + i as i32 * MENU_ITEM_H;
                let item_rc = RECT {
                    left: 0,
                    top,
                    right: MENU_W,
                    bottom: top + MENU_ITEM_H,
                };
                let hovered = HOVERED_MENU_ITEM.load(Ordering::Relaxed) == i as i32;
                let row_color = if hovered {
                    COLOR_MENU_ITEM_HOVER
                } else if i % 2 == 0 {
                    COLOR_MENU_FACE
                } else {
                    COLOR_MENU_ROW_ALT
                };
                let row_brush = CreateSolidBrush(row_color);
                FillRect(hdc, &item_rc, row_brush);
                DeleteObject(row_brush);

                if !hovered && i + 1 < qual_count as usize {
                    let separator = CreateSolidBrush(COLOR_MENU_BORDER);
                    let line = RECT {
                        left: 12,
                        top: item_rc.bottom - 1,
                        right: MENU_W - 12,
                        bottom: item_rc.bottom,
                    };
                    FillRect(hdc, &line, separator);
                    DeleteObject(separator);
                }

                // Quality badge (4K / FHD / HD / SD / A).
                let (badge, badge_color) = quality_badge(row);
                let badge_rc = RECT {
                    left: 12,
                    top: top + (MENU_ITEM_H - 18) / 2,
                    right: 12 + 36,
                    bottom: top + (MENU_ITEM_H - 18) / 2 + 18,
                };
                let badge_brush = CreateSolidBrush(badge_color);
                FillRect(hdc, &badge_rc, badge_brush);
                DeleteObject(badge_brush);
                draw_text(
                    hdc,
                    &badge,
                    badge_rc,
                    COLOR_BTN_TEXT,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    true,
                );

                let primary = quality_title(row);
                let primary_rect = RECT {
                    left: 56,
                    top,
                    right: 210,
                    bottom: top + MENU_ITEM_H,
                };
                draw_text(
                    hdc,
                    &primary,
                    primary_rect,
                    if hovered { COLOR_BTN_TEXT } else { COLOR_MENU_TEXT },
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                    true,
                );
                // Show the total video duration on every dropdown row (next to
                // the quality/bitrate/size). Rows that already carry a duration
                // in their detail (DASH) are left untouched, and it is placed
                // first so DT_END_ELLIPSIS cannot clip it.
                let row_duration = st.duration.lock().map(|d| d.clone()).unwrap_or_default();
                let mut secondary = quality_detail(row);
                if !row_duration.is_empty() && !secondary.contains(row_duration.as_str()) {
                    secondary = if secondary.is_empty() {
                        row_duration
                    } else {
                        format!("{row_duration} · {secondary}")
                    };
                }
                let secondary_rect = RECT {
                    left: 200,
                    top,
                    right: MENU_W - 12,
                    bottom: top + MENU_ITEM_H,
                };
                draw_text(
                    hdc,
                    &secondary,
                    secondary_rect,
                    if hovered { COLOR_BTN_TEXT } else { COLOR_MENU_MUTED },
                    DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                    false,
                );
            }

            let border = CreateSolidBrush(COLOR_MENU_BORDER);
            let outline = RECT { left: 0, top: BTN_H, right: MENU_W, bottom: total_h };
            FrameRect(hdc, &outline, border);
            DeleteObject(border);
        }

        EndPaint(hwnd, &paint);
    }
}

fn spawn_overlay_thread() {
    std::thread::spawn(|| {
        unsafe {
            let h_instance = GetModuleHandleW(std::ptr::null());

            let class_name: Vec<u16> = "DMUVideoOverlay"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let window_name: Vec<u16> = "DMU Video Overlay"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();

            let wc = WNDCLASSEXW {
                cb_size: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfn_wnd_proc: Some(overlay_wndproc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance,
                h_icon: 0,
                h_cursor: 0,
                hbr_background: 0,
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: class_name.as_ptr(),
                h_icon_sm: 0,
            };

            let atom = RegisterClassExW(&wc);
            if atom == 0 {
                crate::logfile::log("OVERLAY", "RegisterClassExW failed");
                return;
            }

            // Create initially hidden, in the auto-hidden state: click-through
            // until the cursor hovers the pill.
            let st = state();
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                class_name.as_ptr(),
                window_name.as_ptr(),
                WS_POPUP,
                0, 0, BTN_W, BTN_H,
                0, 0, h_instance,
                std::ptr::null(),
            );
            if hwnd == 0 {
                crate::logfile::log("OVERLAY", "CreateWindowExW failed");
                return;
            }
            st.hwnd.store(hwnd as i32, Ordering::Relaxed);

            // Start fully transparent (auto-hide); `set_engaged` raises it to
            // ACTIVE_ALPHA while the cursor is over the pill.
            let _ = SetLayeredWindowAttributes(
                hwnd,
                COLOR_KEY_TRANSPARENT,
                IDLE_ALPHA,
                LWA_ALPHA | LWA_COLORKEY,
            );

            // Timer to periodically re-check visibility, reposition and poll
            // the cursor for the auto-hide (SetTimer is in user32).
            SetTimer(hwnd, 1, TIMER_MS, std::ptr::null());

            // Only show now if the data is fresh AND a browser is in front.
            refresh_window(hwnd, true);

            // Message loop.
            let mut msg: MSG = unsafe { std::mem::zeroed() };
            loop {
                let r = GetMessageW(&mut msg, 0, 0, 0);
                if r <= 0 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{
        base64_decode, quality_extension, quality_short_label, sanitize_file_stem,
        suggested_filename, QualityRow,
    };

    fn row(
        kind: &str,
        height: i32,
        label: &str,
        format: &str,
        container: &str,
        url: &str,
    ) -> QualityRow {
        QualityRow {
            label: label.to_string(),
            detail: String::new(),
            url: url.to_string(),
            kind: kind.to_string(),
            height,
            format: format.to_string(),
            container: container.to_string(),
        }
    }

    #[test]
    fn file_name_uses_title_height_and_container() {
        let r = row(
            "video",
            1080,
            "M3U8 - 1920x1080",
            "m3u8",
            "",
            "https://cdn.test/v1080/index.m3u8",
        );
        assert_eq!(
            suggested_filename("My Cat Video - YouTube", &r),
            "My Cat Video - YouTube (1080p).ts"
        );
    }

    #[test]
    fn audio_and_fmp4_rows_get_their_own_names() {
        let audio = row(
            "audio",
            0,
            "M3U8 - English",
            "m3u8",
            "mp4",
            "https://cdn.test/audio/en.m3u8",
        );
        assert_eq!(
            suggested_filename("Live Stream", &audio),
            "Live Stream (Audio).m4a"
        );
        let fmp4 = row(
            "video",
            720,
            "M3U8 - 1280x720",
            "m3u8",
            "mp4",
            "https://cdn.test/v720/index.m3u8",
        );
        assert_eq!(
            suggested_filename("Live Stream", &fmp4),
            "Live Stream (720p).mp4"
        );
    }

    #[test]
    fn file_name_falls_back_to_the_url_when_the_title_is_blank() {
        let r = row(
            "video",
            0,
            "MP4 - Original",
            "mp4",
            "mp4",
            "https://cdn.test/clip.mp4",
        );
        assert_eq!(suggested_filename("   ", &r), "clip.mp4");
    }

    #[test]
    fn illegal_title_characters_are_replaced() {
        assert_eq!(
            sanitize_file_stem("a<b>:c\"d/e\\f|g?h*i"),
            "a b c d e f g h i"
        );
    }

    #[test]
    fn quality_tag_comes_from_height_or_label() {
        assert_eq!(
            quality_short_label(&row(
                "video",
                2160,
                "M3U8 - 3840x2160",
                "m3u8",
                "",
                "u"
            )),
            "2160p"
        );
        assert_eq!(
            quality_short_label(&row("video", 0, "MP4 - 720p", "mp4", "mp4", "u")),
            "720p"
        );
        assert_eq!(
            quality_short_label(&row("video", 0, "MP4 - Original", "mp4", "mp4", "u")),
            "",
            "labels without a resolution stay out of the file name"
        );
        assert_eq!(
            quality_short_label(&row("audio", 0, "M4A - Audio", "m4a", "", "u")),
            "Audio"
        );
    }

    #[test]
    fn container_extension_prefers_the_real_container() {
        assert_eq!(
            quality_extension(&row("video", 0, "L", "m3u8", "mp4", "u")),
            "mp4"
        );
        assert_eq!(quality_extension(&row("video", 0, "L", "m3u8", "", "u")), "ts");
        assert_eq!(
            quality_extension(&row("video", 0, "L", "webm", "", "u")),
            "webm"
        );
        assert_eq!(quality_extension(&row("audio", 0, "L", "m3u8", "", "u")), "m4a");
    }

    #[test]
    fn base64_decode_handles_padding_and_whitespace() {
        assert_eq!(base64_decode("SGVsbG8="), Some(b"Hello".to_vec()));
        assert_eq!(base64_decode("SG Vs\nbG8="), base64_decode("SGVsbG8="));
        assert!(base64_decode("!!!!").is_none());
    }
}
