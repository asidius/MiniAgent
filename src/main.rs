#![cfg_attr(windows, windows_subsystem = "windows")]
// Thread closures that send results back; the size of a failed send does not matter.
#![allow(clippy::result_large_err)]
mod art;
mod audit;
mod chat;
mod config;
mod crash;
mod hermes;
mod md;
mod omarchy;
mod sandbox;
mod setup;
mod shell;
mod sys;
#[cfg(not(windows))]
mod linux;
mod update;
mod vault;

use config::Config;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::{cell::RefCell, rc::Rc, sync::mpsc, time::Duration};

slint::include_modules!();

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
}

#[derive(Default)]
struct Talk {
    session: Option<chat::Session>,
    /// Which session events belong to; older ones are ignored.
    number: u64,
    /// The chat's id, to carry it on.
    id: Option<String>,
    rows: Rc<VecModel<ChatRow>>,
    ask: Option<String>,
    /// Loading a saved chat, which replays it.
    replay: bool,
}

impl Talk {
    fn push(&self, kind: i32, text: impl Into<SharedString>) {
        self.rows.push(row(kind, text.into()));
    }

    fn append(&self, more: &str) {
        let n = self.rows.row_count();
        match self.rows.row_data(n.wrapping_sub(1)) {
            Some(mut r) if r.kind == 1 => {
                r = row(1, format!("{}{more}", r.text).into());
                self.rows.set_row_data(n - 1, r);
            }
            _ => self.push(1, more),
        }
    }

    /// Stop the program but keep the conversation on screen.
    fn end(&mut self) {
        self.session = None;
        self.ask = None;
        self.replay = false;
        self.number += 1;
    }

    fn reset(&mut self) {
        self.end();
        self.id = None;
        self.rows.set_vec(vec![]);
    }
}

fn row(kind: i32, text: SharedString) -> ChatRow {
    let blocks = if kind == 1 { md::blocks(&text) } else { vec![] };
    let blocks = list(blocks.into_iter().map(|b| Block { kind: b.kind, text: b.text.into(), mark: b.mark.into() }).collect());
    ChatRow { kind, text, blocks }
}

fn past_rows(rows: Vec<(String, String)>) -> ModelRc<PastRow> {
    list(rows.into_iter().map(|(id, title)| PastRow { id: id.into(), title: title.into() }).collect())
}

/// Fill the sidebar with this folder's chats.
fn refresh_past(ui: &Main, s: &State, tx: &mpsc::Sender<Done>) {
    if !sandbox::locked() {
        return ui.set_loading(false);
    }
    ui.set_loading(ui.get_past().row_count() == 0);
    let (tx, n, dir) = (tx.clone(), s.talk.number, s.cfg.work_dir());
    std::thread::spawn(move || {
        let _ = tx.send(Done::Past(n, hermes::history(&dir)));
    });
}

/// Start Hermes for this chat.
fn connect(s: &mut State, tx: &mpsc::Sender<Done>) -> Result<(), String> {
    let (tx, n) = (tx.clone(), s.talk.number);
    let session = chat::Session::start(&s.cfg.work_dir(), s.talk.id.as_deref(), move |e| {
        let _ = tx.send(Done::Chat(n, e));
    })?;
    s.talk.session = Some(session);
    Ok(())
}

fn idle(ui: &Main) {
    ui.set_busy(false);
    ui.set_asking("".into());
}

fn send(ui: &Main, s: &mut State, tx: &mpsc::Sender<Done>, text: &str) {
    let text = text.trim();
    if text.is_empty() || ui.get_busy() {
        return;
    }
    ui.set_tab(0);
    if s.talk.session.is_none() {
        if let Err(e) = connect(s, tx) {
            s.talk.push(3, e.as_str());
            return say(ui, "I couldn't start Hermes.");
        }
    }
    if let Some(x) = &mut s.talk.session {
        x.say(text);
    }
    s.talk.push(0, text);
    ui.set_draft("".into());
    ui.set_busy(true);
    say(ui, "Working...");
}

fn heard(ui: &Main, t: &mut Talk, e: chat::Ev) {
    match e {
        chat::Ev::Hello => {
            if let Some(x) = &mut t.session {
                x.hello();
            }
        }
        chat::Ev::Ready(new) => {
            t.replay = false;
            if let Some(x) = &mut t.session {
                t.id = x.ready(new);
            }
        }
        // Only a saved chat being loaded; live messages are already shown.
        chat::Ev::User(text) => {
            if t.replay {
                t.push(0, text);
            }
        }
        chat::Ev::Delta(d) => t.append(&d),
        chat::Ev::Tool(w) => t.push(2, w),
        chat::Ev::Ask { id, what, choices } => {
            t.ask = Some(id);
            ui.set_choices(list(choices.into_iter().map(|(id, name)| ChoiceRow { id: id.into(), name: name.into() }).collect()));
            // Show all of what is being approved.
            ui.set_asking(what.into());
            say(ui, "Waiting for you.");
        }
        chat::Ev::Unsupported(id) => {
            if let Some(x) = &mut t.session {
                x.refuse(&id);
            }
        }
        chat::Ev::Done(error) => {
            idle(ui);
            // A chat that never opened cannot take messages.
            if error.is_some() && t.session.as_ref().is_some_and(|x| !x.is_open()) {
                t.session = None;
                t.replay = false;
            }
            match error {
                Some(e) => {
                    t.push(3, e);
                    say(ui, "That didn't work.");
                }
                None => say(ui, "Done."),
            }
        }
        chat::Ev::Closed(why) => {
            t.session = None;
            if ui.get_busy() {
                idle(ui);
                let why = if why.is_empty() { "Hermes closed unexpectedly.".to_string() } else { why };
                t.push(3, why);
                say(ui, "I lost the connection.");
            }
        }
    }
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

fn run_script(ui: &Main, s: &State, script: Result<String, String>, ok: &str) {
    let r = script.and_then(|script| sys::terminal(&script, &s.cfg.work_dir(), false));
    report(ui, r.map(|_| ok.to_string()));
}

fn stop_gateway(s: &mut State) {
    if let Some(mut c) = s.gateway.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    s.answering = false;
}

/// One sandboxed Hermes for every chat, so each does not start its own (Linux).
fn start_gateway(s: &mut State, answering: bool) -> Result<(), String> {
    stop_gateway(s);
    // Its chats reconnect to the new one on the next message.
    s.talk.end();
    if cfg!(windows) || !sandbox::locked() {
        return Ok(());
    }
    let mut args = vec!["gateway", "run", "--quiet"];
    if !answering {
        args.push("--sessions-only");
    }
    let mut c = sandbox::hermes(&args, &s.cfg.work_dir(), None)?;
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    s.gateway = Some(c.spawn().map_err(|e| format!("Could not start Hermes ({e})."))?);
    s.answering = answering;
    Ok(())
}

/// Linux keeps the gateway as a sandboxed child; Windows uses Hermes's own service.
fn gateway(ui: &Main, s: &mut State, tx: &mpsc::Sender<Done>, verb: &str) {
    if cfg!(windows) {
        if verb == "install" || verb == "uninstall" {
            let r = sandbox::terminal_script(&["gateway".to_string(), verb.to_string()], &s.cfg.work_dir());
            return run_script(ui, s, r, "Opened a terminal.");
        }
        if !ui.get_gateway_busy() {
            ui.set_gateway_busy(true);
            let (tx, verb) = (tx.clone(), verb.to_string());
            std::thread::spawn(move || {
                let _ = tx.send(Done::Gateway(hermes::gateway(&verb)));
            });
        }
        return;
    }
    let running = s.answering && s.gateway.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_none());
    let note = match verb {
        "start" if running => "Already answering.".to_string(),
        "start" => match sandbox::hermes(&["--version"], &s.cfg.work_dir(), None).and_then(|_| start_gateway(s, true)) {
            Ok(()) => {
                idle(ui);
                "Answering from the sandbox until MiniAgent quits.".to_string()
            }
            Err(e) => e,
        },
        // Also one started outside MiniAgent.
        "stop" if sandbox::outside_gateway() => hermes::gateway("stop"),
        "stop" => {
            let _ = start_gateway(s, false);
            idle(ui);
            "Stopped.".to_string()
        }
        _ if sandbox::outside_gateway() => "A gateway is running outside the sandbox. Press Stop.".to_string(),
        _ if running => "Answering from the sandbox.".to_string(),
        _ => "Stopped.".to_string(),
    };
    ui.set_gateway_note(note.into());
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
        if std::env::args().any(|a| a == "--self-update") {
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
        ui.set_autostart(sys::autostart());
        ui.set_version(update::VERSION.into());
        ui.set_work_dir(s.cfg.work_dir.clone().into());
        ui.set_chat(ModelRc::from(s.talk.rows.clone()));
        ui.set_folder(s.cfg.work_dir().to_string_lossy().into_owned().into());
    }

    let _ = start_gateway(&mut state.borrow_mut(), false);

    let (tx, rx) = mpsc::channel::<Done>();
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
        run_script(&ui, &s, omarchy::script(!omarchy::replaced()), "See the terminal.");
    });
    on!(on_setup, |ui, s| {
        run_script(&ui, &s, setup::script(), "Follow the steps in the terminal.");
    });
    on!(on_uninstall, |ui, s| {
        run_script(&ui, &s, setup::uninstall_script(), "Confirm in the terminal.");
    });
    on!(on_lock, |ui, s| {
        run_script(&ui, &s, sandbox::lock_script(), "Enter your password in the terminal.");
    });
    on!(on_set_key, |ui, s| {
        run_script(&ui, &s, Ok(sandbox::key_script().into()), "Paste the key in the terminal.");
    });
    on!(on_install, |ui, s| {
        run_script(&ui, &s, Ok(sandbox::install_script()), "Installing Hermes...");
    });
    on!(on_settings_changed, |ui, s| {
        if ui.get_audit() && !audit::has_password() {
            ui.set_audit(false);
            say(&ui, "Set a log password first.");
        }
        s.cfg.audit = ui.get_audit();
        audit::enable(s.cfg.audit);
        s.cfg.crash_watch = ui.get_crash_watch();
        let before = s.cfg.work_dir();
        s.cfg.work_dir = ui.get_work_dir().into();
        if ui.get_autostart() != sys::autostart() {
            sys::set_autostart(ui.get_autostart());
        }
        s.cfg.save();
        if s.cfg.work_dir() != before {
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
    // Deliver background results on the UI thread.
    let timer = slint::Timer::default();
    {
        // What the sidebar was last filled for.
        let mut seen = None;
        let mut checked = std::time::Instant::now();
        let mut env_changed = env_stamp();
        let past = tx.clone();
        let (weak, state) = (weak.clone(), state.clone());
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(60), move || {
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
                    seen = None;
                }
            }
            // A new chat, folder or finished reply changes the list.
            let s = state.borrow();
            let key = (s.talk.number, s.cfg.work_dir(), ui.get_busy());
            if seen.as_ref() != Some(&key) {
                if !key.2 {
                    refresh_past(&ui, &s, &past);
                }
                seen = Some(key);
            }
            ui.set_current(s.talk.id.clone().unwrap_or_default().into());
        });
    }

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
            let weak = ui.as_weak();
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
            run_script(&ui, &state.borrow(), setup::script(), "Hermes is missing. Installing it in the terminal.");
            // The home screen shows what is left to do.
            ui.set_tab(0);
        }
    }
    slint::run_event_loop_until_quit().expect("event loop");
    stop_gateway(&mut state.borrow_mut());
}
