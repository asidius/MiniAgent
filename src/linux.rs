//! The Linux side: terminals, pickers, autostart and one running copy.
use crate::sys::Event;
use std::{io::{Read, Write}, os::unix::net::{UnixListener, UnixStream}, path::{Path, PathBuf}, process::{Command, Stdio}};

fn found(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// A bash script in a new terminal, which stays open afterwards.
pub fn terminal(script: &str, dir: &Path) -> Result<(), String> {
    let script = format!("{script}\nexec bash");
    let chosen = std::env::var("TERMINAL").ok().filter(|t| found(t));
    let name = chosen.or_else(|| ["xdg-terminal-exec", "ghostty", "kitty", "alacritty", "foot", "konsole", "ptyxis", "gnome-terminal", "xterm"].into_iter().find(|t| found(t)).map(String::from))
        .ok_or("No terminal found. Set $TERMINAL.")?;
    let mut c = Command::new(&name);
    match name.as_str() {
        "xdg-terminal-exec" => {}
        "ptyxis" | "gnome-terminal" => { c.arg("--"); }
        _ => { c.arg("-e"); }
    }
    c.args(["bash", "-lc", &script]).current_dir(dir).spawn().map(drop).map_err(|e| format!("Could not open a terminal: {e}"))
}

pub fn pick_folder() -> Option<String> {
    let out = if found("zenity") {
        Command::new("zenity").args(["--file-selection", "--directory"]).output()
    } else {
        Command::new("kdialog").arg("--getexistingdirectory").output()
    };
    let out = out.ok().filter(|o| o.status.success())?;
    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!p.is_empty()).then_some(p)
}

pub fn local_time() -> (u16, u16, usize, u16, usize) {
    // SAFETY: localtime_r only writes into the struct handed to it.
    let t = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        t
    };
    (t.tm_hour as u16, t.tm_min as u16, t.tm_wday as usize, t.tm_mday as u16, t.tm_mon as usize + 1)
}

pub fn notify(title: &str, text: &str) {
    let _ = Command::new("notify-send").args(["-a", "MiniAgent", "-i", "miniagent", title, text]).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

fn entry() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| crate::config::home().join(".config"));
    base.join("autostart/miniagent.desktop")
}

pub fn autostart() -> bool {
    entry().is_file()
}

/// Without a tray there is nowhere to hide to, so it opens with its window.
pub fn set_autostart(on: bool) {
    let file = entry();
    if !on {
        let _ = std::fs::remove_file(file);
        return;
    }
    let (Ok(exe), Some(dir)) = (std::env::current_exe(), file.parent()) else { return };
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(&file, format!("[Desktop Entry]\nType=Application\nName=MiniAgent\nExec=\"{}\"\n", exe.display()));
}

fn socket() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(crate::config::dir).join("miniagent.sock")
}

/// Is this the only copy? If not, the running one is told what was asked, so a
/// key binding can run `miniagent --launch` or `miniagent --console`.
pub fn first_instance() -> bool {
    let Ok(mut running) = UnixStream::connect(socket()) else { return true };
    let asked = std::env::args().nth(1).unwrap_or_default();
    let _ = running.write_all(asked.as_bytes());
    false
}

/// Let the next copy start, for a restart after an update.
pub fn release() {
    let _ = std::fs::remove_file(socket());
}

pub fn events(handler: impl Fn(Event) + Send + 'static) {
    let path = socket();
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
    let _ = std::fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(path) else { return };
    std::thread::spawn(move || {
        for mut c in listener.incoming().flatten() {
            let mut asked = String::new();
            let _ = c.set_read_timeout(Some(std::time::Duration::from_secs(1)));
            let _ = (&mut c).take(64).read_to_string(&mut asked);
            handler(match asked.as_str() {
                "--launch" => Event::Launch,
                "--console" => Event::Console,
                _ => Event::Show,
            });
        }
    });
}
