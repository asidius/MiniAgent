//! Everything that touches Windows. Other systems get stand-ins so the app builds and tests there.
use std::{path::Path, process::Command};

#[derive(Clone, Copy, PartialEq)]
pub enum Event {
    Show,
    #[cfg_attr(not(windows), allow(dead_code))]
    Balloon,
    Launch,
    Console,
    Quit,
}

fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    c
}

/// A Windows job that ends its process when MiniAgent goes, even on a crash.
#[cfg(windows)]
pub struct Job(isize);

#[cfg(windows)]
impl Job {
    pub fn holding(child: &std::process::Child) -> Option<Job> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::*;
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let held = Job(job as isize);
            let size = std::mem::size_of_val(&info) as u32;
            (SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(), size) != 0
                && AssignProcessToJobObject(job, child.as_raw_handle() as _) != 0)
                .then_some(held)
        }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0 as _) };
    }
}

/// Run a program unseen and return what it printed.
pub fn quiet(program: &str, args: &[&str]) -> Option<String> {
    let o = command(program).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// The clock on the front page: "14:05" and "S U N D A Y  ·  27 DECEMBER".
pub fn now() -> (String, String) {
    let (hour, minute, weekday, day, month) = local_time();
    const DAYS: [&str; 7] = ["SUNDAY", "MONDAY", "TUESDAY", "WEDNESDAY", "THURSDAY", "FRIDAY", "SATURDAY"];
    const MONTHS: [&str; 12] = ["JANUARY", "FEBRUARY", "MARCH", "APRIL", "MAY", "JUNE", "JULY", "AUGUST", "SEPTEMBER", "OCTOBER", "NOVEMBER", "DECEMBER"];
    let date = format!("{}  ·  {day} {}", DAYS[weekday % 7], MONTHS[(month + 11) % 12]);
    (format!("{hour:02}:{minute:02}"), date)
}

#[cfg(windows)]
fn local_time() -> (u16, u16, usize, u16, usize) {
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    (t.wHour, t.wMinute, t.wDayOfWeek as usize, t.wDay, t.wMonth as usize)
}

#[cfg(not(windows))]
fn local_time() -> (u16, u16, usize, u16, usize) {
    crate::linux::local_time()
}

#[cfg(not(windows))]
pub use crate::linux::pick_folder;

#[cfg(windows)]
pub fn pick_folder() -> Option<String> {
    let script = "Add-Type -AssemblyName System.Windows.Forms; [Console]::OutputEncoding = [Text.Encoding]::UTF8; $d = New-Object Windows.Forms.FolderBrowserDialog; if ($d.ShowDialog() -eq 'OK') { $d.SelectedPath }";
    let p = quiet("powershell", &["-NoProfile", "-STA", "-Command", script])?.trim().to_string();
    (!p.is_empty()).then_some(p)
}

pub fn open(target: &str) {
    let _ = command(if cfg!(windows) { "explorer" } else { "xdg-open" }).arg(target).spawn();
}

/// Run a PowerShell script in a new terminal window.
pub fn terminal(script: &str, dir: &Path, console: bool) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let _ = console;
        return crate::linux::terminal(script, dir);
    }
    #[allow(unreachable_code)]
    let code = crate::shell::encode(script);
    let ps = ["powershell", "-NoLogo", "-NoExit", "-ExecutionPolicy", "RemoteSigned", "-EncodedCommand", &code];
    // Windows Terminal splits its command line at semicolons.
    let d = dir.to_string_lossy().replace(';', "\\;");
    let mut wt = command("wt");
    wt.args(["-w", if console { "_quake" } else { "new" }, "new-tab", "-p", "MiniAgent", "-d", &d]).args(ps);
    if wt.spawn().is_ok() {
        return Ok(());
    }
    // No Windows Terminal: a plain console window.
    let mut c = Command::new(ps[0]);
    c.args(&ps[1..]).current_dir(dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0000_0010); // new console
    }
    c.spawn().map(drop).map_err(|e| format!("Could not open a terminal: {e}"))
}

/// A Windows Terminal profile in Mini's colours, added the supported way (a fragment).
pub fn terminal_profile() {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else { return };
    let d = Path::new(&local).join("Microsoft/Windows Terminal/Fragments/MiniAgent");
    let json = r##"{"profiles":[{"name":"MiniAgent","commandline":"powershell.exe -NoLogo","colorScheme":"Mini Vinyl","hidden":false}],
"schemes":[{"name":"Mini Vinyl","background":"#0f0b09","foreground":"#eadfce","cursorColor":"#d9853b","selectionBackground":"#4a3426",
"black":"#1a1411","red":"#cf6a5f","green":"#a3b56b","yellow":"#d9a441","blue":"#8da0b8","purple":"#b98aa5","cyan":"#8fb3a3","white":"#d8cbb8",
"brightBlack":"#6b5c50","brightRed":"#e0877d","brightGreen":"#bccd86","brightYellow":"#ecbd63","brightBlue":"#a8bbd3","brightPurple":"#d0a3bd","brightCyan":"#a9cdbd","brightWhite":"#f6efe3"}]}"##;
    let file = d.join("miniagent.json");
    if std::fs::read_to_string(&file).is_ok_and(|old| old == json) {
        return;
    }
    if std::fs::create_dir_all(&d).is_ok() {
        let _ = std::fs::write(file, json);
    }
}

#[cfg(windows)]
pub use win::{autostart, events, first_instance, notify, set_autostart};

/// Does closing the window leave the app running?
pub fn stays_in_tray() -> bool {
    #[cfg(windows)]
    return true;
    #[cfg(not(windows))]
    crate::linux::has_tray()
}

#[cfg(not(windows))]
pub use crate::linux::{autostart, events, first_instance, notify, set_autostart};

#[cfg(windows)]
mod win {
    use super::Event;
    use std::{cell::RefCell, ptr::{null, null_mut}, sync::atomic::{AtomicIsize, Ordering}};
    use windows_sys::Win32::{Foundation::*, System::{LibraryLoader::GetModuleHandleW, Registry::*, Threading::CreateMutexW},
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*}};

    const CLASS: &str = "MiniAgentTray";
    const WM_TRAY: u32 = WM_APP + 1;
    const WM_SHOWME: u32 = WM_APP + 2;
    const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    static HWND_TRAY: AtomicIsize = AtomicIsize::new(0);
    thread_local!(static HANDLER: RefCell<Option<Box<dyn Fn(Event)>>> = const { RefCell::new(None) });

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn put(dst: &mut [u16], s: &str) {
        let n = dst.len() - 1;
        for (d, c) in dst.iter_mut().zip(s.encode_utf16().take(n).chain(Some(0))) {
            *d = c;
        }
    }

    pub fn first_instance() -> bool {
        unsafe {
            let mutex = CreateMutexW(null(), 0, wide("Local\\MiniAgent").as_ptr());
            // Without a mutex there is no telling, so start.
            if mutex.is_null() || GetLastError() != ERROR_ALREADY_EXISTS {
                return true;
            }
            let w = FindWindowW(wide(CLASS).as_ptr(), null());
            if !w.is_null() {
                PostMessageW(w, WM_SHOWME, 0, 0);
            }
            false
        }
    }

    pub fn autostart() -> bool {
        unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide("MiniAgent").as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), null_mut()) == 0 }
    }

    pub fn set_autostart(on: bool) {
        unsafe {
            if on {
                let Ok(exe) = std::env::current_exe() else { return };
                let v = wide(&format!("\"{}\" --hidden", exe.display()));
                RegSetKeyValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide("MiniAgent").as_ptr(), REG_SZ, v.as_ptr().cast(), (v.len() * 2) as u32);
            } else {
                RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide("MiniAgent").as_ptr());
            }
        }
    }

    fn base(hwnd: HWND) -> NOTIFYICONDATAW {
        let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = hwnd;
        d.uID = 1;
        d
    }

    pub fn notify(title: &str, text: &str) {
        let mut d = base(HWND_TRAY.load(Ordering::Relaxed) as HWND);
        d.uFlags = NIF_INFO;
        put(&mut d.szInfoTitle, title);
        put(&mut d.szInfo, text);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
    }

    fn emit(e: Event) {
        HANDLER.with_borrow(|h| if let Some(h) = h { h(e) });
    }

    unsafe fn add_icon(hwnd: HWND) {
        let res = GetModuleHandleW(null());
        let mut d = base(hwnd);
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        d.uCallbackMessage = WM_TRAY;
        // Loaded once: this can run again.
        static ICON: AtomicIsize = AtomicIsize::new(0);
        if ICON.load(Ordering::Relaxed) == 0 {
            let h = LoadImageW(res, 1 as *const u16, IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), 0);
            ICON.store(h as isize, Ordering::Relaxed);
        }
        d.hIcon = ICON.load(Ordering::Relaxed) as HICON;
        put(&mut d.szTip, "MiniAgent");
        Shell_NotifyIconW(NIM_ADD, &d);
    }

    unsafe fn menu(hwnd: HWND) {
        let m = CreatePopupMenu();
        for (id, text) in [(1, "Open MiniAgent"), (2, "New chat"), (3, "Hermes terminal"), (5, "Quit")] {
            AppendMenuW(m, MF_STRING, id, wide(text).as_ptr());
        }
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        SetForegroundWindow(hwnd);
        let c = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, hwnd, null());
        DestroyMenu(m);
        match c {
            1 => emit(Event::Show),
            2 => emit(Event::Launch),
            3 => emit(Event::Console),
            5 => emit(Event::Quit),
            _ => {}
        }
    }

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match msg {
            WM_TRAY => match l as u32 {
                WM_LBUTTONUP => emit(Event::Show),
                NIN_BALLOONUSERCLICK => emit(Event::Balloon),
                WM_MBUTTONUP => emit(Event::Show),
                WM_RBUTTONUP => menu(hwnd),
                _ => {}
            },
            WM_SHOWME => emit(Event::Show),
            // A replacement taskbar can start without asking for icons again, so
            // offer ours whenever a different window takes that role.
            WM_TIMER => {
                static BAR: AtomicIsize = AtomicIsize::new(0);
                let bar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null()) as isize;
                if bar != 0 && BAR.swap(bar, Ordering::Relaxed) != bar {
                    add_icon(hwnd);
                }
            }
            WM_HOTKEY => emit(match w {
                1 => Event::Launch,
                2 => Event::Show,
                _ => Event::Console,
            }),
            _ => {
                // Explorer restarted: put the icon back.
                if msg == RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) {
                    add_icon(hwnd);
                }
                return DefWindowProcW(hwnd, msg, w, l);
            }
        }
        0
    }

    /// Tray icon and hotkeys on their own thread.
    pub fn events(handler: impl Fn(Event) + Send + 'static) {
        std::thread::spawn(move || unsafe {
            HANDLER.set(Some(Box::new(handler)));
            let inst = GetModuleHandleW(null());
            let class = wide(CLASS);
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(proc);
            wc.hInstance = inst;
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), inst, null());
            HWND_TRAY.store(hwnd as isize, Ordering::Relaxed);
            add_icon(hwnd);
            SetTimer(hwnd, 1, 5000, None);
            let mods = MOD_WIN | MOD_CONTROL | MOD_NOREPEAT;
            let mut failed = Vec::new();
            for (id, m, key, name) in [(1, mods | MOD_SHIFT, b'A' as u32, "Win+Ctrl+Shift+A"), (2, mods, b'X' as u32, "Win+Ctrl+X"), (3, mods, VK_OEM_3 as u32, "Win+Ctrl+`")] {
                if RegisterHotKey(hwnd, id, m, key) == 0 {
                    failed.push(name);
                }
            }
            if !failed.is_empty() {
                notify("Hotkeys taken", &format!("Another app is using {}", failed.join(", ")));
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
    }
}

/// Windows keeps the frame (resize, snap, shadow) but not the title bar: the window draws it.
#[cfg(windows)]
mod titlebar {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows_sys::Win32::{
        Foundation::*,
        System::Threading::GetCurrentThreadId,
        UI::{Input::KeyboardAndMouse::ReleaseCapture, WindowsAndMessaging::*},
    };

    static OLD: AtomicIsize = AtomicIsize::new(0);
    static WINDOW: AtomicIsize = AtomicIsize::new(0);

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        let previous = OLD.load(Ordering::Relaxed);
        if previous == 0 {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let old: WNDPROC = std::mem::transmute::<isize, WNDPROC>(previous);
        if msg == WM_NCCALCSIZE && w != 0 {
            let rect = &mut (*(l as *mut NCCALCSIZE_PARAMS)).rgrc[0];
            let top = rect.top;
            let result = CallWindowProcW(old, hwnd, msg, w, l);
            // Maximised, the frame hangs over the screen's edge: stay below it.
            rect.top = top + if IsZoomed(hwnd) != 0 { GetSystemMetrics(SM_CYFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER) } else { 0 };
            return result;
        }
        let mut result = CallWindowProcW(old, hwnd, msg, w, l);
        // Windows can still find its own, now invisible, title bar and buttons under ours
        // and swallow the clicks. All of that area belongs to the window.
        if msg == WM_NCHITTEST && [HTCAPTION, HTSYSMENU, HTMINBUTTON, HTMAXBUTTON, HTCLOSE, HTHELP].iter().any(|&hit| result == hit as isize) {
            result = HTCLIENT as isize;
        }
        // The top edge went with the title bar, so it is found again for resizing.
        if msg == WM_NCHITTEST && result == HTCLIENT as isize && IsZoomed(hwnd) == 0 {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut r);
            let (x, y) = (i32::from(l as i16), i32::from((l >> 16) as i16));
            if y < r.top + 6 {
                return if x < r.left + 16 { HTTOPLEFT } else if x > r.right - 16 { HTTOPRIGHT } else { HTTOP } as isize;
            }
        }
        result
    }

    unsafe extern "system" fn find(hwnd: HWND, _: LPARAM) -> BOOL {
        let mut title = [0u16; 16];
        let n = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        // The tray's hidden window has another style: only the real one has a caption.
        if String::from_utf16_lossy(&title[..n as usize]) == "MiniAgent" && GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION == WS_CAPTION && IsWindowVisible(hwnd) != 0 {
            WINDOW.store(hwnd as isize, Ordering::Relaxed);
            if GetWindowLongPtrW(hwnd, GWLP_WNDPROC) != proc as usize as isize {
                OLD.store(SetWindowLongPtrW(hwnd, GWLP_WNDPROC, proc as usize as isize), Ordering::Relaxed);
                SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                // A real change of size, there and back, so the drawing and the mouse agree
                // on the new area (what maximising and restoring did by hand).
                let mut r: RECT = std::mem::zeroed();
                GetWindowRect(hwnd, &mut r);
                for extra in [1, 0] {
                    SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, r.right - r.left, r.bottom - r.top + extra, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
            return 0;
        }
        1
    }

    pub fn frame() {
        unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(find), 0) };
    }

    pub fn drag() {
        let hwnd = WINDOW.load(Ordering::Relaxed) as HWND;
        if !hwnd.is_null() {
            unsafe {
                ReleaseCapture();
                PostMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
            }
        }
    }
}
#[cfg(windows)]
pub use titlebar::{drag, frame};
#[cfg(not(windows))]
pub fn frame() {}
#[cfg(not(windows))]
pub fn drag() {}
