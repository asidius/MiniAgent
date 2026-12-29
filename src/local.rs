//! Local and network model servers, and how to point an agent at one.
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Model {
    /// "ollama", "lmstudio" or "custom".
    pub server: &'static str,
    /// Root address without /v1.
    pub url: String,
    pub name: String,
}

fn get(url: &str) -> Option<Value> {
    ureq::AgentBuilder::new().timeout(Duration::from_millis(900)).build().get(url).call().ok()?.into_json().ok()
}

pub fn scan(custom: &str) -> Vec<Model> {
    let mut out = Vec::new();
    let custom = custom.trim().trim_end_matches('/').trim_end_matches("/v1").to_string();
    let servers = [("ollama", "http://127.0.0.1:11434".to_string()), ("lmstudio", "http://127.0.0.1:1234".to_string()), ("custom", custom)];
    for (server, url) in servers {
        if url.is_empty() {
            continue;
        }
        let Some(v) = get(&format!("{url}/v1/models")) else { continue };
        for m in v["data"].as_array().into_iter().flatten() {
            if let Some(name) = m["id"].as_str().filter(|n| !n.contains("embed")) {
                out.push(Model { server, url: url.clone(), name: name.into() });
            }
        }
    }
    out
}

/// Agents that can be pointed at a local server.
pub const LINKABLE: &[&str] = &["claude", "codex", "opencode", "qwen", "copilot"];

/// Environment and arguments for running `agent` on `m`.
#[allow(clippy::type_complexity)]
pub fn link(agent: &str, m: &Model) -> Option<(Vec<(String, String)>, Vec<String>)> {
    let v1 = format!("{}/v1", m.url);
    let env = |l: &[(&str, &str)]| l.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
    let args = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    Some(match agent {
        // Ollama and LM Studio both speak the Anthropic API.
        "claude" => (
            env(&[("ANTHROPIC_BASE_URL", &m.url), ("ANTHROPIC_AUTH_TOKEN", "local"), ("ANTHROPIC_API_KEY", ""), ("ANTHROPIC_SMALL_FAST_MODEL", &m.name), ("CLAUDE_CODE_SUBAGENT_MODEL", &m.name)]),
            args(&["--model", &m.name]),
        ),
        "codex" if m.server != "custom" => (vec![], args(&["--oss", "--local-provider", m.server, "-m", &m.name])),
        "opencode" => {
            let cfg = json!({"provider": {"mini": {"npm": "@ai-sdk/openai-compatible", "name": "MiniAgent local",
                "options": {"baseURL": v1}, "models": {&m.name: {"name": m.name}}}}});
            (env(&[("OPENCODE_CONFIG_CONTENT", &cfg.to_string())]), args(&["--model", &format!("mini/{}", m.name)]))
        }
        "qwen" => (env(&[("OPENAI_BASE_URL", &v1), ("OPENAI_API_KEY", "local"), ("OPENAI_MODEL", &m.name)]), args(&["--auth-type", "openai"])),
        "copilot" => (env(&[("COPILOT_PROVIDER_BASE_URL", &v1), ("COPILOT_MODEL", &m.name)]), vec![]),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_every_listed_agent() {
        let m = Model { server: "ollama", url: "http://h:1".into(), name: "q".into() };
        for a in LINKABLE {
            assert!(link(a, &m).is_some(), "{a}");
        }
    }
}
