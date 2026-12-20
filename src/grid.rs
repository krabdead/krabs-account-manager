//! Tile running Roblox client windows into a grid over the primary work area.

use std::ptr::null_mut;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub type Rect = (i32, i32, i32, i32);

/// Rects (x, y, w, h) for n windows tiled in `area` (x, y, w, h): cols = ceil(sqrt(n)), rows = ceil(n / cols),
/// row-major. Full rows fill the width exactly (last column absorbs remainder pixels); a shorter last row
/// is centered horizontally; the last row absorbs remainder height.
pub fn grid(n: usize, area: Rect) -> Vec<Rect> {
    if n == 0 {
        return vec![];
    }
    let (ax, ay, aw, ah) = area;
    let mut cols = 1;
    while cols * cols < n {
        cols += 1;
    }
    let rows = n.div_ceil(cols);
    let (cw, rh) = (aw / cols as i32, ah / rows as i32);
    let last_n = (n - (rows - 1) * cols) as i32; // windows in the last row
    (0..n)
        .map(|i| {
            let (c, r) = ((i % cols) as i32, (i / cols) as i32);
            let last_row = r == rows as i32 - 1;
            let h = if last_row { ah - rh * r } else { rh };
            if last_row && last_n < cols as i32 {
                let off = (aw - cw * last_n) / 2;
                return (ax + off + cw * c, ay + rh * r, cw, h);
            }
            let w = if c == cols as i32 - 1 { aw - cw * c } else { cw };
            (ax + cw * c, ay + rh * r, w, h)
        })
        .collect()
}

/// Invisible resize borders (left, top, right, bottom) Windows 10/11 adds around the visible frame.
unsafe fn invisible_borders(h: HWND) -> (i32, i32, i32, i32) {
    let mut win = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let mut vis = win;
    let got_vis = DwmGetWindowAttribute(
        h,
        DWMWA_EXTENDED_FRAME_BOUNDS as u32,
        &mut vis as *mut _ as *mut _,
        std::mem::size_of::<RECT>() as u32,
    ) == 0;
    if IsIconic(h) != 0 || GetWindowRect(h, &mut win) == 0 || !got_vis {
        return (0, 0, 0, 0);
    }
    (vis.left - win.left, vis.top - win.top, win.right - vis.right, win.bottom - vis.bottom)
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    (*(lparam as *mut Vec<HWND>)).push(hwnd);
    1
}

/// Process id if `hwnd` is a titled RobloxPlayerBeta.exe window that is visible and unowned (or docked,
/// i.e. owned by one of our windows). `recover` also accepts hidden/foreign-owned main windows (WS_CAPTION).
unsafe fn roblox_pid(hwnd: HWND, recover: bool) -> Option<u32> {
    if GetWindowTextLengthW(hwnd) == 0 {
        return None;
    }
    if recover {
        if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CAPTION != WS_CAPTION {
            return None;
        }
    } else {
        let owner = GetWindow(hwnd, GW_OWNER);
        if IsWindowVisible(hwnd) == 0 || (!owner.is_null() && window_pid(owner) != Some(GetCurrentProcessId())) {
            return None;
        }
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if h.is_null() {
        return None;
    }
    let ok = is_roblox_process(h);
    CloseHandle(h);
    ok.then_some(pid)
}

/// True if the process behind handle `h` is RobloxPlayerBeta.exe.
unsafe fn is_roblox_process(h: HANDLE) -> bool {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) == 0 {
        return false;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    path.rsplit(['\\', '/']).next().unwrap_or("").eq_ignore_ascii_case("RobloxPlayerBeta.exe")
}

/// Ends a Roblox client like its "Close Roblox" button (WM_CLOSE now only opens Roblox's own leave dialog).
/// Re-checks the exe name first so a reused pid can never kill some other program.
pub fn kill_roblox(pid: u32) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let ok = is_roblox_process(h) && TerminateProcess(h, 0) != 0;
        CloseHandle(h);
        ok
    }
}

/// Roblox client windows as (pid, hwnd), sorted by pid.
pub fn roblox_windows() -> Result<Vec<(u32, HWND)>, String> {
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        if EnumWindows(Some(collect), &mut all as *mut _ as LPARAM) == 0 {
            return Err("EnumWindows failed".into());
        }
        let mut wins: Vec<(u32, HWND)> = all.into_iter().filter_map(|h| roblox_pid(h, false).map(|p| (p, h))).collect();
        wins.sort_by_key(|w| w.0);
        Ok(wins)
    }
}

/// Startup safety net: if a previous run crashed while docked, Roblox windows may be left owned or
/// hidden. Release and show every Roblox main window so no game session is stranded.
pub fn recover_all() {
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        EnumWindows(Some(collect), &mut all as *mut _ as LPARAM);
        for h in all.into_iter().filter(|&h| roblox_pid(h, true).is_some()) {
            if !GetWindow(h, GW_OWNER).is_null() {
                SetWindowLongPtrW(h, GWLP_HWNDPARENT, 0);
            }
            if IsWindowVisible(h) == 0 {
                ShowWindowAsync(h, SW_SHOWNOACTIVATE);
            }
        }
    }
}


/// Owning thread's process id of `hwnd`, None if the window is gone.
/// Process id of the window the user is in (foreground), if any.
pub fn foreground_pid() -> Option<u32> {
    // SAFETY: GetForegroundWindow has no preconditions; window_pid checks IsWindow
    window_pid(unsafe { GetForegroundWindow() })
}

pub fn window_pid(hwnd: HWND) -> Option<u32> {
    unsafe {
        if IsWindow(hwnd) == 0 {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        Some(pid)
    }
}

/// True while the Roblox client still runs. Checks the exe too: a reused pid is not "alive".
pub fn pid_alive(pid: u32) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0 && code == 259 && is_roblox_process(h); // 259 = STILL_ACTIVE
        CloseHandle(h);
        ok
    }
}

pub fn is_hung(hwnd: HWND) -> bool {
    unsafe { IsHungAppWindow(hwnd) != 0 }
}

/// Desired state of one docked window; `rect` is the visible frame in screen physical pixels.
pub struct Placement {
    pub hwnd: HWND,
    pub rect: Rect,
}

/// Owns each window by `owner` (stays above it, minimizes with it) and places it.
pub fn dock(owner: HWND, placements: &[Placement]) {
    unsafe {
        for p in placements {
            let h = p.hwnd;
            // owning doesn't re-z-order: a newly owned or restored window can stay under our app, fully
            // covered, and Roblox then stops drawing (black). Raise those; leave the rest alone.
            let mut raise = IsIconic(h) != 0 || IsWindowVisible(h) == 0;
            if GetWindowLongPtrW(h, GWLP_HWNDPARENT) != owner as isize {
                SetWindowLongPtrW(h, GWLP_HWNDPARENT, owner as isize);
                raise = true;
            }
            // async variants: a hung or loading Roblox must never block us
            // restore (from a parked minimize) without stealing focus; the restore also makes Roblox draw again
            if IsZoomed(h) != 0 {
                ShowWindowAsync(h, SW_RESTORE);
            } else if IsIconic(h) != 0 || IsWindowVisible(h) == 0 {
                ShowWindowAsync(h, SW_SHOWNOACTIVATE);
            }
            let (x, y, w, hh) = p.rect;
            let (l, t, r, b) = invisible_borders(h);
            let (after, z) = if raise { (HWND_TOP, 0) } else { (null_mut(), SWP_NOZORDER) };
            SetWindowPos(h, after, x - l, y - t, w + l + r, hh + t + b, z | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
    }
}

/// Releases windows and minimizes them (own taskbar button, so a crash can't strand them). Not tucked
/// behind the app: a fully covered Roblox stops drawing and stays black until a restore.
pub fn park(hwnds: &[HWND]) {
    unsafe {
        for &h in hwnds {
            if GetWindowLongPtrW(h, GWLP_HWNDPARENT) != 0 {
                SetWindowLongPtrW(h, GWLP_HWNDPARENT, 0);
            }
            if IsIconic(h) == 0 {
                ShowWindowAsync(h, SW_SHOWMINNOACTIVE);
            }
        }
    }
}

/// Releases windows from their owner and unhides them.
pub fn undock(hwnds: &[HWND]) {
    unsafe {
        for &h in hwnds {
            SetWindowLongPtrW(h, GWLP_HWNDPARENT, 0);
            if IsWindowVisible(h) == 0 {
                ShowWindowAsync(h, SW_SHOWNOACTIVATE);
            }
        }
    }
}

pub fn focus(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindowAsync(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
}


/// Finds visible Roblox client windows, restores them and tiles them over the primary monitor's work area.
/// Returns how many windows were arranged.
pub fn arrange_roblox_windows() -> Result<usize, String> {
    let wins = roblox_windows()?;
    if wins.is_empty() {
        return Ok(0);
    }
    unsafe {
        let mut wa = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut _ as *mut _, 0) == 0 {
            return Err("SystemParametersInfoW(SPI_GETWORKAREA) failed".into());
        }
        let rects = grid(wins.len(), (wa.left, wa.top, wa.right - wa.left, wa.bottom - wa.top));
        for ((_, h), (x, y, w, hh)) in wins.iter().zip(rects) {
            // async variants: a still-loading Roblox client must not hang the app
            if IsIconic(*h) != 0 || IsZoomed(*h) != 0 {
                ShowWindowAsync(*h, SW_RESTORE);
            }
            // grow the outer rect by the invisible borders so the visible frames line up edge to edge
            let (l, t, r, b) = invisible_borders(*h);
            SetWindowPos(*h, null_mut(), x - l, y - t, w + l + r, hh + t + b,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
        Ok(wins.len())
    }
}

#[cfg(test)]
mod tests {
    use super::grid;

    #[test]
    fn empty_and_single() {
        assert!(grid(0, (0, 0, 100, 100)).is_empty());
        assert_eq!(grid(1, (5, 7, 100, 50)), vec![(5, 7, 100, 50)]);
    }

    #[test]
    fn four_is_2x2() {
        assert_eq!(
            grid(4, (0, 0, 200, 100)),
            vec![(0, 0, 100, 50), (100, 0, 100, 50), (0, 50, 100, 50), (100, 50, 100, 50)]
        );
    }

    #[test]
    fn three_last_row_centered() {
        let g = grid(3, (0, 0, 200, 100));
        assert_eq!(g, vec![(0, 0, 100, 50), (100, 0, 100, 50), (50, 50, 100, 50)]);
    }

    #[test]
    fn five_no_overlap_last_row_centered() {
        let (ax, ay, aw, ah) = (10, 20, 1001, 703);
        let g = grid(5, (ax, ay, aw, ah)); // 3 cols x 2 rows, 2 in the last row
        let mut cover = vec![0u8; (aw * ah) as usize];
        for &(x, y, w, h) in &g {
            assert!(x >= ax && y >= ay && x + w <= ax + aw && y + h <= ay + ah);
            for py in y - ay..y - ay + h {
                for px in x - ax..x - ax + w {
                    cover[(py * aw + px) as usize] += 1;
                }
            }
        }
        assert!(cover.iter().all(|&c| c <= 1));
        // equal margins (within 1 px) left of window 3 and right of window 4
        let (left, right) = (g[3].0 - ax, ax + aw - (g[4].0 + g[4].2));
        assert!((left - right).abs() <= 1, "left {left} right {right}");
    }

    #[test]
    fn six_fills_exactly() {
        let g = grid(6, (0, 0, 1001, 703));
        assert_eq!(g.iter().map(|r| r.2 * r.3).sum::<i32>(), 1001 * 703);
        assert_eq!(g[2].0 + g[2].2, 1001);
        assert_eq!(g[5].1 + g[5].3, 703);
    }

    #[test]
    fn non_roblox_pid_is_not_alive() {
        assert!(!super::pid_alive(std::process::id())); // test runner runs, but is not Roblox
    }
}
