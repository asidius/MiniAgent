//! The open chat: its rows on screen and the Hermes session behind it.
use crate::{chat, hermes, list, md, net, sandbox, say, Block, ChatRow, ChoiceRow, Done, Main, PastRow, State, Tx};
use slint::{Model, ModelRc, SharedString, VecModel};
use std::rc::Rc;

#[derive(Default)]
pub struct Talk {
    pub session: Option<chat::Session>,
    /// Which session events belong to; older ones are ignored.
    pub number: u64,
    /// The chat's id, to carry it on.
    pub id: Option<String>,
    pub rows: Rc<VecModel<ChatRow>>,
    pub ask: Option<String>,
    /// Loading a saved chat, which replays it.
    pub replay: bool,
}

impl Talk {
    pub fn push(&self, kind: i32, text: impl Into<SharedString>) {
        self.rows.push(row(kind, text.into()));
    }

    pub fn append(&self, more: &str) {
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
    pub fn end(&mut self) {
        net::answering(false);
        self.session = None;
        self.ask = None;
        self.replay = false;
        self.number += 1;
    }

    pub fn reset(&mut self) {
        self.end();
        self.id = None;
        self.rows.set_vec(vec![]);
    }
}

pub fn row(kind: i32, text: SharedString) -> ChatRow {
    let blocks = if kind == 1 { md::blocks(&text) } else { vec![] };
    let blocks = list(blocks.into_iter().map(|b| Block { kind: b.kind, text: b.text.into(), mark: b.mark.into() }).collect());
    ChatRow { kind, text, blocks }
}

pub fn past_rows(rows: Vec<(String, String)>) -> ModelRc<PastRow> {
    list(rows.into_iter().map(|(id, title)| PastRow { id: id.into(), title: title.into() }).collect())
}

/// Fill the sidebar with this folder's chats.
pub fn refresh_past(ui: &Main, s: &State, tx: &Tx) {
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
pub fn connect(s: &mut State, tx: &Tx) -> Result<(), String> {
    let (tx, n) = (tx.clone(), s.talk.number);
    let session = chat::Session::start(&s.cfg.work_dir(), s.talk.id.as_deref(), move |e| {
        let _ = tx.send(Done::Chat(n, e));
    })?;
    s.talk.session = Some(session);
    Ok(())
}

pub fn idle(ui: &Main) {
    net::answering(false);
    ui.set_busy(false);
    ui.set_asking("".into());
}

pub fn send(ui: &Main, s: &mut State, tx: &Tx, text: &str) {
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
    net::answering(true);
    if !s.talk.session.as_mut().is_some_and(|x| x.say(text)) {
        // The draft stays, to be sent again.
        s.talk.end();
        s.talk.push(3, "Hermes stopped taking messages. Send it again.");
        return say(ui, "I lost the connection.");
    }
    s.talk.push(0, text);
    ui.set_draft("".into());
    ui.set_busy(true);
    say(ui, "Working...");
}

pub fn heard(ui: &Main, t: &mut Talk, e: chat::Ev) {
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

