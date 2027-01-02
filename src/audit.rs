//! Audit log: what MiniAgent sends and receives, Hermes's own history, and the
//! operating system's record of programs and connections, shown on one page.
use crate::{config, sys, vault};
use serde_json::{json, Value};
use std::{fs, io::Write, path::PathBuf, process::Command, sync::atomic::{AtomicBool, Ordering}, sync::Mutex, time::{SystemTime, UNIX_EPOCH}};

static ON: AtomicBool = AtomicBool::new(false);
const DAY: u64 = 86_400;
/// Newest entries kept per source, so the page stays quick.
const CAP: usize = 20_000;

static SEALER: Mutex<Option<vault::Sealer>> = Mutex::new(None);

fn key() -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(dir().join("key.json")).ok()?).ok()
}

pub fn has_password() -> bool {
    key().is_some()
}

fn day_files() -> Vec<(u64, PathBuf)> {
    let Ok(rd) = fs::read_dir(dir()) else { return vec![] };
    let mut files: Vec<(u64, PathBuf)> = rd.flatten()
        .filter_map(|e| Some((e.path().file_name()?.to_str()?.strip_suffix(".jsonl")?.parse().ok()?, e.path())))
        .collect();
    files.sort();
    files
}

fn save(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    private(fs::OpenOptions::new().create(true).write(true).truncate(true)).open(path)?.write_all(text.as_bytes())
}

/// Set the password that opens the logs. Records written before there was one are masked and sealed.
pub fn set_password(password: &str) -> Result<String, String> {
    if password.chars().count() < 8 {
        return Err("Use at least 8 characters.".into());
    }
    if has_password() {
        return Err("A password is already set. Delete all MiniAgent logs to start again.".into());
    }
    let key = vault::create(password);
    let sealer = vault::Sealer::new(&key).ok_or("Could not make the key.")?;
    let failed = |e: std::io::Error| format!("Could not protect the logs ({e}).");
    fs::create_dir_all(dir()).map_err(failed)?;
    for (_, path) in day_files() {
        let old = fs::read_to_string(&path).map_err(failed)?;
        let new: String = old.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["line"].is_string())
            .map(|mut v| {
                v["line"] = vault::mask(v["line"].as_str().unwrap_or_default()).into();
                sealer.seal(&v.to_string()).to_string() + "\n"
            })
            .collect();
        save(&path, &new).map_err(failed)?;
    }
    let _ = fs::remove_file(dir().join("audit.html"));
    save(&dir().join("key.json"), &key.to_string()).map_err(failed)?;
    *SEALER.lock().unwrap_or_else(|e| e.into_inner()) = Some(sealer);
    Ok("Password set. It cannot be recovered, so keep it safe.".into())
}

/// Delete MiniAgent's own logs. `days` keeps that many recent days; None removes all and the password.
pub fn purge(days: Option<u64>) -> Result<String, String> {
    let today = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() / DAY).unwrap_or(0);
    let mut doomed: Vec<PathBuf> = day_files().into_iter()
        .filter(|(day, _)| days.is_none_or(|keep| day + keep <= today))
        .map(|f| f.1)
        .collect();
    // The page holds copies of everything, so it always goes.
    doomed.extend([dir().join("audit.html")]);
    if days.is_none() {
        doomed.push(dir().join("key.json"));
        *SEALER.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    for path in doomed {
        match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("Could not delete {} ({e}).", path.display())),
            _ => {}
        }
    }
    Ok(match days {
        Some(d) => format!("Deleted MiniAgent logs older than {d} days."),
        None => "Deleted all MiniAgent logs and the password.".into(),
    })
}

/// Empty the operating system's log. Asks for administrator rights.
pub fn purge_system() -> Result<String, String> {
    let _ = fs::remove_file(dir().join("audit.html"));
    if !cfg!(windows) {
        sys::terminal("read -rp 'This empties the audit log for the WHOLE computer, not only MiniAgent. Type YES: ' a; [ \"$a\" = YES ] && sudo sh -c 'rm -f /var/log/audit/audit.log.*; : > /var/log/audit/audit.log' && echo 'System log emptied.'", &config::home(), false)?;
        return Ok("Enter your password in that window.".into());
    }
    let inner = crate::shell::encode("wevtutil cl Microsoft-Windows-Sysmon/Operational");
    let mut c = Command::new("powershell");
    c.args(["-NoProfile", "-Command", &format!("Start-Process powershell -Verb RunAs -WindowStyle Hidden -ArgumentList '-EncodedCommand','{inner}'")]);
    hide(&mut c);
    c.spawn().map_err(|e| format!("Could not clear the system log ({e})."))?;
    Ok("Accept the administrator prompt.".into())
}

pub fn enable(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

fn dir() -> PathBuf {
    config::dir().join("audit")
}

/// Only this user may read what is written here.
fn private(options: &mut fs::OpenOptions) -> &mut fs::OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options
}

/// Append one entry to today's file. `way` is "sent", "received" or "launched".
pub fn note(agent: &str, way: &str, line: &str) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let mut sealer = SEALER.lock().unwrap_or_else(|e| e.into_inner());
    if !dir().join("key.json").exists() {
        *sealer = None;
    }
    if sealer.is_none() {
        *sealer = key().as_ref().and_then(vault::Sealer::new);
    }
    // Without a password nothing is written.
    let Some(sealer) = sealer.as_ref() else { return };
    let entry = json!({"t": ms, "agent": agent, "way": way, "line": vault::mask(line)}).to_string();
    let entry = sealer.seal(&entry).to_string() + "\n";
    let _ = fs::create_dir_all(dir());
    let file = dir().join(format!("{}.jsonl", ms / 1000 / DAY));
    if let Ok(mut f) = private(fs::OpenOptions::new().create(true).append(true)).open(file) {
        // One write, so two threads cannot mix their lines.
        let _ = f.write_all(entry.as_bytes());
    }
}

fn row(t: u64, src: &str, kind: &str, text: &str, raw: String) -> Value {
    let short: String = vault::mask(text).chars().take(300).collect();
    json!({"t": t, "src": src, "kind": kind, "text": short, "raw": vault::mask(&raw)})
}

/// The sealed records of the last 7 days that have any.
fn app_records() -> Vec<Value> {
    let mut out = Vec::new();
    for (_, path) in day_files().iter().rev().take(7) {
        for l in fs::read_to_string(path).unwrap_or_default().lines().rev().take(CAP.saturating_sub(out.len())) {
            out.extend(serde_json::from_str::<Value>(l).ok().filter(|v| v["c"].is_string()));
        }
    }
    out
}

/// Seconds as a number (Hermes) to milliseconds.
fn ms(v: &Value) -> u64 {
    (v.as_f64().unwrap_or(0.0) * 1000.0) as u64
}

/// `hermes sessions export`: one session per line, with its messages.
fn history_rows(export: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for l in export.lines() {
        let Ok(s) = serde_json::from_str::<Value>(l) else { continue };
        let source = format!("Hermes {}", s["source"].as_str().unwrap_or("history"));
        for m in s["messages"].as_array().into_iter().flatten() {
            let calls = &m["tool_calls"];
            let mut text = m["content"].as_str().map(str::to_string).unwrap_or_default();
            if text.is_empty() && !calls.is_null() {
                text = calls.to_string();
            }
            out.push(row(ms(&m["timestamp"]), &source, m["role"].as_str().unwrap_or("message"), &text, m.to_string()));
        }
    }
    out.sort_by_key(|r| std::cmp::Reverse(r["t"].as_u64()));
    out.truncate(CAP);
    out
}

fn hermes_rows() -> Result<Vec<Value>, String> {
    // Only this scratch folder goes into the sandbox, never the logs or their key.
    let scratch = config::dir().join("export");
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
    let file = scratch.join("sessions.jsonl");
    let path = file.to_string_lossy().into_owned();
    let mut c = crate::sandbox::hermes(&["sessions", "export", &path], &config::Config::load().work_dir(), Some(&scratch))?;
    let ran = c.output();
    // A link planted there must not be followed.
    let plain = fs::symlink_metadata(&file).is_ok_and(|m| m.is_file());
    let text = plain.then(|| fs::read_to_string(&file));
    let _ = fs::remove_dir_all(&scratch);
    match (ran, text) {
        (Ok(o), Some(Ok(t))) if o.status.success() => Ok(history_rows(&t)),
        _ => Err("Hermes history not included (Hermes missing or export failed).".into()),
    }
}

fn hide(_c: &mut Command) {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(_c, 0x0800_0000);
}

const WINDOWS_READ: &str = r#"$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Get-WinEvent -FilterHashtable @{LogName='Microsoft-Windows-Sysmon/Operational'; Id=1,3,22} -MaxEvents 20000 | ForEach-Object {
  $d = @{}; foreach ($x in ([xml]$_.ToXml()).Event.EventData.Data) { $d[$x.Name] = $x.'#text' }
  @{ t = ([DateTimeOffset]$_.TimeCreated).ToUnixTimeMilliseconds(); id = $_.Id; d = $d } | ConvertTo-Json -Compress
}"#;

fn sysmon_rows(out: &str) -> Vec<Value> {
    out.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).map(|v| {
        let d = &v["d"];
        let f = |k: &str| d[k].as_str().unwrap_or_default();
        let (kind, text) = match v["id"].as_u64() {
            Some(1) => ("process", format!("{}  (from {})", f("CommandLine"), f("ParentImage"))),
            Some(3) => ("network", format!("{} -> {} {}:{}", f("Image"), f("DestinationHostname"), f("DestinationIp"), f("DestinationPort"))),
            _ => ("dns", format!("{} looked up {}", f("Image"), f("QueryName"))),
        };
        row(v["t"].as_u64().unwrap_or(0), "System", kind, &text, serde_json::to_string_pretty(d).unwrap_or_default())
    }).collect()
}

/// auditd writes text with spaces or odd bytes as hex.
fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() || !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.split_ascii_whitespace().find_map(|p| p.strip_prefix(name)?.strip_prefix('='))
}

fn plain(v: &str) -> String {
    match v.strip_prefix('"') {
        Some(q) => q.trim_end_matches('"').to_string(),
        None => unhex(v).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_else(|| v.to_string()),
    }
}

/// An internet socket address: "ip:port". Local sockets give None.
fn address(hex: &str) -> Option<String> {
    let b = unhex(hex)?;
    let port = u16::from_be_bytes([*b.get(2)?, *b.get(3)?]);
    match b[0] {
        2 => Some(format!("{}:{port}", std::net::Ipv4Addr::from(<[u8; 4]>::try_from(b.get(4..8)?).ok()?))),
        10 => Some(format!("[{}]:{port}", std::net::Ipv6Addr::from(<[u8; 16]>::try_from(b.get(8..24)?).ok()?))),
        _ => None,
    }
}

/// `ausearch --raw`: several records per event, tied by "msg=audit(seconds:serial)".
fn auditd_rows(raw: &str) -> Vec<Value> {
    let mut events: std::collections::BTreeMap<(u64, u64), Vec<&str>> = Default::default();
    for l in raw.lines() {
        let Some(id) = l.split_once("msg=audit(").and_then(|x| x.1.split_once(')')).map(|x| x.0) else { continue };
        let Some((time, serial)) = id.split_once(':') else { continue };
        let t = (time.parse::<f64>().unwrap_or(0.0) * 1000.0) as u64;
        events.entry((t, serial.parse().unwrap_or(0))).or_default().push(l);
    }
    events.iter().rev().filter_map(|((t, _), lines)| {
        let find = |kind: &str| lines.iter().find(|l| l.starts_with(&format!("type={kind} ")));
        let exe = find("SYSCALL").and_then(|l| field(l, "exe")).map(plain).unwrap_or_default();
        let (kind, text) = if let Some(args) = find("EXECVE") {
            let words: Vec<String> = (0..).map_while(|i| field(args, &format!("a{i}"))).map(plain).collect();
            ("process", words.join(" "))
        } else {
            let to = find("SOCKADDR").and_then(|l| field(l, "saddr")).and_then(address)?;
            ("network", format!("{exe} -> {to}"))
        };
        Some(row(*t, "System", kind, &text, lines.join("\n")))
    }).take(CAP).collect()
}

fn system_rows() -> Result<Vec<Value>, String> {
    let mut c = if cfg!(windows) {
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-EncodedCommand", &crate::shell::encode(WINDOWS_READ)]);
        c
    } else {
        // Audit records are root's to read; this asks for the password.
        let mut c = Command::new("pkexec");
        c.args(["/usr/bin/ausearch", "-k", "miniagent", "--start", "this-week", "--raw"]);
        c
    };
    hide(&mut c);
    let out = c.output().map_err(|e| format!("System log not included ({e})."))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let rows = if cfg!(windows) { sysmon_rows(&text) } else { auditd_rows(&text) };
    if rows.is_empty() {
        return Err("System log not included: run \"Set up system logging\" first.".into());
    }
    Ok(rows)
}

/// The page in the app's own fonts, all inside the one file.
fn page(data: &str) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let assets: [(&str, &[u8]); 4] = [
        ("__MONO__", include_bytes!("../assets/JetBrainsMono-Regular.ttf")),
        ("__BOLD__", include_bytes!("../assets/JetBrainsMono-Bold.ttf")),
        ("__SERIF__", include_bytes!("../assets/PlayfairDisplay-Black.ttf")),
        ("__MARK__", include_bytes!("../assets/icon.png")),
    ];
    let page = assets.iter().fold(include_str!("../assets/audit.html").to_string(), |p, (name, bytes)| p.replace(name, &STANDARD.encode(bytes)));
    // Logged text goes in last, so it is never treated as a placeholder.
    page.replace("__DATA__", data)
}

/// Build the page and open it. Everything in it is sealed until the password is typed there.
pub fn view() -> Result<String, String> {
    let key = key().ok_or("Set a log password in Settings first.")?;
    let sealer = vault::Sealer::new(&key).ok_or("The log key is damaged. Delete all MiniAgent logs.")?;
    let mut records = app_records();
    let mut notes = Vec::new();
    for more in [hermes_rows(), system_rows()] {
        match more {
            Ok(rows) => records.extend(rows.iter().map(|r| sealer.seal(&r.to_string()))),
            Err(e) => notes.push(e),
        }
    }
    let data = json!({"key": key, "records": records, "notes": notes}).to_string().replace('<', "\\u003c");
    fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    let file = dir().join("audit.html");
    save(&file, &page(&data)).map_err(|e| format!("Could not write the page ({e})."))?;
    sys::open(&file.to_string_lossy());
    Ok(if notes.is_empty() { "Audit log opened.".into() } else { notes.join(" ") })
}

/// Built-in Sysmon: every process, connection and DNS lookup. `__SID__` may read the log.
const WINDOWS_SETUP: &str = r#"$ErrorActionPreference = 'Stop'
if ((Get-WindowsOptionalFeature -Online -FeatureName Sysmon).State -ne 'Enabled') { Enable-WindowsOptionalFeature -Online -FeatureName Sysmon -NoRestart }
$f = "$env:ProgramData\miniagent-sysmon.xml"
'<Sysmon schemaversion="4.90"><EventFiltering><ProcessCreate onmatch="exclude"/><NetworkConnect onmatch="exclude"/><DnsQuery onmatch="exclude"/></EventFiltering></Sysmon>' | Set-Content $f
if (-not (Get-Command sysmon -ErrorAction SilentlyContinue)) { Write-Host 'Restart Windows, then press Set up system logging again.'; return }
sysmon -accepteula -i $f
if ($LASTEXITCODE -ne 0) { sysmon -c $f }
$log = 'Microsoft-Windows-Sysmon/Operational'
wevtutil sl $log /ms:268435456 "/ca:O:BAG:SYD:(A;;0xf0007;;;SY)(A;;0x7;;;BA)(A;;0x1;;;__SID__)"
Write-Host 'System logging is on.'"#;

const LINUX_SETUP: &str = r#"set -e
command -v auditctl >/dev/null || sudo pacman -S --needed audit
u=$(id -u)
printf '%s\n' "-a always,exit -F arch=b64 -S execve -F auid=$u -k miniagent" \
  "-a always,exit -F arch=b64 -S connect -F a2=16 -F auid=$u -k miniagent" \
  "-a always,exit -F arch=b64 -S connect -F a2=28 -F auid=$u -k miniagent" | sudo tee /etc/audit/rules.d/50-miniagent.rules
sudo sed -i 's/^max_log_file *=.*/max_log_file = 50/' /etc/audit/auditd.conf
sudo systemctl enable --now auditd
sudo augenrules --load
echo 'System logging is on.'"#;

pub fn set_up_system() -> Result<String, String> {
    if !cfg!(windows) {
        sys::terminal(LINUX_SETUP, &config::home(), false)?;
        return Ok("Enter your password in that window.".into());
    }
    let inner = crate::shell::encode(WINDOWS_SETUP);
    // The SID is taken before elevating, in case the administrator is another account.
    let outer = format!(
        "$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
if ($sid -notmatch '^S-1-[0-9-]+$') {{ throw 'Unexpected account id.' }}
$s = [Text.Encoding]::Unicode.GetString([Convert]::FromBase64String('{inner}')).Replace('__SID__', $sid)
$e = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($s))
Start-Process powershell -Verb RunAs -ArgumentList '-NoExit','-EncodedCommand',$e"
    );
    let mut c = Command::new("powershell");
    c.args(["-NoProfile", "-EncodedCommand", &crate::shell::encode(&outer)]);
    hide(&mut c);
    c.spawn().map_err(|e| format!("Could not start setup ({e})."))?;
    Ok("Accept the administrator prompt.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_is_self_contained() {
        let p = page("{\"rows\":[{\"t\":1,\"src\":\"System\",\"kind\":\"network\",\"text\":\"__MONO__\",\"raw\":\"x\"}],\"notes\":[]}");
        assert!(p.contains("\"__MONO__\"") && !p.contains("base64,__"));
        let key = vault::create("correct horse");
        let sealer = vault::Sealer::new(&key).unwrap();
        let records = [sealer.seal(r#"{"t":2,"src":"System","kind":"network","text":"a -> b:443","raw":"x"}"#),
            sealer.seal(r#"{"t":1,"agent":"Claude Code","way":"sent","line":"hello there"}"#)];
        let data = json!({"key": key, "records": records, "notes": []}).to_string();
        std::fs::write(std::env::temp_dir().join("mini-audit-page.html"), page(&data)).unwrap();
    }

    #[test]
    fn reads_audit_records() {
        let raw = "type=SYSCALL msg=audit(100.500:7): exe=\"/usr/bin/curl\" key=\"miniagent\"
type=SOCKADDR msg=audit(100.500:7): saddr=020001BB010203040000000000000000
type=SYSCALL msg=audit(101.000:8): exe=\"/usr/bin/sh\"
type=EXECVE msg=audit(101.000:8): argc=3 a0=\"sh\" a1=\"-c\" a2=6563686F206869";
        let r = auditd_rows(raw);
        assert_eq!(r[0]["text"], "sh -c echo hi");
        assert_eq!(r[1]["text"], "/usr/bin/curl -> 1.2.3.4:443");
        assert_eq!(r[1]["t"], 100_500);
    }

    #[test]
    fn reads_hermes_and_sysmon() {
        let h = history_rows(r#"{"source":"telegram","messages":[{"role":"user","content":"hi","timestamp":2.5}]}"#);
        assert_eq!((h[0]["src"].as_str(), h[0]["t"].as_u64()), (Some("Hermes telegram"), Some(2500)));
        let s = sysmon_rows(r#"{"t":1,"id":22,"d":{"Image":"a.exe","QueryName":"x.test"}}"#);
        assert_eq!(s[0]["text"], "a.exe looked up x.test");
    }
}
