#![cfg_attr(windows, windows_subsystem = "windows")]
// Thread closures that send results back; the size of a failed send does not matter.
#![allow(clippy::result_large_err)]
mod agents;
mod art;
mod audit;
mod chat;
mod config;
mod crash;
mod hermes;
mod md;
mod local;
mod omarchy;
mod sys;
#[cfg(not(windows))]
mod linux;
mod update;
mod usage;
mod vault;

use config::{Account, Config};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::{cell::RefCell, rc::Rc, sync::mpsc, time::Duration};

slint::include_modules!();

const MOOD_OK: i32 = 0;
const MOOD_WORRIED: i32 = 1;
const MOOD_SAD: i32 = 2;
const MOOD_MAGIC: i32 = 3;
const MOOD_HAPPY: i32 = 4;

/// Results from the background thread.
enum Done {
    Meters(Vec<usage::Meter>),
    Omarchy(omarchy::Page, Option<Result<String, String>>),
    Models(Vec<local::Model>),
    Crash(crash::Crash),
    Event(sys::Event),
    /// The result, and whether the user asked for it.
    Update(Result<Option<update::Release>, String>, bool),
    UpdateFailed(String),
    /// From the chat numbered so.
    Chat(u64, chat::Ev),
    Folder(String),
    Gateway(String),
    Phone(Vec<(String, String)>, String),
    Audit(Result<String, String>),
    Deleted(Result<(), String>),
    Past(u64, Result<Vec<(String, String)>, String>),
}

#[derive(Default)]
struct State {
    cfg: Config,
    om: Vec<omarchy::Line>,
    meters: Vec<usage::Meter>,
    models: Vec<local::Model>,
    crash: Option<crash::Crash>,
    release: Option<update::Release>,
    warned: std::collections::HashSet<String>,
    talk: Talk,
}

#[derive(Default)]
struct Talk {
    session: Option<chat::Session>,
    /// Which session events belong to; older ones are ignored.
    number: u64,
    /// Claude Code's id, to carry the chat on.
    id: Option<String>,
    account: Vec<(String, String)>,
    rows: Rc<VecModel<ChatRow>>,
    ask: Option<(String, serde_json::Value)>,
    /// Loading a saved Hermes chat, which replays it.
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
    if backend(&s.cfg) == chat::Kind::Hermes {
        ui.set_loading(ui.get_past().row_count() == 0);
        let (tx, n, dir) = (tx.clone(), s.talk.number, s.cfg.work_dir());
        std::thread::spawn(move || {
            let _ = tx.send(Done::Past(n, hermes::history(&dir)));
        });
    } else {
        ui.set_loading(false);
        let account = s.cfg.active.get("claude").cloned().unwrap_or_default();
        let dir = s.cfg.account_dir("claude", &account).unwrap_or_default();
        ui.set_past(past_rows(chat::history(&dir, &s.cfg.work_dir())));
    }
}

fn backend(cfg: &config::Config) -> chat::Kind {
    if cfg.chat == "hermes" { chat::Kind::Hermes } else { chat::Kind::Claude }
}

/// Agents a local model can drive.
fn linkable(cfg: &config::Config) -> Vec<&'static str> {
    local::LINKABLE.iter().copied().filter(|&a| !(cfg.claude_off && a == "claude")).collect()
}

/// Start the chosen agent's program for this chat.
fn connect(s: &mut State, tx: &mpsc::Sender<Done>) -> Result<(), String> {
    let (tx, n) = (tx.clone(), s.talk.number);
    let session = chat::Session::start(backend(&s.cfg), &s.cfg.work_dir(), &s.talk.account, s.talk.id.as_deref(), s.cfg.unattended, move |e| {
        let _ = tx.send(Done::Chat(n, e));
    })?;
    s.talk.session = Some(session);
    Ok(())
}

fn chosen(s: &State) -> Vec<(String, String)> {
    let id = if backend(&s.cfg) == chat::Kind::Hermes { "hermes" } else { "claude" };
    s.cfg.env_for(id)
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
    ui.set_tab(5);
        let account = chosen(s);
    if account != s.talk.account {
        s.talk.reset();
        s.talk.account = account.clone();
    }
    if s.talk.session.is_none() {
        share(&s.cfg);
        if let Err(e) = connect(s, tx) {
            s.talk.push(3, e.as_str());
            return say(ui, MOOD_SAD, "I couldn't start it.");
        }
    }
    if let Some(x) = &mut s.talk.session {
        x.say(text);
    }
    s.talk.push(0, text);
    ui.set_draft("".into());
    ui.set_busy(true);
    say(ui, MOOD_MAGIC, "On it...");
}

fn heard(ui: &Main, t: &mut Talk, e: chat::Ev) {
    match e {
        chat::Ev::Session(id) => t.id = Some(id),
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
        chat::Ev::Start => t.push(1, ""),
        chat::Ev::Delta(d) => t.append(&d),
        chat::Ev::Tool(w) => t.push(2, w),
        chat::Ev::Ask { id, tool, what, input, choices } => {
            // Its multiple-choice box has no screen here yet.
            if tool == "AskUserQuestion" {
                if let Some(x) = &mut t.session {
                    x.send(&chat::deny(&id, "Ask the question in plain text instead."));
                }
                return;
            }
            // Show all of what is being approved.
            let detail = input["command"].as_str().map(|c| format!("{tool}: {c}")).unwrap_or(what);
            t.ask = Some((id, input));
            ui.set_stacked(choices.len() > 5 || choices.iter().any(|c| c.1.len() > 18));
            ui.set_choices(list(choices.into_iter().map(|(id, name)| ChoiceRow { id: id.into(), name: name.into() }).collect()));
            ui.set_asking(detail.into());
            say(ui, MOOD_WORRIED, "Can I do this?");
        }
        chat::Ev::Unsupported(id) => {
            if let Some(x) = &mut t.session {
                x.refuse(&id);
            }
        }
        chat::Ev::Done(error) => {
            idle(ui);
            // A chat that never opened cannot take messages.
            if error.is_some() && t.session.as_ref().is_some_and(|x| x.kind == chat::Kind::Hermes && !x.is_open()) {
                t.session = None;
                t.replay = false;
            }
            match error {
                Some(e) => {
                    t.push(3, e);
                    say(ui, MOOD_SAD, "That didn't work.");
                }
                None => say(ui, MOOD_HAPPY, "Done!"),
            }
        }
        chat::Ev::Closed(why) => {
            t.session = None;
            if ui.get_busy() {
                idle(ui);
                let why = if why.is_empty() { "The agent closed unexpectedly.".to_string() } else { why };
                t.push(3, why);
                say(ui, MOOD_SAD, "I lost the connection.");
            }
        }
    }
}

fn list<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn say(ui: &Main, mood: i32, text: impl Into<SharedString>) {
    ui.set_mood(mood);
    ui.set_speech(text.into());
}

fn redraw(ui: &Main, s: &State) {
    // On Omarchy the default is Omarchy's, shared with its hotkeys.
    let om = omarchy::present();
    let default = if om && !s.cfg.default_agent.contains('|') { omarchy::catalog_id(&omarchy::default_agent()).to_string() } else { s.cfg.default_agent.clone() };
    let shown: Vec<_> = agents::AGENTS.iter().filter(|a| !(s.cfg.claude_off && a.id == "claude")).collect();
    let mut rows: Vec<AgentRow> = shown.iter().map(|a| {
        let installed = agents::installed(a.cmd);
        let (add, lines) = if om {
            let agent = omarchy::agent_id(a.id);
            let provider = if agent == "cursor-agent" { "cursor" } else { agent };
            let add = if omarchy::PROVIDERS.contains(&provider) { format!("add|{provider}") } else { String::new() };
            (add, s.om.iter().filter(|l| l.agent == agent).map(om_line).collect())
        } else {
            let takes = matches!(a.id, "claude" | "codex" | "grok");
            (if takes && installed { "w-add".into() } else { String::new() }, if takes { own_lines(s, a.id) } else { vec![] })
        };
        AgentRow {
            id: a.id.into(),
            name: a.name.into(),
            installed,
            is_default: default == a.id,
            can_install: can_install(a),
            add: add.into(),
            lines: list(lines),
        }
    }).collect();
    rows.sort_by_key(|r| (!r.is_default, r.lines.row_count() == 0));
    let (rows, more): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r.installed || r.is_default || r.lines.row_count() > 0);
    ui.set_agents(list(rows));
    ui.set_more(list(more));
    let hidden = |agent: &str| s.cfg.claude_off && agent == "claude";
    ui.set_om_other(list(s.om.iter()
        .filter(|l| !l.agent.is_empty() && !hidden(&l.agent) && !shown.iter().any(|a| omarchy::agent_id(a.id) == l.agent))
        .map(|l| {
            let mut line = om_line(l);
            if line.title.is_empty() {
                line.title = l.name.as_str().into();
            }
            line
        }).collect()));
    ui.set_om_local(list(s.om.iter().filter(|l| l.agent.is_empty()).map(om_line).collect()));
    let d = &default;
    let name = match d.split_once('|') {
        Some((_, rest)) => format!("local {}", rest.rsplit('|').next().unwrap_or("")),
        None => agents::find(d).map(|a| a.name.to_string()).unwrap_or_else(|| "none".into()),
    };
    ui.set_default_name(name.into());
}

fn meter_row(title: &str, m: &usage::Meter) -> MeterRow {
    MeterRow { title: title.into(), detail: m.detail.as_str().into(), used: m.used }
}

fn om_line(l: &omarchy::Line) -> OmLine {
    OmLine {
        title: l.title.as_str().into(),
        sub: l.sub.as_str().into(),
        status: l.status.as_str().into(),
        meters: list(l.meters.iter().map(|m| meter_row(&m.title, m)).collect()),
        acts: list(l.acts.iter().map(|a| OmAct { id: a.id.as_str().into(), label: a.label.into(), primary: a.primary, ..Default::default() }).collect()),
    }
}

/// Without Omarchy: the sign-ins MiniAgent keeps, each with its limits.
fn own_lines(s: &State, agent: &str) -> Vec<OmLine> {
    let extra: Vec<&str> = s.cfg.accounts.iter().filter(|a| a.agent == agent).map(|a| a.name.as_str()).collect();
    let in_use = s.cfg.active.get(agent).map(String::as_str).unwrap_or_default();
    let product = match agent {
        "claude" => "Claude",
        "codex" => "Codex",
        _ => "Grok",
    };
    std::iter::once("").chain(extra.iter().copied()).filter_map(|name| {
        let who = if name.is_empty() { "Main" } else { name };
        let prefix = format!("{product} {who} ");
        let meters: Vec<MeterRow> = s.meters.iter().filter_map(|m| {
            // A failed check is titled with no window after the name.
            let title = m.title.strip_prefix(&prefix).or_else(|| (m.title == prefix.trim_end()).then_some("usage"))?;
            Some(meter_row(title, m))
        }).collect();
        if extra.is_empty() && meters.is_empty() {
            return None;
        }
        let active = in_use == name;
        let mut acts = Vec::new();
        let mut act = |id: &str, label: &str| acts.push(OmAct { id: id.into(), label: label.into(), primary: false, agent: agent.into(), arg: name.into() });
        if !active {
            act("w-use", "Use");
        }
        if !name.is_empty() {
            act("w-forget", "Forget");
        }
        Some(OmLine {
            title: if extra.is_empty() { "".into() } else { who.into() },
            sub: if !extra.is_empty() && active { "in use".into() } else { "".into() },
            status: "".into(),
            meters: list(meters),
            acts: list(acts),
        })
    }).collect()
}

/// Start an agent in a terminal, installing it first if needed.
fn run(s: &State, id: &str, prompt: &str, model: Option<&local::Model>, console: bool) -> Result<String, String> {
    let a = agents::find(id).ok_or("Pick a default agent first, on the Agents tab.")?;
    let mut env = s.cfg.env_for(id);
    let mut args: Vec<String> = Vec::new();
    if s.cfg.unattended {
        args.extend(a.auto.iter().map(|f| f.to_string()));
    }
    if let Some(m) = model {
        let (e, extra) = local::link(id, m).ok_or_else(|| format!("{} can't use this server.", a.name))?;
        env.extend(e);
        args.extend(extra);
    }
    if !prompt.trim().is_empty() {
        args.extend(agents::prompt_args(id, prompt.trim()));
    }
    let mut script = String::new();
    if !agents::installed(a.cmd) {
        if !can_install(a) {
            sys::open(a.url);
            return Ok(format!("{} has its own installer. Opened its page.", a.name));
        }
        script = install_script(a);
    }
    script += &agents::script(&env, a.cmd, &args);
    audit::note(a.name, "launched", &format!("{} {}", a.cmd, args.join(" ")));
    share(&s.cfg);
    sys::terminal(&script, &s.cfg.work_dir(), console)?;
    Ok(format!("{} is up!", a.name))
}

/// Give every agent the same instructions and skills.
fn share(cfg: &Config) {
    if omarchy::present() {
        let _ = omarchy::instructions(false);
        return;
    }
    let extra: Vec<_> = cfg.all_accounts().into_iter().filter(|a| a.1 != "Main").map(|a| a.2).collect();
    let _ = config::sync(&config::home(), &extra);
}

fn can_install(a: &agents::Agent) -> bool {
    a.id == "hermes" || !a.npm.is_empty()
}

fn install_script(a: &agents::Agent) -> String {
    // Omarchy packages its agents, so use its installer rather than npm.
    if omarchy::present() && !matches!(a.id, "gemini" | "openclaw" | "hermes") {
        return format!("omarchy-install-ai-cli {}\n", agents::quote(omarchy::agent_id(a.id)));
    }
    if !cfg!(windows) {
        let path = agents::SH_PATH;
        if a.id == "hermes" {
            return format!("{path}\ncurl -fsSL https://hermes-agent.nousresearch.com/install.sh | bash\n{path}\nhermes setup\n");
        }
        // Into ~/.local, so no administrator rights are needed for the agent itself.
        return format!("{path}\ncommand -v npm >/dev/null || sudo pacman -S --needed nodejs npm\nnpm install -g --prefix \"$HOME/.local\" {}\n", agents::quote(a.npm));
    }
    // Hermes ships its own installer rather than an npm package.
    if a.id == "hermes" {
        return format!("{}\niex (irm https://hermesagent.com/install.ps1)\n{}\nhermes setup\n", agents::PATH_FIX, agents::PATH_FIX);
    }
    format!(
        "{}\nif (-not (Get-Command npm -ErrorAction SilentlyContinue)) {{ winget install -e --id OpenJS.NodeJS.LTS\n{} }}\nnpm install -g {}\n",
        agents::PATH_FIX,
        agents::PATH_FIX,
        agents::ps_quote(a.npm)
    )
}

/// The default agent, which may be a local model saved as "agent|url|model".
fn run_default(s: &State, prompt: &str, console: bool) -> Result<String, String> {
    if omarchy::present() && !console && !s.cfg.default_agent.contains('|') {
        return omarchy::launch_default(prompt).map(|_| "Launching.".into());
    }
    let mut p = s.cfg.default_agent.splitn(3, '|');
    let id = p.next().unwrap_or_default();
    let model = match (p.next(), p.next()) {
        (Some(url), Some(name)) => {
            let server = if url.ends_with(":11434") && url.contains("127.0.0.1") { "ollama" } else if url.ends_with(":1234") && url.contains("127.0.0.1") { "lmstudio" } else { "custom" };
            Some(local::Model { server, url: url.into(), name: name.into() })
        }
        _ => None,
    };
    run(s, id, prompt, model.as_ref(), console)
}

fn report(ui: &Main, r: Result<String, String>) {
    match r {
        Ok(t) => say(ui, MOOD_OK, t),
        Err(t) => {
            say(ui, MOOD_SAD, t);
            ui.set_tab(1);
        }
    }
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
    ui.set_tab(5);
    let state = Rc::new(RefCell::new(State { cfg: Config::load(), ..Default::default() }));
    sys::terminal_profile();
    {
        let s = state.borrow();
        ui.set_linux(!cfg!(windows));
        ui.set_omarchy(omarchy::present());
        // The rest sign in from their agent's card.
        ui.set_providers(list(omarchy::PROVIDERS.iter()
            .filter(|&&p| omarchy::present() && !agents::AGENTS.iter().any(|a| omarchy::agent_id(a.id) == if p == "cursor" { "cursor-agent" } else { p }))
            .map(|&p| p.into()).collect()));
        ui.set_om_replaced(omarchy::replaced());
        ui.set_unattended(s.cfg.unattended);
        audit::enable(s.cfg.audit);
        ui.set_audit(s.cfg.audit);
        ui.set_has_password(audit::has_password());
        ui.set_crash_watch(s.cfg.crash_watch);
        ui.set_autostart(sys::autostart());
        ui.set_version(update::VERSION.into());
        ui.set_work_dir(s.cfg.work_dir.clone().into());
        ui.set_custom_url(s.cfg.custom_url.clone().into());
        ui.set_linkable(list(linkable(&s.cfg).into_iter().map(Into::into).collect()));
        ui.set_claude(!s.cfg.claude_off);
        ui.set_chat(ModelRc::from(s.talk.rows.clone()));
        ui.set_hermes(s.cfg.chat == "hermes");
        ui.set_folder(s.cfg.work_dir().to_string_lossy().into_owned().into());
        redraw(&ui, &s);
    }

    let (tx, rx) = mpsc::channel::<Done>();
    let (ask_tx, ask_rx) = mpsc::channel::<(Vec<(String, String, std::path::PathBuf)>, String)>();
    // Disk and network work, off the UI thread. Crashes are checked between requests.
    let worker_tx = tx.clone();
    let omarchy_tx = tx.clone();
    std::thread::spawn(move || {
        let mut last = crash::latest().map(|c| c.record).unwrap_or(0);
        let mut req = None;
        let mut idle = 0;
        let (mut stale, mut near) = (0, false);
        let omarchy_refresh = move |force: bool| {
            omarchy::update(force);
            let page = omarchy::page();
            let near = page.near;
            let _ = omarchy_tx.send(Done::Omarchy(page, None));
            near
        };
        if omarchy::present() {
            near = omarchy_refresh(false);
        }
        loop {
            match ask_rx.recv_timeout(Duration::from_secs(20)) {
                Ok(r) => {
                    let _ = worker_tx.send(Done::Models(local::scan(&r.1)));
                    let _ = worker_tx.send(Done::Meters(usage::collect(&r.0)));
                    req = Some(r);
                    idle = 0;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    idle += 1;
                    stale += 1;
                    // Every 15 minutes, or 3 when a limit is close.
                    if omarchy::present() && stale >= if near { 9 } else { 45 } {
                        stale = 0;
                        near = omarchy_refresh(false);
                    }
                    // Usage refreshes every 15 minutes.
                    if idle >= 45 {
                        idle = 0;
                        if let Some(r) = &req {
                            let _ = worker_tx.send(Done::Meters(usage::collect(&r.0)));
                        }
                    }
                    if let Some(c) = crash::latest().filter(|c| c.record > last) {
                        last = c.record;
                        let _ = worker_tx.send(Done::Crash(c));
                    }
                }
            }
        }
    });
    let refresh = {
        let state = state.clone();
        move || {
            let s = state.borrow();
            let _ = ask_tx.send((s.cfg.all_accounts(), s.cfg.custom_url.clone()));
        }
    };
    refresh();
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

    on!(on_launch, |ui, s, id| {
        let r = if id.is_empty() { run_default(&s, "", false) } else { run(&s, &id, "", None, false) };
        report(&ui, r);
    });
    on!(on_console, |ui, s| { report(&ui, run_default(&s, "", true)); });
    {
        let tx = tx.clone();
        on!(on_ask, |ui, s, p| {
            // Claude answers here; other agents still open a terminal.
            if s.cfg.default_agent == "claude" || s.cfg.default_agent == "hermes" || s.cfg.default_agent.is_empty() {
                let want = if s.cfg.default_agent == "hermes" { "hermes" } else { "claude" };
                if s.cfg.chat != want && !ui.get_busy() {
                    s.cfg.chat = want.into();
                    s.cfg.save();
                    s.talk.reset();
                    ui.set_hermes(want == "hermes");
                }
                send(&ui, &mut s, &tx, &p);
            } else {
                report(&ui, run_default(&s, &p, false));
            }
            ui.set_prompt("".into());
        });
    }
    {
        let tx = tx.clone();
        on!(on_send, |ui, s, p| { send(&ui, &mut s, &tx, &p); });
    }
    on!(on_stop, |ui, s| {
        if let Some((id, _)) = s.talk.ask.take() {
            if let Some(x) = &mut s.talk.session {
                x.answer(&id, &serde_json::Value::Null, None);
            }
        }
        if let Some(x) = &mut s.talk.session {
            x.stop();
        }
        ui.set_asking("".into());
        say(&ui, MOOD_OK, "Stopping.");
    });
    on!(on_allow, |ui, s, choice| {
        if let Some((id, input)) = s.talk.ask.take() {
            if let Some(x) = &mut s.talk.session {
                x.answer(&id, &input, Some(choice.as_str()));
            }
        }
        ui.set_asking("".into());
        say(&ui, MOOD_MAGIC, "On it...");
    });
    on!(on_new_chat, |ui, s| {
        s.talk.reset();
        idle(&ui);
                say(&ui, MOOD_OK, "Fresh start!");
    });
    on!(on_switch, |ui, s, hermes| {
        let want = if hermes { "hermes" } else { "claude" };
        if ui.get_busy() || (!hermes && s.cfg.claude_off) || (s.cfg.chat == "hermes") == hermes {
            return;
        }
        s.cfg.chat = want.into();
        s.cfg.save();
        s.talk.reset();
        ui.set_hermes(hermes);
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
        if backend(&s.cfg) == chat::Kind::Hermes {
            let tx = gone.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Done::Deleted(hermes::delete(&id)));
            });
        } else {
            let dir = s.cfg.account_dir("claude", &s.cfg.active.get("claude").cloned().unwrap_or_default()).unwrap_or_default();
            let _ = gone.send(Done::Deleted(chat::delete(&dir, &s.cfg.work_dir(), &id)));
        }
    });
    let gate = tx.clone();
    on!(on_gateway, |ui, s, verb| {
        match verb.as_str() {
            // These may ask questions or need Windows' approval.
            "install" | "uninstall" | "dashboard" => {
                let args: Vec<String> = if verb == "dashboard" { vec![verb.to_string()] } else { vec!["gateway".into(), verb.to_string()] };
                let script = agents::script(&s.cfg.env_for("hermes"), "hermes", &args);
                report(&ui, sys::terminal(&script, &s.cfg.work_dir(), false).map(|_| "Opened a terminal.".into()));
            }
            "start" | "stop" | "restart" | "status"
                if !ui.get_gateway_busy() => {
                    ui.set_gateway_busy(true);
                    let (tx, verb) = (gate.clone(), verb.to_string());
                    std::thread::spawn(move || {
                        let _ = tx.send(Done::Gateway(hermes::gateway(&verb)));
                    });
                }
            _ => {}
        }
    });
    let phone = tx.clone();
    on!(on_phone, |ui, _s, op, name, command| {
        if ui.get_phone_busy() {
            return;
        }
        ui.set_phone_busy(true);
        let (tx, op, name, command) = (phone.clone(), op.to_string(), name.to_string(), command.to_string());
        std::thread::spawn(move || {
            let done = match op.as_str() {
                "add" => hermes::add_command(&name, &command),
                "remove" => hermes::remove_command(&name),
                "power" => hermes::add_power_commands(),
                _ => Ok(()),
            };
            let note = match done {
                Err(e) => e,
                Ok(()) if op == "list" => String::new(),
                // The gateway only reads its commands when it starts.
                Ok(()) => {
                    hermes::gateway("restart");
                    "Saved. The gateway was restarted.".into()
                }
            };
            let _ = tx.send(Done::Phone(hermes::phone_commands(), note));
        });
    });
    let load = tx.clone();
    on!(on_resume, |ui, s, id| {
        if backend(&s.cfg) == chat::Kind::Hermes {
            s.talk.reset();
            s.talk.account = chosen(&s);
            s.talk.id = Some(id.into());
            s.talk.replay = true;
            if let Err(e) = connect(&mut s, &load) {
                s.talk.push(3, e.as_str());
            }
            ui.set_current(s.talk.id.clone().unwrap_or_default().into());
            return;
        }
        let dir = s.cfg.account_dir("claude", &s.cfg.active.get("claude").cloned().unwrap_or_default()).unwrap_or_default();
        s.talk.reset();
        s.talk.account = s.cfg.env_for("claude");
        for (kind, text) in chat::transcript(&chat::project_dir(&dir, &s.cfg.work_dir()).join(format!("{id}.jsonl"))) {
            s.talk.push(kind, text);
        }
        ui.set_current(id.clone());
        s.talk.id = Some(id.into());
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
    on!(on_to_terminal, |ui, s| {
        let mut args = Vec::new();
        if let Some(id) = &s.talk.id {
            args = vec!["--resume".to_string(), id.clone()];
        }
        let cmd = if backend(&s.cfg) == chat::Kind::Hermes { "hermes" } else { "claude" };
        let script = agents::script(&chosen(&s), cmd, &args);
        // Two programs must not write one chat at once.
        let r = sys::terminal(&script, &s.cfg.work_dir(), false);
        if r.is_ok() {
            s.talk.end();
            idle(&ui);
        }
        report(&ui, r.map(|_| "Carrying on in the terminal.".into()));
    });
    on!(on_make, |ui, s, kind| {
        let p = match kind.as_str() {
            "theme" if cfg!(windows) => "Ask me for a mood, then make a Windows theme (.theme file, wallpaper, accent and Windows Terminal scheme). Show it before applying.",
            "theme" => "Ask me for a mood, then make a desktop theme for this Linux system (Omarchy if present). Show it before applying.",
            "app" => "Ask me what small desktop app I want, then build it in a new folder here.",
            _ => "Ask me what game I want, then make it as a single offline HTML page in a new folder here.",
        };
        if omarchy::present() && kind != "app" {
            return report(&ui, omarchy::studio(&kind).map(|_| "Opening the studio.".into()));
        }
        report(&ui, run_default(&s, p, false));
    });
    let om = tx.clone();
    on!(on_om, |ui, _s, id, name| {
        if ui.get_om_busy() {
            return;
        }
        ui.set_om_busy(true);
        let (tx, id, name) = (om.clone(), id.to_string(), name.to_string());
        std::thread::spawn(move || {
            let result = omarchy::act_on(&id, &name);
            if id == "refresh" {
                omarchy::update(true);
            } else {
                // Commands that only start something need a moment before it shows.
                std::thread::sleep(Duration::from_millis(1200));
            }
            let _ = tx.send(Done::Omarchy(omarchy::page(), Some(result)));
        });
    });
    on!(on_set_default, |ui, s, id| {
        if omarchy::present() {
            if let Err(e) = omarchy::set_default(&id) {
                return report(&ui, Err(e));
            }
        }
        s.cfg.default_agent = id.into();
        s.cfg.save();
        redraw(&ui, &s);
        say(&ui, MOOD_MAGIC, "New default set!");
    });
    on!(on_install, |ui, s, id| {
        let Some(a) = agents::find(&id) else { return };
        if !can_install(a) {
            sys::open(a.url);
        } else {
            report(&ui, sys::terminal(&install_script(a), &s.cfg.work_dir(), false).map(|_| format!("Installing {}...", a.name)));
            ui.set_mood(MOOD_MAGIC);
        }
    });
    on!(on_run_local, |ui, s, i| {
        let agents = linkable(&s.cfg);
        let id = agents[ui.get_model_agent() as usize % agents.len()];
        if let Some(m) = s.models.get(i as usize) {
            report(&ui, run(&s, id, "", Some(m), false));
        }
    });
    on!(on_use_local, |ui, s, i| {
        let agents = linkable(&s.cfg);
        let id = agents[ui.get_model_agent() as usize % agents.len()];
        let Some(d) = s.models.get(i as usize).filter(|m| local::link(id, m).is_some()).map(|m| format!("{id}|{}|{}", m.url, m.name)) else {
            return say(&ui, MOOD_SAD, "That agent can't use this server.");
        };
        s.cfg.default_agent = d;
        s.cfg.save();
        redraw(&ui, &s);
        say(&ui, MOOD_MAGIC, "Local model is the default.");
    });
    on!(on_pull, |ui, s, name| {
        let name = name.trim();
        if !name.is_empty() {
            let script = format!("ollama pull {}", agents::quote(name));
            report(&ui, sys::terminal(&script, &s.cfg.work_dir(), false).map(|_| "Downloading. Press Scan when done.".into()));
        }
    });
    on!(on_add_account, |ui, s, agent, name| {
        let name = config::clean_name(&name);
        if name.is_empty() || name.eq_ignore_ascii_case("main") || s.cfg.accounts.iter().any(|a| a.agent == agent.as_str() && a.name.eq_ignore_ascii_case(&name)) {
            return say(&ui, MOOD_SAD, "Give the account a new name first.");
        }
        let Some(d) = s.cfg.account_dir(&agent, &name) else { return };
        let _ = std::fs::create_dir_all(d);
        s.cfg.accounts.push(Account { agent: agent.to_string(), name: name.clone() });
        s.cfg.active.insert(agent.to_string(), name);
        s.cfg.save();
        redraw(&ui, &s);
        report(&ui, run(&s, &agent, "", None, false).map(|_| "Sign in to the new account in that window.".into()));
    });
    on!(on_use_account, |ui, s, agent, name| {
        s.cfg.active.insert(agent.into(), name.into());
        s.cfg.save();
        redraw(&ui, &s);
    });
    on!(on_remove_account, |ui, s, agent, name| {
        // The folder stays on disk so a sign-in is never lost by a slip.
        s.cfg.accounts.retain(|a| !(a.agent == agent.as_str() && a.name == name.as_str()));
        if s.cfg.active.get(agent.as_str()).is_some_and(|a| a == name.as_str()) {
            s.cfg.active.remove(agent.as_str());
        }
        s.cfg.save();
        redraw(&ui, &s);
    });
    on!(on_settings_changed, |ui, s| {
        s.cfg.unattended = ui.get_unattended();
        if ui.get_audit() && !audit::has_password() {
            ui.set_audit(false);
            say(&ui, MOOD_WORRIED, "Set a log password first.");
        }
        s.cfg.audit = ui.get_audit();
        audit::enable(s.cfg.audit);
        s.cfg.crash_watch = ui.get_crash_watch();
        let before = s.cfg.work_dir();
        s.cfg.work_dir = ui.get_work_dir().into();
        s.cfg.custom_url = ui.get_custom_url().into();
        if ui.get_autostart() != sys::autostart() {
            sys::set_autostart(ui.get_autostart());
        }
        s.cfg.save();
        if s.cfg.work_dir() != before {
            s.talk.reset();
            idle(&ui);
            ui.set_folder(s.cfg.work_dir().to_string_lossy().into_owned().into());
        }
    });
    {
        let refresh = refresh.clone();
        on!(on_claude_changed, |ui, s| {
            let off = !ui.get_claude();
            // Not under a running reply.
            if ui.get_busy() {
                ui.set_claude(!s.cfg.claude_off);
                return say(&ui, MOOD_WORRIED, "Wait for the reply to finish.");
            }
            let was = s.cfg.chat == "hermes";
            s.cfg.claude_off = off;
            s.cfg.apply_claude();
            s.cfg.save();
            if was != (s.cfg.chat == "hermes") {
                s.talk.reset();
                idle(&ui);
                ui.set_hermes(true);
            }
            ui.set_model_agent(0);
            ui.set_linkable(list(linkable(&s.cfg).into_iter().map(Into::into).collect()));
            redraw(&ui, &s);
            drop(s);
            refresh();
        });
    }
    let audited = tx.clone();
    on!(on_view_audit, |ui, s| {
        let _ = &s;
        say(&ui, MOOD_OK, "Collecting logs...");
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
    on!(on_edit_instructions, |ui, s| {
        let _ = &s;
        if omarchy::present() {
            return report(&ui, omarchy::instructions(true).map(|_| "Opening your instructions.".into()));
        }
        let _ = config::sync(&config::home(), &[]);
        let p = config::instructions(&config::home());
        let editor = if cfg!(windows) { "notepad" } else { "${EDITOR:-nano}" };
        report(&ui, sys::terminal(&format!("{editor} {}; exit", agents::quote(&p.to_string_lossy())), &config::home(), false).map(|_| "Save, then press Sync.".into()));
    });
    on!(on_sync, |ui, s| {
        let extra: Vec<_> = s.cfg.all_accounts().into_iter().filter(|a| a.1 != "Main").map(|a| a.2).collect();
        match config::sync(&config::home(), &extra) {
            Ok(n) => say(&ui, MOOD_OK, format!("Synced. {n} file(s) updated.")),
            Err(e) => say(&ui, MOOD_SAD, format!("Sync failed: {e}")),
        }
    });
    on!(on_get, |ui, s, what| {
        let winget = |id: &str, source: &str| sys::terminal(&format!("winget install -e --id {id}{source}"), &s.cfg.work_dir(), false).map(|_| "Installing...".to_string());
        if !cfg!(windows) {
            match what.as_str() {
                "ollama" => report(&ui, sys::terminal("sudo pacman -S --needed ollama && sudo systemctl enable --now ollama", &s.cfg.work_dir(), false).map(|_| "Installing...".to_string())),
                "lmstudio" => sys::open("https://lmstudio.ai/download"),
                "claude-app" => sys::open("https://claude.ai/download"),
                "chatgpt-app" => sys::open("https://chatgpt.com/download"),
                _ => {}
            }
            return;
        }
        match what.as_str() {
            "ollama" => report(&ui, winget("Ollama.Ollama", "")),
            "lmstudio" => report(&ui, winget("ElementLabs.LMStudio", "")),
            "claude-app" => report(&ui, winget("Anthropic.Claude", "")),
            "chatgpt-app" => report(&ui, winget("9NT1R1C2HH7J", " --source msstore")),
            _ => {}
        }
    });
    on!(on_diagnose, |ui, s| {
        if let Some(c) = &s.crash {
            report(&ui, run_default(&s, &crash::prompt(c), false));
            ui.set_has_crash(false);
        }
    });
    on!(on_mute, |ui, s| {
        if let Some(c) = s.crash.take() {
            s.cfg.muted.push(c.app);
            s.cfg.save();
        }
        ui.set_has_crash(false);
        say(&ui, MOOD_OK, "Muted.");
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
            say(&ui, MOOD_MAGIC, "Downloading the update...");
            let tx = tx.clone();
            std::thread::spawn(move || {
                if let Err(e) = update::install(&r) {
                    let _ = tx.send(Done::UpdateFailed(e));
                }
            });
        });
    }
    {
        let refresh = refresh.clone();
        ui.on_refresh(refresh);
    }
    ui.on_rescan(refresh.clone());

    // Deliver background results on the UI thread.
    let timer = slint::Timer::default();
    {
        // What the sidebar was last filled for.
        let mut seen = None;
        let past = tx.clone();
        let (weak, state) = (weak.clone(), state.clone());
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(60), move || {
            let Some(ui) = weak.upgrade() else { return };
            while let Ok(done) = rx.try_recv() {
                match done {
                    Done::Meters(m) => {
                        let mut s = state.borrow_mut();
                        for x in &m {
                            // Warn once each time a limit passes 95%.
                            if x.used >= 0.95 && s.warned.insert(x.title.clone()) {
                                sys::notify("Limit nearly used", &format!("{}: {}", x.title, x.detail));
                                say(&ui, MOOD_WORRIED, "A limit is nearly used up.");
                            } else if x.used < 0.95 {
                                s.warned.remove(&x.title);
                            }
                        }
                        s.meters = m;
                        redraw(&ui, &s);
                    }
                    Done::Omarchy(page, result) => {
                        {
                            let mut s = state.borrow_mut();
                            if !s.cfg.default_agent.contains('|') {
                                s.cfg.default_agent = omarchy::catalog_id(&page.default).into();
                            }
                            s.om = page.lines;
                            redraw(&ui, &s);
                        }
                        ui.set_om_total(page.total.into());
                        ui.set_om_replaced(omarchy::replaced());
                        if let Some(r) = result {
                            ui.set_om_busy(false);
                            match r {
                                Ok(t) => say(&ui, MOOD_HAPPY, t),
                                Err(t) => say(&ui, MOOD_SAD, t),
                            }
                        }
                    }
                    Done::Models(m) => {
                        ui.set_models(list(m.iter().map(|m| ModelRow { name: m.name.clone().into(), server: m.server.into() }).collect()));
                        state.borrow_mut().models = m;
                    }
                    Done::Crash(c) => {
                        let mut s = state.borrow_mut();
                        if s.cfg.crash_watch && !s.cfg.muted.contains(&c.app) {
                            sys::notify("Process crashed", &format!("{} crashed. Click to diagnose.", c.app));
                            say(&ui, MOOD_WORRIED, format!("{} crashed!", c.app));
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
                            say(&ui, MOOD_OK, "You're up to date.");
                        }
                        Err(e) if asked => {
                            ui.set_update_note("Check failed, retry".into());
                            say(&ui, MOOD_SAD, format!("Update check failed: {e}"));
                        }
                        _ => {}
                    },
                    Done::UpdateFailed(e) => {
                        ui.set_updating(false);
                        say(&ui, MOOD_SAD, format!("Update failed: {e}"));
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
                    Done::Phone(list, note) => {
                        let rows: Vec<PhoneRow> = list.into_iter().map(|(name, command)| PhoneRow { name: name.into(), command: command.into() }).collect();
                        ui.set_phone_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
                        ui.set_phone_note(note.into());
                        ui.set_phone_busy(false);
                    }
                    Done::Deleted(result) => {
                        let s = state.borrow();
                        if let Err(e) = result {
                            say(&ui, MOOD_SAD, e);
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
                        idle(&ui);
                        ui.set_work_dir(s.cfg.work_dir.clone().into());
                        ui.set_folder(s.cfg.work_dir().to_string_lossy().into_owned().into());
                                            }
                    Done::Event(sys::Event::Show) => {
                        show(&ui);
                        redraw(&ui, &state.borrow());
                    }
                    Done::Event(sys::Event::Balloon) => {
                        ui.set_tab(1);
                        show(&ui);
                    }
                    Done::Event(sys::Event::Launch) => report(&ui, run_default(&state.borrow(), "", false)),
                    Done::Event(sys::Event::Console) => report(&ui, run_default(&state.borrow(), "", true)),
                    Done::Event(sys::Event::Refresh) => refresh(),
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
            // A new chat, agent, folder or finished reply changes the list.
            let s = state.borrow();
            let key = (s.talk.number, s.cfg.chat.clone(), s.cfg.work_dir(), ui.get_busy());
            if seen.as_ref() != Some(&key) {
                if !key.3 {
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
    }
    slint::run_event_loop_until_quit().expect("event loop");
}
