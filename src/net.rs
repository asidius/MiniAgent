//! Linux: the sandbox has no network of its own. A relay inside it hands HTTPS
//! requests to this proxy outside, which connects to Claude and nothing else.
#[cfg(unix)]
use std::path::PathBuf;
use std::{sync::atomic::{AtomicBool, Ordering}};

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

/// bwrap's last arguments: cut the network and start Hermes through the relay.
pub fn wrap() -> Result<Vec<String>, String> {
    #[cfg(unix)]
    if limited() {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // After a package upgrade the running file reads as "miniagent (deleted)".
        let exe = exe.to_string_lossy().trim_end_matches(" (deleted)").to_string();
        let sock = socket();
        let dir = sock.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        let sock = sock.to_string_lossy().into_owned();
        return Ok(["--unshare-net", "--ro-bind", &dir, &dir, "--ro-bind", &exe, &exe, &exe, "--relay", &sock].map(String::from).to_vec());
    }
    Ok(vec![])
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::{io::{self, BufRead, BufReader, Read, Write}, net::{Shutdown, TcpListener, TcpStream}, os::unix::{fs::PermissionsExt, net::{UnixListener, UnixStream}}, thread};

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

    /// `--relay <socket> <program> <args...>`, run inside the sandbox.
    pub fn relay(args: &[String]) -> i32 {
        let [sock, program, rest @ ..] = args else { return 2 };
        let Ok(listener) = TcpListener::bind("127.0.0.1:0") else { return 2 };
        let Ok(address) = listener.local_addr() else { return 2 };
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
        let url = format!("http://{address}");
        let mut c = std::process::Command::new(program);
        c.args(rest);
        for name in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
            c.env(name, &url);
        }
        c.status().ok().and_then(|s| s.code()).unwrap_or(1)
    }
}
#[cfg(unix)]
pub use unix::{relay, serve};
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
