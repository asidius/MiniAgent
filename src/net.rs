//! Linux: the sandboxes share one private network with no way out. It has to be
//! shared: chats reach the gateway over 127.0.0.1. A relay in it hands HTTPS
//! requests to this proxy outside, which connects to Claude, and to the public
//! web only while a message of yours is being answered.
#[cfg(unix)]
use std::path::PathBuf;
use std::{net::{IpAddr, Shutdown, TcpStream}, sync::{atomic::{AtomicBool, Ordering}, Mutex}};

static LIMIT: AtomicBool = AtomicBool::new(true);

static ANSWERING: AtomicBool = AtomicBool::new(false);
/// Web connections open now, to cut when the answer is finished.
static WEB: Mutex<Vec<TcpStream>> = Mutex::new(Vec::new());

/// Called when a message of yours is sent, and when its answer ends.
pub fn answering(on: bool) {
    let mut web = WEB.lock().unwrap_or_else(|e| e.into_inner());
    ANSWERING.store(on, Ordering::SeqCst);
    if !on {
        for c in web.drain(..) {
            let _ = c.shutdown(Shutdown::Both);
        }
    }
}

pub fn set_limit(on: bool) {
    LIMIT.store(on, Ordering::Relaxed);
}

pub fn limited() -> bool {
    cfg!(unix) && LIMIT.load(Ordering::Relaxed)
}

/// The API, and where a sign-in is renewed.
#[cfg_attr(windows, allow(dead_code))]
const CLAUDE: [&str; 3] = ["api.anthropic.com:443", "console.anthropic.com:443", "platform.claude.com:443"];

/// Where a request wants to go: `host:port`, and the request line to send on
/// for plain HTTP (none for a tunnel).
#[cfg_attr(windows, allow(dead_code))]
fn target(request_line: &str) -> Option<(String, Option<String>)> {
    let mut words = request_line.split_whitespace();
    let (verb, to, version) = (words.next()?, words.next()?, words.next()?);
    if verb == "CONNECT" {
        return Some((to.into(), None));
    }
    let rest = to.strip_prefix("http://")?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let port = host.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok());
    let host = if port { host.to_string() } else { format!("{host}:80") };
    let path = if path.is_empty() { "/" } else { path };
    Some((host, Some(format!("{verb} {path} {version}\r\n"))))
}

/// Not this computer, not your own network.
#[cfg_attr(windows, allow(dead_code))]
fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [x, y, ..] = a.octets();
            !(a.is_private() || a.is_loopback() || a.is_link_local() || a.is_broadcast() || a.is_multicast() || x == 0 || x >= 240 || (x == 100 && (64..128).contains(&y)))
        }
        IpAddr::V6(a) => match a.to_ipv4() {
            Some(v4) => public(IpAddr::V4(v4)),
            // Only global unicast.
            None => a.segments()[0] & 0xe000 == 0x2000,
        },
    }
}

#[cfg(unix)]
fn socket() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(crate::config::dir).join("miniagent-net").join("proxy.sock")
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::{io::{self, BufRead, BufReader, Read, Write}, net::{TcpListener, ToSocketAddrs}, os::unix::{fs::PermissionsExt, net::{UnixListener, UnixStream}}, process::{Child, Command, Stdio}, thread, time::Duration};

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

    /// Connect to the public web, if a message is being answered.
    fn web(host: &str) -> Option<TcpStream> {
        if !ANSWERING.load(Ordering::SeqCst) {
            return None;
        }
        // The addresses checked are the ones connected to.
        let server = host.to_socket_addrs().ok()?.filter(|a| public(a.ip())).find_map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(10)).ok())?;
        let mut open = WEB.lock().unwrap_or_else(|e| e.into_inner());
        if !ANSWERING.load(Ordering::SeqCst) {
            return None;
        }
        open.retain(|c| c.peer_addr().is_ok());
        open.push(server.try_clone().ok()?);
        Some(server)
    }

    /// One request from inside: refuse it, or connect and pass bytes along.
    pub(super) fn proxy(client: UnixStream) -> io::Result<()> {
        let mut reader = BufReader::new(client.try_clone()?);
        let mut first = String::new();
        reader.by_ref().take(8192).read_line(&mut first)?;
        let mut headers = String::new();
        let mut line = String::new();
        while reader.by_ref().take(16384).read_line(&mut line)? > 2 {
            let name = line.to_ascii_lowercase();
            if !name.starts_with("connection:") && !name.starts_with("proxy-") {
                headers += &line;
            }
            line.clear();
        }
        let mut client = client;
        let server = target(&first).and_then(|(host, plain)| {
            let server = if plain.is_none() && CLAUDE.contains(&host.as_str()) { TcpStream::connect(&host).ok() } else { web(&host) };
            server.map(|s| (s, plain))
        });
        let Some((server, plain)) = server else {
            return client.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        };
        let mut up = server.try_clone()?;
        match plain {
            // One request each, so a connection cannot be reused for another site.
            Some(request) => up.write_all(format!("{request}{headers}Connection: close\r\n\r\n").as_bytes())?,
            None => client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?,
        }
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
    fn reads_where_a_request_goes() {
        assert_eq!(target("CONNECT api.anthropic.com:443 HTTP/1.1"), Some(("api.anthropic.com:443".into(), None)));
        assert_eq!(target("GET http://wttr.in/London?f=3 HTTP/1.1"), Some(("wttr.in:80".into(), Some("GET /London?f=3 HTTP/1.1\r\n".into()))));
        assert_eq!(target("GET /local HTTP/1.1"), None);
        assert_eq!(target(""), None);
    }

    #[test]
    fn web_never_means_your_own_network() {
        for bad in ["127.0.0.1", "10.0.0.1", "192.168.1.1", "172.16.0.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "::1", "fe80::1", "fd00::1", "::ffff:127.0.0.1"] {
            assert!(!public(bad.parse().unwrap()), "{bad}");
        }
        for good in ["1.1.1.1", "93.184.216.34", "2606:4700:4700::1111"] {
            assert!(public(good.parse().unwrap()), "{good}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_between_messages_and_local_addresses() {
        use std::{io::{Read, Write}, os::unix::net::UnixStream};
        let ask = |line: &str| {
            let (mut inside, outside) = UnixStream::pair().unwrap();
            let t = std::thread::spawn(move || unix::proxy(outside));
            write!(inside, "{line}\r\n\r\n").unwrap();
            let mut answer = String::new();
            inside.read_to_string(&mut answer).unwrap();
            let _ = t.join();
            answer
        };
        answering(false);
        assert!(ask("CONNECT example.com:443 HTTP/1.1").starts_with("HTTP/1.1 403"));
        answering(true);
        assert!(ask("CONNECT 127.0.0.1:22 HTTP/1.1").starts_with("HTTP/1.1 403"));
        assert!(ask("GET http://192.168.0.1/ HTTP/1.1").starts_with("HTTP/1.1 403"));
        answering(false);
    }
}
