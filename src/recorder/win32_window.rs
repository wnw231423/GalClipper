use std::ffi::c_void;
use std::thread;
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: i32,
    y: i32,
}

const GW_OWNER: u32 = 4;
const SW_SHOWNORMAL: i32 = 1;
const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(
        lp_enum_func: unsafe extern "system" fn(isize, isize) -> i32,
        l_param: isize,
    ) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn GetWindow(hwnd: isize, u_cmd: u32) -> isize;
    fn GetClassNameW(hwnd: isize, lp_class_name: *mut u16, n_max_count: i32) -> i32;
    fn GetClientRect(hwnd: isize, lp_rect: *mut Rect) -> i32;
    fn GetWindowRect(hwnd: isize, lp_rect: *mut Rect) -> i32;
    fn ClientToScreen(hwnd: isize, lp_point: *mut Point) -> i32;
    fn ShowWindow(hwnd: isize, n_cmd_show: i32) -> i32;
    fn SetThreadDpiAwarenessContext(dpi_context: *mut c_void) -> *mut c_void;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetWindowAttribute(
        hwnd: isize,
        dw_attribute: u32,
        pv_attribute: *mut c_void,
        cb_attribute: u32,
    ) -> i32;
}

/// Pixel crop offsets from a window's WGC frame to its exact client area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientCrop {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
    pub width: u32,
    pub height: u32,
}

/// Computes non-negative crop offsets given outer frame `[l, t, r, b]` and client `[l, t, r, b]`.
pub fn compute_crop_from_rects(
    frame: [i32; 4],
    client_screen: [i32; 4],
) -> Result<ClientCrop, String> {
    let client_w = client_screen[2] - client_screen[0];
    let client_h = client_screen[3] - client_screen[1];
    if client_w <= 0 || client_h <= 0 {
        return Err(format!("窗口客户区尺寸无效：{client_w}x{client_h}"));
    }
    let left = (client_screen[0] - frame[0]).max(0) as u32;
    let top = (client_screen[1] - frame[1]).max(0) as u32;
    let right = (frame[2] - client_screen[2]).max(0) as u32;
    let bottom = (frame[3] - client_screen[3]).max(0) as u32;
    Ok(ClientCrop {
        left,
        top,
        right,
        bottom,
        width: client_w as u32,
        height: client_h as u32,
    })
}

struct EnumState {
    target_pid: u32,
    candidates: Vec<WindowCandidate>,
}

struct WindowCandidate {
    hwnd: isize,
    class_name: String,
    visible: bool,
    unowned: bool,
    area: i64,
}

unsafe extern "system" fn enum_windows_proc(hwnd: isize, l_param: isize) -> i32 {
    let state = unsafe { &mut *(l_param as *mut EnumState) };
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    if pid != state.target_pid {
        return 1;
    }

    let mut class_buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32) };
    let class_name = if len > 0 {
        String::from_utf16_lossy(&class_buf[..len as usize])
    } else {
        String::new()
    };

    let visible = unsafe { IsWindowVisible(hwnd) } != 0;
    let unowned = unsafe { GetWindow(hwnd, GW_OWNER) } == 0;
    let mut rc = Rect::default();
    let area = if unsafe { GetClientRect(hwnd, &mut rc) } != 0 && rc.right > 0 && rc.bottom > 0 {
        i64::from(rc.right) * i64::from(rc.bottom)
    } else {
        0
    };

    state.candidates.push(WindowCandidate {
        hwnd,
        class_name,
        visible,
        unowned,
        area,
    });
    1
}

struct DpiGuard(*mut c_void);

impl DpiGuard {
    fn enter() -> Self {
        let prev =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 as *mut c_void) };
        Self(prev)
    }
}

impl Drop for DpiGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
}

fn pick_best_window(pid: u32) -> Option<WindowCandidate> {
    let mut state = EnumState {
        target_pid: pid,
        candidates: Vec::new(),
    };
    unsafe {
        EnumWindows(enum_windows_proc, &mut state as *mut EnumState as isize);
    }
    state
        .candidates
        .into_iter()
        .filter(|c| c.class_name == "TVPMainWindow" || (c.visible && c.unowned && c.area > 10_000))
        .max_by_key(|c| {
            (
                c.class_name == "TVPMainWindow",
                c.visible,
                c.unowned,
                c.area,
            )
        })
}

/// Locates the primary game HWND for `pid`, ensuring a hidden main window is restored so WGC can capture it.
pub fn find_window_for_pid(pid: u32, timeout: Duration) -> Result<u64, String> {
    let _dpi = DpiGuard::enter();
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(candidate) = pick_best_window(pid) {
            if !candidate.visible {
                unsafe {
                    ShowWindow(candidate.hwnd, SW_SHOWNORMAL);
                }
            }
            if candidate.area > 10_000 || candidate.class_name == "TVPMainWindow" {
                return Ok(candidate.hwnd as u64);
            }
        }
        if Instant::now() >= deadline {
            return Err(format!("超时未找到进程 {pid} 的可录制游戏窗口"));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Computes the exact pixel crop from DWM window bounds to the game's client area.
pub fn compute_client_crop(hwnd: u64) -> Result<ClientCrop, String> {
    let _dpi = DpiGuard::enter();
    let hwnd = hwnd as isize;
    let mut frame = Rect::default();
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut frame as *mut Rect as *mut c_void,
            std::mem::size_of::<Rect>() as u32,
        )
    };
    if hr != 0 && unsafe { GetWindowRect(hwnd, &mut frame) } == 0 {
        return Err("无法读取游戏窗口边界".into());
    }

    let mut client = Rect::default();
    if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
        return Err("无法读取游戏窗口客户区大小".into());
    }
    let mut top_left = Point {
        x: client.left,
        y: client.top,
    };
    let mut bottom_right = Point {
        x: client.right,
        y: client.bottom,
    };
    if unsafe { ClientToScreen(hwnd, &mut top_left) } == 0
        || unsafe { ClientToScreen(hwnd, &mut bottom_right) } == 0
    {
        return Err("无法转换游戏窗口客户区坐标".into());
    }

    compute_crop_from_rects(
        [frame.left, frame.top, frame.right, frame.bottom],
        [top_left.x, top_left.y, bottom_right.x, bottom_right.y],
    )
}
