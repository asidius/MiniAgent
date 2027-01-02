//! The sandboxed Hermes gateway MiniAgent keeps running.
use crate::{hermes, talk::idle, run_script, sandbox, Done, Main, State, Tx};

pub fn stop_gateway(s: &mut State) {
    if let Some(mut c) = s.gateway.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    s.answering = false;
}

/// One sandboxed Hermes for every chat, so each does not start its own (Linux).
pub fn start_gateway(s: &mut State, answering: bool) -> Result<(), String> {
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
pub fn gateway(ui: &Main, s: &mut State, tx: &Tx, verb: &str) {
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
        "start" if crate::net::limited() => "Phone channels need the network. Turn off Web only while answering in General.".to_string(),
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

