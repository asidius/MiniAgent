//! Linux: the sandboxes share one private network with no way out. It has to be
//! shared: chats reach the gateway over 127.0.0.1. A relay in it hands HTTPS
//! requests to this proxy outside, which connects to Claude and nothing else.
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

static LIMIT: AtomicBool = AtomicBool::new(true);

pub fn set_limit(on: bool) {
    LIMIT.store(on, Ordering::Relaxed);
}

pub fn limited() -> bool {
    cfg!(unix) && LIMIT.load(Ordering::Relaxed)
}

/// The API, and where a sign-in is renewed.
#[cfg_attr(windows, allow(dead_code))]
const ALLOWED: [&str; 3] = ["api.anthropic.com:443", "console.anthropic.com:443", "platform.claude.com:443"];

#[cfg_attr(windows, allow(dead_code))]
fn allowed(request_line: &str) -> Option<&str> {
    let mut words = request_line.split_whitespace();
    let (verb, host) = (words.next()?, words.next()?);
    (verb == "CONNECT" && ALLOWED.contains(&host)).then_some(host)
}

#[cfg(unix)]
fn socket() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(crate::config::dir).join("miniagent-net").join("proxy.sock")
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::{io::{self, BufRead, BufReader, Read, Write}, net::{Shutdown, TcpListener, TcpStream}, os::unix::{fs::PermissionsExt, net::{UnixListener, UnixStream}}, process::{Child, Command, Stdio}, sync::Mutex, thread};

    /// Copy both ways until each side is done.
    fn join(a: TcpStream, b: UnixStream) {
        let (Ok(mut ar), Ok(mut br)) = (a.try_clone(), b.try_clone()) else { return };
        let (mut aw, mut bw) = (a, b);
        let up = thread::spawn(move || {
            let _ = io::copy(&mut ar, &mut bw);
            let _ = bw.shutdown(Shutdown::Write);
        });
        let _ = io::copy(&mut br, &mut aw);
        let _ = aw.shutdown(Shutdown::Write);
        let _ = up.join();
    }

    /// One request from inside: refuse it, or connect and pass bytes along.
    fn proxy(client: UnixStream) -> io::Result<()> {
        let mut reader = BufReader::new(client.try_clone()?);
        let mut first = String::new();
        reader.by_ref().take(4096).read_line(&mut first)?;
        let mut line = String::new();
        while reader.by_ref().take(8192).read_line(&mut line)? > 2 {
            line.clear();
        }
        let mut client = client;
        let Some(host) = allowed(&first) else {
            return client.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        };
        let server = TcpStream::connect(host)?;
        client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
        let mut up = server.try_clone()?;
        up.write_all(reader.buffer())?;
        join(server, client);
        Ok(())
    }

    /// Listen for the sandbox while MiniAgent runs. A second copy leaves the first one be.
    pub fn serve() {
        let path = socket();
        let Some(dir) = path.parent() else { return };
        if std::fs::create_dir_all(dir).is_err() || std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).is_err() {
            return;
        }
        let _ = std::fs::remove_file(&path);
        let Ok(listener) = UnixListener::bind(&path) else { return };
        thread::spawn(move || {
            for c in listener.incoming().flatten() {
                thread::spawn(move || {
                    let _ = proxy(c);
                });
            }
        });
    }

    /// `--relay <socket>`: holds the private network open while MiniAgent runs,
    /// and passes what is asked for inside it to the proxy outside.
    pub fn relay(args: &[String]) -> i32 {
        let [sock] = args else { return 2 };
        let Ok(listener) = TcpListener::bind("127.0.0.1:0") else { return 2 };
        let Ok(address) = listener.local_addr() else { return 2 };
        println!("{} {}", std::process::id(), address.port());
        let sock = sock.clone();
        thread::spawn(move || {
            for c in listener.incoming().flatten() {
                let sock = sock.clone();
                thread::spawn(move || {
                    if let Ok(out) = UnixStream::connect(sock) {
                        join(c, out);
                    }
                });
            }
        });
        // MiniAgent holds the other end: this ends when it quits.
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
        0
    }

    struct Holder {
        child: Child,
        pid: u32,
        port: u16,
    }

    static HOLDER: Mutex<Option<Holder>> = Mutex::new(None);

    fn hold() -> Result<Holder, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // After a package upgrade the running file reads as "miniagent (deleted)".
        let exe = exe.to_string_lossy().trim_end_matches(" (deleted)").to_string();
        // No --dev or --proc: they nest a second user namespace that nsenter cannot join from.
        // No --die-with-parent: it follows the thread that started it, not MiniAgent.
        let mut child = Command::new("bwrap")
            .args(["--unshare-user", "--unshare-net", "--dev-bind", "/", "/", &exe, "--relay"])
            .arg(socket())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Could not start the sandbox network ({e})."))?;
        let mut line = String::new();
        if let Some(out) = child.stdout.take() {
            let _ = BufReader::new(out).read_line(&mut line);
        }
        let mut words = line.split_whitespace();
        match (words.next().and_then(|w| w.parse().ok()), words.next().and_then(|w| w.parse().ok())) {
            (Some(pid), Some(port)) => Ok(Holder { child, pid, port }),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                Err("Could not start the sandbox network.".into())
            }
        }
    }

    /// The command that enters the private network, and the proxy to use inside it.
    pub fn enter() -> Result<(Vec<String>, String), String> {
        let mut holder = HOLDER.lock().unwrap_or_else(|e| e.into_inner());
        if holder.as_mut().is_none_or(|h| !matches!(h.child.try_wait(), Ok(None))) {
            *holder = Some(hold()?);
        }
        let Some(h) = holder.as_ref() else { return Err("Could not start the sandbox network.".into()) };
        let pid = h.pid.to_string();
        let prefix = ["nsenter", "--preserve-credentials", "--user", "--net", "--target", &pid, "--"].map(String::from).to_vec();
        Ok((prefix, format!("http://127.0.0.1:{}", h.port)))
    }
}
#[cfg(unix)]
pub use unix::{enter, relay, serve};
#[cfg(not(unix))]
pub fn serve() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_claude_gets_through() {
        assert_eq!(allowed("CONNECT api.anthropic.com:443 HTTP/1.1"), Some("api.anthropic.com:443"));
        for bad in ["CONNECT example.com:443 HTTP/1.1", "CONNECT api.anthropic.com.evil.test:443 HTTP/1.1", "CONNECT api.anthropic.com:22 HTTP/1.1", "GET http://api.anthropic.com/ HTTP/1.1", ""] {
            assert_eq!(allowed(bad), None, "{bad}");
        }
    }
}
