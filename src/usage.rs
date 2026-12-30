//! Plan limits and token counts, read from what the agents keep on disk.
use serde_json::Value;
use std::{collections::HashSet, fs, io::BufRead, path::{Path, PathBuf}, time::{Duration, SystemTime, UNIX_EPOCH}};

#[derive(Clone, Default)]
pub struct Meter {
    pub title: String,
    pub detail: String,
    /// 0..1, or negative when there is no limit to show.
    pub used: f32,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn until(secs: i64) -> String {
    match secs {
        ..=0 => "resets now".into(),
        s if s < 3600 => format!("resets in {}m", s / 60),
        s if s < 86400 => format!("resets in {}h {}m", s / 3600, s % 3600 / 60),
        s => format!("resets in {}d {}h", s / 86400, s % 86400 / 3600),
    }
}

/// Seconds since the epoch from "2026-12-27T10:00:00...Z" (UTC).
pub fn epoch(t: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| t.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    Some(days * 86400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?)
}

/// Session logs written in the last week.
fn recent(dir: &Path, out: &mut Vec<(SystemTime, PathBuf)>, depth: u8) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else { continue };
        if md.is_dir() && depth > 0 {
            recent(&e.path(), out, depth - 1);
        } else if e.path().extension().is_some_and(|x| x == "jsonl") {
            if let Ok(t) = md.modified() {
                if t.elapsed().map(|a| a < Duration::from_secs(7 * 86400)).unwrap_or(true) {
                    out.push((t, e.path()));
                }
            }
        }
    }
}

fn lines(p: &Path) -> impl Iterator<Item = String> {
    fs::File::open(p).ok().into_iter().flat_map(|f| std::io::BufReader::new(f).lines().map_while(Result::ok))
}

pub fn short(n: u64) -> String {
    match n {
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
        n if n >= 1_000 => format!("{:.1}k", n as f64 / 1e3),
        n => n.to_string(),
    }
}

fn claude_tokens(dir: &Path) -> Option<u64> {
    let mut files = Vec::new();
    recent(&dir.join("projects"), &mut files, 3);
    if files.is_empty() {
        return None;
    }
    let (mut seen, mut total) = (HashSet::new(), 0);
    for (_, f) in files {
        for l in lines(&f).filter(|l| l.contains("\"usage\"")) {
            let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
            let u = &v["message"]["usage"];
            let id = v["message"]["id"].as_str().unwrap_or_default().to_string();
            if !u.is_object() || !seen.insert(id) || v["timestamp"].as_str().and_then(epoch).is_some_and(|t| now() - t > 7 * 86400) {
                continue;
            }
            total += ["input_tokens", "output_tokens", "cache_creation_input_tokens"].iter().filter_map(|k| u[k].as_u64()).sum::<u64>();
        }
    }
    Some(total)
}

/// Claude's own plan limits, asked with the sign-in Claude Code saved. The token goes only to Anthropic.
fn claude_limits(dir: &Path, who: &str) -> Vec<Meter> {
    let Some(token) = fs::read_to_string(dir.join(".credentials.json")).ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v["claudeAiOauth"]["accessToken"].as_str().map(String::from)) else { return vec![] };
    let Ok(tls) = native_tls::TlsConnector::new() else { return vec![] };
    let res = ureq::AgentBuilder::new().tls_connector(std::sync::Arc::new(tls)).timeout(Duration::from_secs(8)).redirects(0).build()
        .get("https://api.anthropic.com/api/oauth/usage")
        .set("Authorization", &format!("Bearer {token}"))
        .set("anthropic-beta", "oauth-2025-04-20")
        .call();
    let Some(v) = res.ok().and_then(|r| r.into_json::<Value>().ok()) else {
        return vec![Meter { title: format!("Claude {who}"), detail: "Sign-in expired or offline. Run claude once.".into(), used: -1.0 }];
    };
    [("five_hour", "5-hour"), ("seven_day", "weekly")].iter().filter_map(|(k, label)| {
        let used = v[*k]["utilization"].as_f64()?;
        let left = v[*k]["resets_at"].as_str().and_then(epoch).map(|t| until(t - now())).unwrap_or_default();
        Some(Meter { title: format!("Claude {who} {label}"), detail: format!("{used:.0}%  {left}"), used: used as f32 / 100.0 })
    }).collect()
}

/// Codex writes its limits into every session log.
fn codex(dir: &Path, who: &str) -> Vec<Meter> {
    let mut files = Vec::new();
    recent(&dir.join("sessions"), &mut files, 4);
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (_, f) in files.iter().take(5) {
        let last = lines(f).filter(|l| l.contains("\"rate_limits\"")).last();
        let Some(v) = last.and_then(|l| serde_json::from_str::<Value>(&l).ok()) else { continue };
        let stamp = v["timestamp"].as_str().and_then(epoch).unwrap_or_else(now);
        let limits = &v["payload"]["rate_limits"];
        let meters: Vec<Meter> = [("primary", "5-hour"), ("secondary", "weekly")].iter().filter_map(|(k, label)| {
            let w = &limits[*k];
            let used = w["used_percent"].as_f64()?;
            let reset = w["resets_at"].as_i64().or_else(|| w["resets_in_seconds"].as_i64().map(|s| stamp + s))?;
            // A window that has since reset is empty again.
            let used = if reset <= now() { 0.0 } else { used };
            Some(Meter { title: format!("Codex {who} {label}"), detail: format!("{used:.0}%  {}", until(reset - now())), used: used as f32 / 100.0 })
        }).collect();
        if !meters.is_empty() {
            return meters;
        }
    }
    vec![]
}

/// `accounts` is (agent, label, config folder).
pub fn collect(accounts: &[(String, String, PathBuf)]) -> Vec<Meter> {
    let mut out = Vec::new();
    for (agent, who, dir) in accounts {
        match agent.as_str() {
            "claude" => {
                out.extend(claude_limits(dir, who));
                if let Some(t) = claude_tokens(dir) {
                    out.push(Meter { title: format!("Claude {who} tokens"), detail: format!("{} in 7 days", short(t)), used: -1.0 });
                }
            }
            "codex" => out.extend(codex(dir, who)),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(epoch("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch("2026-12-27T10:00:00.5+00:00"), Some(1798365600));
        assert_eq!(until(90000), "resets in 1d 1h");
    }

    #[test]
    fn reads_codex_limits() {
        let d = std::env::temp_dir().join(format!("mini-codex-{}", std::process::id()));
        fs::create_dir_all(d.join("sessions/2026")).unwrap();
        let line = format!(r#"{{"timestamp":"2026-12-27T10:00:00Z","payload":{{"rate_limits":{{"primary":{{"used_percent":40,"resets_at":{}}}}}}}}}"#, now() + 600);
        fs::write(d.join("sessions/2026/a.jsonl"), line).unwrap();
        let m = codex(&d, "Main");
        fs::remove_dir_all(&d).unwrap();
        assert_eq!(m.len(), 1);
        assert!((m[0].used - 0.4).abs() < 0.001);
    }
}
