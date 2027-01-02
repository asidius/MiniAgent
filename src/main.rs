#![cfg_attr(windows, windows_subsystem = "windows")]
// Thread closures that send results back; the size of a failed send does not matter.
#![allow(clippy::result_large_err)]
mod art;
mod audit;
mod chat;
mod config;
mod crash;
mod gateway;
mod hermes;
mod md;
mod net;
mod omarchy;
mod sandbox;
mod setup;
mod shell;
mod sys;
mod talk;
#[cfg(not(windows))]
mod linux;
mod update;
mod vault;

use config::Config;
use gateway::{gateway, start_gateway, stop_gateway};
use talk::{connect, idle, heard, past_rows, refresh_past, send, Talk};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::{cell::RefCell, rc::Rc, sync::mpsc, time::Duration};

slint::include_modules!();

thread_local!(static DRAIN: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) });

fn drain() {
    DRAIN.with(|d| {
        if let Ok(mut d) = d.try_borrow_mut() {
            if let Some(f) = d.as_mut() {
                f();
            }
        }
    });
}

/// Sends a result to the UI thread and wakes it.
#[derive(Clone)]
pub struct Tx(mpsc::Sender<Done>);

impl Tx {
    fn send(&self, done: Done) -> bool {
        let sent = self.0.send(done).is_ok();
        let _ = slint::invoke_from_event_loop(drain);
        sent
    }
}

/// Results from the background threads.
enum Done {
    Crash(crash::Crash),
    Event(sys::Event),
    /// The result, and whether the user asked for it.
    Update(Result<Option<update::Release>, String>, bool),
    UpdateFailed(String),
    /// From the chat numbered so.
    Chat(u64, chat::Ev),
    Folder(String),
    Gateway(String),
    Audit(Result<String, String>),
    Deleted(Result<(), String>),
    Past(u64, Result<Vec<(String, String)>, String>),
}

#[derive(Default)]
struct State {
    cfg: Config,
    crash: Option<crash::Crash>,
    release: Option<update::Release>,
    /// The sandboxed gateway MiniAgent started (Linux).
    gateway: Option<std::process::Child>,
    /// Whether it also answers Telegram and other channels.
    answering: bool,
    talk: Talk,
    /// When a terminal was last opened, so a double click opens one.
    launched: Option<std::time::Instant>,
}

fn list<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn say(ui: &Main, text: impl Into<SharedString>) {
    ui.set_speech(text.into());
}

fn report(ui: &Main, r: Result<String, String>) {
    match r {
        Ok(t) => say(ui, t),
        Err(t) => {
            say(ui, t);
            ui.set_tab(1);
        }
    }
}

/// Open Hermes's own interface in a terminal, in the same sandbox.
fn terminal(ui: &Main, s: &mut State) {
    let mut args = Vec::new();
    if let Some(id) = &s.talk.id {
        args = vec!["--resume".to_string(), id.clone()];
    }
    let dir = s.cfg.work_dir();
    let r = sandbox::terminal_script(&args, &dir).and_then(|script| sys::terminal(&script, &dir, false));
    // Two programs must not write one chat at once.
    if r.is_ok() {
        s.talk.end();
        idle(ui);
    }
    report(ui, r.map(|_| "Carrying on in the terminal.".into()));
}

fn run_script(ui: &Main, s: &mut State, script: Result<String, String>, ok: &str) {
    if s.launched.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
        return;
    }
    s.launched = Some(std::time::Instant::now());
    let r = script.and_then(|script| sys::terminal(&script, &s.cfg.work_dir(), false));
    report(ui, r.map(|_| ok.to_string()));
}

fn env_stamp() -> Option<std::time::SystemTime> {
    [".env", ".anthropic_oauth.json"].iter().filter_map(|f| std::fs::metadata(sandbox::hermes_home().join(f)).and_then(|m| m.modified()).ok()).max()
}

fn show(ui: &Main) {
    let _ = ui.show();
    ui.window().set_minimized(false);
    // The window may be a new one each time it is shown, and exists a moment later.
    slint::Timer::single_shot(Duration::from_millis(1), sys::frame);
}

fn main() {
    #[cfg(not(windows))]
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.first().is_some_and(|a| a == "--relay") {
            std::process::exit(net::relay(&args[1..]));
        }
        if args.iter().any(|a| a == "--self-update") {
            if let Err(e) = update::self_update() {
                eprintln!("{e}");
                std::process::exit(1);
            }
            return;
        }
        // Started from the desktop, PATH often lacks where the agents live.
        let mut dirs = vec![config::home().join(".local/bin")];
        dirs.extend(std::env::var_os("PATH").iter().flat_map(std::env::split_paths));
        if let Ok(path) = std::env::join_paths(dirs) {
            std::env::set_var("PATH", path);
        }
        let _ = slint::set_xdg_app_id("miniagent");
    }
    if !sys::first_instance() {
        return;
    }
    let ui = Main::new().expect("window");
    ui.on_fit(art::fit);
    let state = Rc::new(RefCell::new(State { cfg: Config::load(), ..Default::default() }));
    sys::terminal_profile();
    {
        let s = state.borrow();
        ui.set_linux(!cfg!(windows));
        audit::enable(s.cfg.audit);
        ui.set_audit(s.cfg.audit);
        ui.set_has_password(audit::has_password());
        ui.set_locked(sandbox::locked());
        ui.set_has_hermes(setup::installed());
        ui.set_signed(setup::signed_in());
        ui.set_omarchy(omarchy::present());
        ui.set_replaced(omarchy::replaced());
        ui.set_crash_watch(s.cfg.crash_watch);
        ui.set_limit_net(s.cfg.limit_net);
        ui.set_autostart(sys::autostart());
        ui.set_version(update::VERSION.into());
        ui.set_work_dir(s.cfg.work_dir.clone().into());
        ui.set_chat(ModelRc::from(s.talk.rows.clone()));
        ui.set_folder(s.cfg.work_dir().to_string_lossy().into_owned().into());
    }

    net::set_limit(state.borrow().cfg.limit_net);
    net::serve();
    let _ = start_gateway(&mut state.borrow_mut(), false);

    let (tx, rx) = mpsc::channel::<Done>();
    let tx = Tx(tx);
    // Crashes are a Windows event log thing.
    if cfg!(windows) {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut last = crash::latest().map(|c| c.record).unwrap_or(0);
            loop {
                std::thread::sleep(Duration::from_secs(20));
                if let Some(c) = crash::latest().filter(|c| c.record > last) {
                    last = c.record;
                    let _ = tx.send(Done::Crash(c));
                }
            }
        });
    }
    let events_tx = tx.clone();
    sys::events(move |e| {
        let _ = events_tx.send(Done::Event(e));
    });

    // Look for a new version at start and every 6 hours.
    let auto_tx = tx.clone();
    std::thread::spawn(move || loop {
        let _ = auto_tx.send(Done::Update(update::check(), false));
        std::thread::sleep(Duration::from_secs(6 * 3600));
    });

    let weak = ui.as_weak();
    macro_rules! on {
        ($cb:ident, |$ui:ident, $s:ident $(, $a:ident)*| $body:block) => {{
            let (weak, state) = (weak.clone(), state.clone());
            ui.$cb(move |$($a),*| {
                let Some($ui) = weak.upgrade() else { return };
                #[allow(unused_mut)]
                let mut $s = state.borrow_mut();
                $body
                let _ = slint::invoke_from_event_loop(drain);
            });
        }};
    }

    {
        let tx = tx.clone();
        on!(on_send, |ui, s, p| { send(&ui, &mut s, &tx, &p); });
    }
    on!(on_stop, |ui, s| {
        if let Some(id) = s.talk.ask.take() {
            if let Some(x) = &mut s.talk.session {
                x.answer(&id, None);
            }
        }
        if let Some(x) = &mut s.talk.session {
            x.stop();
        }
        ui.set_asking("".into());
        say(&ui, "Stopping.");
    });
    on!(on_allow, |ui, s, choice| {
        if let Some(id) = s.talk.ask.take() {
            if let Some(x) = &mut s.talk.session {
                x.answer(&id, Some(choice.as_str()));
            }
        }
        ui.set_asking("".into());
        say(&ui, "Working...");
    });
    on!(on_new_chat, |ui, s| {
        s.talk.reset();
        idle(&ui);
        say(&ui, "");
    });
    let past = tx.clone();
    on!(on_history, |ui, s| {
        refresh_past(&ui, &s, &past);
    });
    let gone = tx.clone();
    on!(on_remove_chat, |ui, s, id| {
        // The open chat is closed first so nothing writes to it again.
        if s.talk.id.as_deref() == Some(id.as_str()) {
            s.talk.reset();
            idle(&ui);
        }
        let (tx, dir) = (gone.clone(), s.cfg.work_dir());
        std::thread::spawn(move || {
            let _ = tx.send(Done::Deleted(hermes::delete(&id, &dir)));
        });
    });
    let gate = tx.clone();
    on!(on_gateway, |ui, s, verb| { gateway(&ui, &mut s, &gate, &verb); });
    let load = tx.clone();
    on!(on_resume, |ui, s, id| {
        s.talk.reset();
        s.talk.id = Some(id.into());
        s.talk.replay = true;
        if let Err(e) = connect(&mut s, &load) {
            s.talk.push(3, e.as_str());
        }
        ui.set_current(s.talk.id.clone().unwrap_or_default().into());
    });
    {
        let tx = tx.clone();
        ui.on_browse(move || {
            let tx = tx.clone();
            std::thread::spawn(move || {
                if let Some(p) = sys::pick_folder() {
                    let _ = tx.send(Done::Folder(p));
                }
            });
        });
    }
    on!(on_to_terminal, |ui, s| { terminal(&ui, &mut s); });
    on!(on_replace, |ui, s| {
        run_script(&ui, &mut s, omarchy::script(!omarchy::replaced()), "See the terminal.");
    });
    on!(on_setup, |ui, s| {
        run_script(&ui, &mut s, setup::script(), "Follow the steps in the terminal.");
    });
    on!(on_uninstall, |ui, s| {
        run_script(&ui, &mut s, setup::uninstall_script(), "Confirm in the terminal.");
    });
    on!(on_lock, |ui, s| {
        run_script(&ui, &mut s, sandbox::lock_script(), "Enter your password in the terminal.");
    });
    on!(on_set_key, |ui, s| {
        run_script(&ui, &mut s, Ok(sandbox::key_script().into()), "Paste the key in the terminal.");
    });
    on!(on_install, |ui, s| {
        run_script(&ui, &mut s, Ok(sandbox::install_script()), "Installing Hermes...");
    });
    on!(on_settings_changed, |ui, s| {
        if ui.get_audit() && !audit::has_password() {
            ui.set_audit(false);
            say(&ui, "Set a log password first.");
        }
        s.cfg.audit = ui.get_audit();
        audit::enable(s.cfg.audit);
        s.cfg.crash_watch = ui.get_crash_watch();
        let before = (s.cfg.work_dir(), s.cfg.limit_net);
        s.cfg.limit_net = ui.get_limit_net();
        net::set_limit(s.cfg.limit_net);
        s.cfg.work_dir = ui.get_work_dir().into();
        if ui.get_autostart() != sys::autostart() {
            sys::set_autostart(ui.get_autostart());
        }
        s.cfg.save();
        if (s.cfg.work_dir(), s.cfg.limit_net) != before {
            s.talk.reset();
            let _ = start_gateway(&mut s, false);
            idle(&ui);
            ui.set_folder(s.cfg.work_dir().to_string_lossy().into_owned().into());
        }
    });
    let audited = tx.clone();
    on!(on_view_audit, |ui, s| {
        let _ = &s;
        say(&ui, "Collecting logs...");
        let tx = audited.clone();
        std::thread::spawn(move || tx.send(Done::Audit(audit::view())));
    });
    on!(on_set_password, |ui, s, password| {
        let _ = &s;
        report(&ui, audit::set_password(&password));
        ui.set_has_password(audit::has_password());
    });
    on!(on_purge, |ui, s, what| {
        let r = match what.as_str() {
            "old" => audit::purge(Some(7)),
            "system" => audit::purge_system(),
            _ => audit::purge(None),
        };
        if what == "all" && r.is_ok() {
            s.cfg.audit = false;
            s.cfg.save();
            ui.set_audit(false);
            audit::enable(false);
        }
        ui.set_has_password(audit::has_password());
        report(&ui, r);
    });
    on!(on_setup_audit, |ui, s| {
        let _ = &s;
        report(&ui, audit::set_up_system());
    });
    {
        let tx = tx.clone();
        on!(on_diagnose, |ui, s| {
            if let Some(c) = s.crash.take() {
                send(&ui, &mut s, &tx, &crash::prompt(&c));
                ui.set_has_crash(false);
            }
        });
    }
    on!(on_mute, |ui, s| {
        if let Some(c) = s.crash.take() {
            s.cfg.muted.push(c.app);
            s.cfg.save();
        }
        ui.set_has_crash(false);
        say(&ui, "Muted.");
    });
    {
        let tx = tx.clone();
        let weak = weak.clone();
        ui.on_check_update(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_update_note("Checking...".into());
            }
            let tx = tx.clone();
            std::thread::spawn(move || tx.send(Done::Update(update::check(), true)));
        });
    }
    {
        let tx = tx.clone();
        on!(on_update, |ui, s| {
            let Some(r) = s.release.clone() else { return };
            ui.set_updating(true);
            say(&ui, "Downloading the update...");
            let tx = tx.clone();
            std::thread::spawn(move || {
                if let Err(e) = update::install(&r) {
                    let _ = tx.send(Done::UpdateFailed(e));
                }
            });
        });
    }
    // Background results are handled as they arrive; the timer only keeps the clock and checks files.
    let timer = slint::Timer::default();
    {
        // What the sidebar was last filled for.
        let seen = Rc::new(RefCell::new(None));
        let past = tx.clone();
        let (weak, state) = (weak.clone(), state.clone());
        let refilled = seen.clone();
        {
            let (weak, state) = (weak.clone(), state.clone());
            DRAIN.set(Some(Box::new(move || {
                let Some(ui) = weak.upgrade() else { return };
            while let Ok(done) = rx.try_recv() {
                match done {
                    Done::Crash(c) => {
                        let mut s = state.borrow_mut();
                        if s.cfg.crash_watch && !s.cfg.muted.contains(&c.app) {
                            sys::notify("Process crashed", &format!("{} crashed. Click to diagnose.", c.app));
                            say(&ui, format!("{} crashed.", c.app));
                            ui.set_has_crash(true);
                            s.crash = Some(c);
                        }
                    }
                    Done::Update(result, asked) => match result {
                        Ok(Some(r)) => {
                            let mut s = state.borrow_mut();
                            if s.release.as_ref() != Some(&r) {
                                sys::notify("Update available", &format!("MiniAgent {} is out.", r.version));
                            }
                            ui.set_new_version(r.version.clone().into());
                            s.release = Some(r);
                            ui.set_update_note("".into());
                        }
                        Ok(None) if asked => {
                            ui.set_update_note("Up to date".into());
                            say(&ui, "You're up to date.");
                        }
                        Err(e) if asked => {
                            ui.set_update_note("Check failed, retry".into());
                            say(&ui, format!("Update check failed: {e}"));
                        }
                        _ => {}
                    },
                    Done::UpdateFailed(e) => {
                        ui.set_updating(false);
                        say(&ui, format!("Update failed: {e}"));
                    }
                    Done::Chat(n, e) => {
                        let mut s = state.borrow_mut();
                        if n == s.talk.number {
                            heard(&ui, &mut s.talk, e);
                        }
                    }
                    Done::Audit(result) => report(&ui, result),
                    Done::Gateway(note) => {
                        ui.set_gateway_busy(false);
                        ui.set_gateway_note(note.into());
                    }
                    Done::Deleted(result) => {
                        let s = state.borrow();
                        if let Err(e) = result {
                            say(&ui, e);
                        }
                        refresh_past(&ui, &s, &past);
                    }
                    Done::Past(n, result) => {
                        // A missing Hermes shows up when a message is sent.
                        if n == state.borrow().talk.number {
                            ui.set_loading(false);
                            if let Ok(rows) = result {
                                ui.set_past(past_rows(rows));
                            }
                        }
                    }
                    Done::Folder(p) => {
                        let mut s = state.borrow_mut();
                        s.cfg.work_dir = p;
                        s.cfg.save();
                        s.talk.reset();
                        let _ = start_gateway(&mut s, false);
                        idle(&ui);
                        ui.set_work_dir(s.cfg.work_dir.clone().into());
                        ui.set_folder(s.cfg.work_dir().to_string_lossy().into_owned().into());
                    }
                    Done::Event(sys::Event::Show) => show(&ui),
                    Done::Event(sys::Event::Balloon) => {
                        ui.set_tab(1);
                        show(&ui);
                    }
                    Done::Event(sys::Event::Launch) => {
                        state.borrow_mut().talk.reset();
                        idle(&ui);
                        ui.set_tab(0);
                        show(&ui);
                    }
                    Done::Event(sys::Event::Console) => terminal(&ui, &mut state.borrow_mut()),
                    Done::Event(sys::Event::Quit) => {
                        let _ = slint::quit_event_loop();
                    }
                }
            }
            // A new chat, folder or finished reply changes the list.
            let s = state.borrow();
            let key = (s.talk.number, s.cfg.work_dir(), ui.get_busy());
            let mut seen = refilled.borrow_mut();
            if seen.as_ref() != Some(&key) {
                if !key.2 {
                    refresh_past(&ui, &s, &past);
                }
                *seen = Some(key);
            }
            ui.set_current(s.talk.id.clone().unwrap_or_default().into());
            })));
        }
        let mut checked = std::time::Instant::now();
        let mut env_changed = env_stamp();
        timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
            let Some(ui) = weak.upgrade() else { return };
            let (time, date) = sys::now();
            if ui.get_time() != time.as_str() {
                ui.set_time(time.into());
                ui.set_date(date.into());
            }
            // The lock is applied from a terminal, so look again now and then.
            if checked.elapsed() > Duration::from_secs(2) {
                checked = std::time::Instant::now();
                ui.set_replaced(omarchy::replaced());
                ui.set_signed(setup::signed_in());
                // A fresh install needs a Hermes started, as a new lock does.
                let installed = setup::installed();
                let relock = ui.get_locked() != sandbox::locked() || ui.get_has_hermes() != installed;
                ui.set_has_hermes(installed);
                // A new lock or API key needs a fresh Hermes.
                let stamp = env_stamp();
                if relock || (stamp != env_changed && !ui.get_busy()) {
                    env_changed = stamp;
                    ui.set_locked(sandbox::locked());
                    let mut s = state.borrow_mut();
                    let answering = s.answering;
                    let _ = start_gateway(&mut s, answering);
                    *seen.borrow_mut() = None;
                }
            }
            drain();
        });
    }
    drain();

    // Closing hides to the tray.
    ui.window().on_close_requested(|| {
        if !sys::stays_in_tray() {
            let _ = slint::quit_event_loop();
        }
        slint::CloseRequestResponse::HideWindow
    });
    // The title bar is part of the design.
    let weak = ui.as_weak();
    ui.on_drag_window(move || {
        let Some(ui) = weak.upgrade() else { return };
        // A second press soon after the first is a double click.
        thread_local!(static LAST: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) });
        let now = std::time::Instant::now();
        if LAST.replace(Some(now)).is_some_and(|t| now - t < Duration::from_millis(400)) {
            LAST.set(None);
            ui.window().set_maximized(!ui.window().is_maximized());
        } else {
            sys::drag();
            #[cfg(not(windows))]
            {
                use slint::winit_030::WinitWindowAccessor;
                ui.window().with_winit_window(|w: &slint::winit_030::winit::window::Window| {
                    let _ = w.drag_window();
                });
            }
            // Windows keeps the mouse while it moves the window, so the release never
            // arrives and every later click would still belong to the title bar.
            #[cfg(windows)]
            let weak = ui.as_weak();
            #[cfg(windows)]
            slint::Timer::single_shot(Duration::ZERO, move || {
                if let Some(ui) = weak.upgrade() {
                    ui.window().dispatch_event(slint::platform::WindowEvent::PointerReleased {
                        position: slint::LogicalPosition::new(0.0, 0.0),
                        button: slint::platform::PointerEventButton::Left,
                    });
                }
            });
        }
    });
    let weak = ui.as_weak();
    ui.on_minimize(move || {
        if let Some(ui) = weak.upgrade() {
            ui.window().set_minimized(true);
        }
    });
    let weak = ui.as_weak();
    ui.on_maximize(move || {
        if let Some(ui) = weak.upgrade() {
            ui.window().set_maximized(!ui.window().is_maximized());
        }
    });
    let weak = ui.as_weak();
    ui.on_close_window(move || {
        if !sys::stays_in_tray() {
            let _ = slint::quit_event_loop();
        }
        if let Some(ui) = weak.upgrade() {
            let _ = ui.window().hide();
        }
    });
    if !std::env::args().any(|a| a == "--hidden") {
        show(&ui);
        // First run: no Hermes yet, so install it without being asked.
        if !setup::installed() {
            run_script(&ui, &mut state.borrow_mut(), setup::script(), "Hermes is missing. Installing it in the terminal.");
            // The home screen shows what is left to do.
            ui.set_tab(0);
        }
    }
    slint::run_event_loop_until_quit().expect("event loop");
    stop_gateway(&mut state.borrow_mut());
}
