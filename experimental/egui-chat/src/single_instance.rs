//! One live window per profile: later launches forward their tg:// / t.me link over loopback.
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

use crate::cache_chat::is_telegram_link;

const TIMEOUT: Duration = Duration::from_secs(2);

pub fn file() -> Option<PathBuf> {
    std::env::var_os("RUSTGRAM_HOME")
        .map(PathBuf::from)
        .or_else(dirs::config_dir)
        .map(|dir| dir.join(crate::cache_chat::APP_ID).join("instance"))
}

/// First CLI argument that is a Telegram link.
pub fn link_arg(args: impl IntoIterator<Item = String>) -> Option<String> {
    args.into_iter().find(|arg| is_telegram_link(arg))
}

fn encode(token: &str, url: Option<&str>) -> String {
    format!("{token} {}\n", url.unwrap_or(""))
}

/// The URL ("" = focus only) when the token matches and the link is a Telegram one.
fn decode<'a>(line: &'a str, token: &str) -> Option<&'a str> {
    let (sent, url) = line.trim_end_matches(['\r', '\n']).split_once(' ')?;
    (sent == token && (url.is_empty() || is_telegram_link(url))).then_some(url)
}

fn send(addr: SocketAddr, token: &str, url: Option<&str>) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, TIMEOUT) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(TIMEOUT));
    if stream.write_all(encode(token, url).as_bytes()).is_err() {
        return false;
    }
    let mut reply = String::new();
    BufReader::new(stream.take(16))
        .read_line(&mut reply)
        .is_ok()
        && reply == "ok\n"
}

pub struct Primary {
    listener: TcpListener,
    token: String,
}

/// Ok(None): a running instance took `link`; the caller exits 0.
pub fn claim(path: &Path, link: Option<&str>) -> io::Result<Option<Primary>> {
    if let Some((port, token)) = std::fs::read_to_string(path).ok().and_then(|raw| {
        let (port, token) = raw.trim().split_once(' ')?;
        Some((port.parse::<u16>().ok()?, token.to_owned()))
    }) && send((Ipv4Addr::LOCALHOST, port).into(), &token, link)
    {
        return Ok(None);
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    write!(
        options.open(path)?,
        "{} {token}\n",
        listener.local_addr()?.port()
    )?;
    Ok(Some(Primary { listener, token }))
}

impl Primary {
    /// Each accepted message ("" or a link) arrives here; the UI drains it per frame.
    pub fn serve(self, ctx: egui::Context) -> mpsc::Receiver<String> {
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || {
                for stream in self.listener.incoming().flatten() {
                    let _ = stream.set_read_timeout(Some(TIMEOUT));
                    let mut line = String::new();
                    let Ok(reader) = stream.try_clone() else {
                        continue;
                    };
                    if BufReader::new(reader.take(4096))
                        .read_line(&mut line)
                        .is_err()
                    {
                        continue;
                    }
                    let Some(url) = decode(&line, &self.token) else {
                        continue;
                    };
                    let _ = (&stream).write_all(b"ok\n");
                    if tx.send(url.to_owned()).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        rx
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_arg_picks_telegram_links_only() {
        let a = |v: &[&str]| link_arg(v.iter().map(|s| s.to_string()));
        assert_eq!(
            a(&["--live", "tg://resolve?domain=durov"]).as_deref(),
            Some("tg://resolve?domain=durov")
        );
        assert_eq!(
            a(&["https://t.me/durov/5"]).as_deref(),
            Some("https://t.me/durov/5")
        );
        assert_eq!(a(&["--live"]), None);
        assert_eq!(a(&["https://example.com"]), None);
    }

    #[test]
    fn message_roundtrip_and_rejects() {
        let line = encode("abc", Some("tg://join?invite=XYZ"));
        assert_eq!(decode(&line, "abc"), Some("tg://join?invite=XYZ"));
        assert_eq!(decode(&encode("abc", None), "abc"), Some(""));
        assert_eq!(decode(&line, "wrong"), None);
        assert_eq!(decode("abc https://evil.example\n", "abc"), None);
        assert_eq!(decode("garbage", "abc"), None);
    }

    #[test]
    fn second_instance_forwards_to_primary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("instance");
        let inbox = claim(&path, None)
            .unwrap()
            .expect("first launch is primary")
            .serve(egui::Context::default());
        assert!(
            claim(&path, Some("tg://resolve?domain=durov"))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            inbox.recv_timeout(Duration::from_secs(2)).unwrap(),
            "tg://resolve?domain=durov"
        );
        assert!(claim(&path, None).unwrap().is_none());
        assert_eq!(inbox.recv_timeout(Duration::from_secs(2)).unwrap(), "");
        let port: u16 = std::fs::read_to_string(&path)
            .unwrap()
            .split(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(!send((Ipv4Addr::LOCALHOST, port).into(), "bad", None));
    }

    #[test]
    fn stale_file_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("instance");
        let dead = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        std::fs::write(&path, format!("{dead} deadbeef\n")).unwrap();
        assert!(claim(&path, None).unwrap().is_some());
        assert!(!std::fs::read_to_string(&path).unwrap().contains("deadbeef"));
    }
}
