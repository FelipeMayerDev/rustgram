//! Update check: one request to GitHub's "latest release" (published, not
//! drafts or pre-releases), or to its download page when the API refuses, and, when asked, the download of this system's
//! installer, checked against the release's SHA256SUMS.
//!
//! Nothing else is sent: no telemetry, no identifiers, the User-Agent is
//! "Rustgram/<version>". The request goes through the user's proxy when one
//! is set (SOCKS5 or HTTP); the WebSocket bypass only reaches Telegram, so
//! then GitHub is asked directly.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;

use crate::error::UiError;
use crate::proxy::ProxyConfig;

// The fork's releases until the repository itself is renamed.
const LATEST: &str = "https://api.github.com/repos/FelipeMayerDev/rustgram/releases/latest";
/// The same releases outside the API, which allows each public address only 60
/// requests an hour; behind a provider's NAT many people share one.
const RELEASES: &str = "https://github.com/FelipeMayerDev/rustgram/releases";
const SUMS: [&str; 2] = ["SHA256SUMS", "SHA256SUMS.txt"];
/// (prefix, suffix) of the AppImage `install_standalone` puts in place.
const APPIMAGE: (&str, &str) = ("Rustgram-", "-x86_64.AppImage");
/// The standalone Windows executable, which replaces itself too.
const WINDOWS_EXE: (&str, &str) = ("Rustgram-", "-windows-x64.exe");
const TIMEOUT: Duration = Duration::from_secs(20);
/// GitHub sends assets through one or two redirects.
const MAX_REDIRECTS: usize = 5;
/// Largest answer kept in memory (the release JSON, the sums file).
const MAX_SMALL: usize = 4 * 1024 * 1024;

/// A newer published release.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// "0.3.1"
    pub version: String,
    /// The release page ("Что нового").
    pub page: String,
    /// The release text, in Markdown.
    pub notes: String,
    /// This system's installer, when the release has one.
    pub asset: Option<Asset>,
    /// The URL of SHA256SUMS.txt, when the release has it.
    pub sums: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Deserialize)]
struct RawRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

#[derive(Clone, Deserialize)]
struct RawAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// "v0.3.1" or "0.3.1" as numbers; `None` for anything else.
pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let text = text.trim().trim_start_matches(['v', 'V']);
    // "0.3.1-beta" is not offered: pre-release suffixes are not parsed.
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Whether `latest` is newer than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

/// The installer for this system among the release's files:
/// rustgram-{windows-x64,windows-x86,windows-arm64}-…-setup.exe,
/// rustgram-macos-{apple-silicon,intel}-….dmg, rustgram-linux-x64-….AppImage
/// (or .deb when not running as an AppImage).
fn pick_asset<'a>(names: impl Iterator<Item = &'a str>, prefix: &str, suffix: &str) -> Option<&'a str> {
    names.into_iter().find(|n| n.starts_with(prefix) && n.ends_with(suffix))
}

/// (prefix, suffix) of this system's installer name.
pub fn platform() -> Option<(&'static str, &'static str)> {
    if cfg!(target_os = "windows") {
        let prefix = if cfg!(target_arch = "x86_64") {
            "rustgram-windows-x64-"
        } else if cfg!(target_arch = "x86") {
            "rustgram-windows-x86-"
        } else if cfg!(target_arch = "aarch64") {
            "rustgram-windows-arm64-"
        } else {
            return None;
        };
        Some((prefix, "-setup.exe"))
    } else if cfg!(target_os = "macos") {
        Some((if cfg!(target_arch = "aarch64") { "rustgram-macos-apple-silicon-" } else { "rustgram-macos-intel-" }, ".dmg"))
    } else if cfg!(target_os = "linux") && cfg!(target_arch = "x86_64") {
        let appimage = std::env::var_os("APPIMAGE").is_some();
        Some(("rustgram-linux-x64-", if appimage { ".AppImage" } else { ".deb" }))
    } else {
        None
    }
}

fn release_from(raw: RawRelease, platform: Option<(&str, &str)>) -> Option<Release> {
    if raw.draft || raw.prerelease {
        return None;
    }
    let version = parse_version(&raw.tag_name)?;
    let asset = platform.and_then(|(prefix, suffix)| {
        let name = pick_asset(raw.assets.iter().map(|a| a.name.as_str()), prefix, suffix)?;
        let found = raw.assets.iter().find(|a| a.name == name)?;
        Some(Asset { name: found.name.clone(), url: found.browser_download_url.clone(), size: found.size })
    });
    let sums = raw.assets.iter().find(|a| SUMS.contains(&a.name.as_str())).map(|a| a.browser_download_url.clone());
    Some(Release {
        version: format!("{}.{}.{}", version.0, version.1, version.2),
        page: raw.html_url,
        notes: raw.body.unwrap_or_default(),
        asset,
        sums,
    })
}

/// The latest published release when it is newer than `current`.
pub async fn check(proxy: &ProxyConfig, current: &str) -> Result<Option<Release>, UiError> {
    check_for(proxy, current, platform()).await
}

/// As [`check`], for a running AppImage or Windows executable that `install_standalone` can replace.
pub async fn check_standalone(proxy: &ProxyConfig, current: &str) -> Result<Option<Release>, UiError> {
    check_for(proxy, current, Some(if cfg!(windows) { WINDOWS_EXE } else { APPIMAGE })).await
}

async fn check_for(proxy: &ProxyConfig, current: &str, platform: Option<(&str, &str)>) -> Result<Option<Release>, UiError> {
    let release = match ask_api(proxy, platform).await {
        Err(error) if matches!(error.code.as_str(), "UPDATE_LIMIT" | "UPDATE_FAILED") => {
            tokio::time::timeout(TIMEOUT, ask_downloads(proxy, platform)).await.ok().flatten().ok_or(error)?
        }
        answer => answer?,
    };
    Ok(release.filter(|r| is_newer(&r.version, current)))
}

/// The latest release told by its sums file. It has no notes.
async fn ask_downloads(proxy: &ProxyConfig, platform: Option<(&str, &str)>) -> Option<Option<Release>> {
    let sums = get_small(proxy, &format!("{RELEASES}/latest/download/{}", SUMS[0])).await.ok()?;
    let mut release = release_from_sums(&String::from_utf8_lossy(&sums), platform?)?;
    let asset = release.asset.as_mut()?;
    asset.size = open(proxy, &asset.url).await.ok()?.1?;
    Some(Some(release))
}

/// The release whose sums file names this system's installer. The addresses
/// carry the version, so a release published meanwhile does not mix in.
fn release_from_sums(sums: &str, (prefix, suffix): (&str, &str)) -> Option<Release> {
    let name = pick_asset(sums.lines().filter_map(|line| Some(line.split_whitespace().nth(1)?.trim_start_matches('*'))), prefix, suffix)?;
    let (major, minor, patch) = parse_version(name.strip_prefix(prefix)?.strip_suffix(suffix)?)?;
    let version = format!("{major}.{minor}.{patch}");
    let files = format!("{RELEASES}/download/v{version}");
    Some(Release {
        page: format!("{RELEASES}/tag/v{version}"),
        notes: String::new(),
        asset: Some(Asset { name: name.to_owned(), url: format!("{files}/{name}"), size: 0 }),
        sums: Some(format!("{files}/{}", SUMS[0])),
        version,
    })
}

async fn ask_api(proxy: &ProxyConfig, platform: Option<(&str, &str)>) -> Result<Option<Release>, UiError> {
    let body = tokio::time::timeout(TIMEOUT, get_small(proxy, LATEST))
        .await
        .map_err(|_| timed_out())??;
    let raw: RawRelease = serde_json::from_slice(&body).map_err(|e| UiError::new("UPDATE_FAILED", e.to_string()))?;
    Ok(release_from(raw, platform))
}

/// Downloads the release's installer into `dir`, reporting bytes so far,
/// and checks it against SHA256SUMS.txt. A file that does not match (or a
/// release without the sums) is removed and refused.
pub async fn download(
    proxy: &ProxyConfig,
    release: &Release,
    dir: &Path,
    progress: impl Fn(u64),
) -> Result<PathBuf, UiError> {
    let asset = release.asset.as_ref().ok_or_else(|| UiError::new("UPDATE_NO_ASSET", "no installer for this system"))?;
    let sums_url = release.sums.as_ref().ok_or_else(|| UiError::new("UPDATE_NO_SUMS", "the release has no SHA256SUMS.txt"))?;
    let sums = String::from_utf8_lossy(&get_small(proxy, sums_url).await?).into_owned();
    let expected = expected_sum(&sums, &asset.name)
        .ok_or_else(|| UiError::new("UPDATE_NO_SUMS", "no checksum for this file"))?;

    std::fs::create_dir_all(dir)?;
    // Only the file name of the asset, never a path from the server.
    let name = Path::new(&asset.name).file_name().ok_or_else(|| UiError::new("UPDATE_FAILED", "bad file name"))?;
    let path = dir.join(name);
    let partial = dir.join(format!("{}.part", name.to_string_lossy()));
    let result = async {
        let digest = get_to(proxy, &asset.url, &partial, &progress).await?;
        if !hex(&digest).eq_ignore_ascii_case(&expected) {
            return Err(UiError::new("UPDATE_CHECKSUM", "the downloaded file does not match its checksum"));
        }
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        std::fs::rename(&partial, &path)?;
        Ok(path.clone())
    }
    .await;
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

/// Puts `new` in the place of `target`. Windows does not overwrite a running
/// executable but lets it be renamed, so there it is first set aside as
/// `.old`, which [`remove_replaced`] deletes on the next start.
fn replace(new: &Path, target: &Path, set_aside: bool) -> std::io::Result<()> {
    if !set_aside {
        return std::fs::rename(new, target);
    }
    let old = target.with_extension("old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(target, &old)?;
    std::fs::rename(new, target).inspect_err(|_| {
        let _ = std::fs::rename(&old, target);
    })
}

/// Deletes the version that an update of `target` set aside.
pub fn remove_replaced(target: &Path) {
    let _ = std::fs::remove_file(target.with_extension("old"));
}

/// Downloads the release's standalone file and puts it in the place of `target`. The
/// running one keeps its open file; a failure leaves `target` as it was.
pub async fn install_standalone(
    proxy: &ProxyConfig,
    release: &Release,
    target: &Path,
    progress: impl Fn(u64),
) -> Result<(), UiError> {
    let folder = target.parent().ok_or_else(|| UiError::new("UPDATE_FAILED", "no folder"))?;
    // Beside the target, so that the final rename is atomic. An interrupted
    // download leaves only this folder, which the next one reuses.
    let staging = folder.join(".rustgram-update");
    let result = async {
        let new = download(proxy, release, &staging, progress).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(target).map_or(0o755, |meta| meta.permissions().mode());
            std::fs::set_permissions(&new, std::fs::Permissions::from_mode(mode | 0o100))?;
        }
        Ok(replace(&new, target, cfg!(windows))?)
    }
    .await;
    // Only ever removes the folder once it is empty.
    let _ = std::fs::remove_dir(&staging);
    result
}

/// The checksum of `name` in a `sha256sum` style file ("<hex>  <name>").
fn expected_sum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let sum = parts.next()?;
        let file = parts.next()?.trim_start_matches('*');
        (file == name && sum.len() == 64 && sum.chars().all(|c| c.is_ascii_hexdigit())).then(|| sum.to_owned())
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// ---- A small HTTPS GET -------------------------------------------------------

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// TCP to `host:443`, through the user's proxy when one is set.
async fn tcp(proxy: &ProxyConfig, host: &str) -> io::Result<TcpStream> {
    if proxy.active() && proxy.kind == "http" {
        return crate::proxy_http::connect(proxy, host, 443).await.map_err(|e| io::Error::other(format!("{e:?}")));
    }
    if proxy.active() && proxy.kind == "socks5" {
        let address = {
            let h = proxy.host.trim();
            if h.contains(':') && !h.starts_with('[') { format!("[{h}]:{}", proxy.port) } else { format!("{h}:{}", proxy.port) }
        };
        let stream = if proxy.username.is_empty() {
            tokio_socks::tcp::Socks5Stream::connect(address.as_str(), (host, 443)).await
        } else {
            tokio_socks::tcp::Socks5Stream::connect_with_password(
                address.as_str(),
                (host, 443),
                &proxy.username,
                &proxy.password,
            )
            .await
        };
        return stream.map(|s| s.into_inner()).map_err(io::Error::other);
    }
    TcpStream::connect((host, 443)).await
}

/// Splits "https://host/path" into (host, "/path").
fn split_url(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if host.is_empty() || host.contains(['@', ' ']) {
        return None;
    }
    Some((host.to_owned(), path.to_owned()))
}

/// Opens `url` and returns the stream positioned at the body of a 200
/// answer, following redirects, plus the body's length when known and
/// whether it is chunked.
async fn open(proxy: &ProxyConfig, url: &str) -> Result<(Box<dyn Stream>, Option<u64>, bool), UiError> {
    let mut url = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let (host, path) = split_url(&url).ok_or_else(|| UiError::new("UPDATE_FAILED", "not an https address"))?;
        let tcp = tcp(proxy, &host).await?;
        let name = ServerName::try_from(host.clone()).map_err(|e| UiError::new("UPDATE_FAILED", e.to_string()))?;
        let mut tls = TlsConnector::from(crate::proxy_ws::tls_config()).connect(name, tcp).await?;
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Rustgram/{}\r\nAccept: application/vnd.github+json, application/octet-stream, */*\r\nConnection: close\r\n\r\n",
            env!("CARGO_PKG_VERSION")
        );
        tls.write_all(request.as_bytes()).await?;
        let header = read_header(&mut tls).await?;
        let status = header
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .ok_or_else(|| UiError::new("UPDATE_FAILED", "not an HTTP answer"))?;
        let field = |name: &str| {
            header.lines().skip(1).find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
            })
        };
        match status {
            200 => {
                let length = field("content-length").and_then(|v| v.parse().ok());
                let chunked = field("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
                return Ok((Box::new(tls), length, chunked));
            }
            301 | 302 | 303 | 307 | 308 => {
                url = field("location").ok_or_else(|| UiError::new("UPDATE_FAILED", "redirect without a location"))?;
            }
            404 => return Err(UiError::new("UPDATE_NONE", "no published release")),
            code @ (403 | 429) => return Err(UiError::new("UPDATE_LIMIT", format!("GitHub answered HTTP {code}"))),
            code => return Err(UiError::new("UPDATE_FAILED", format!("GitHub answered HTTP {code}"))),
        }
    }
    Err(UiError::new("UPDATE_FAILED", "too many redirects"))
}

fn timed_out() -> UiError {
    UiError::new("UPDATE_TIMEOUT", "GitHub did not answer in time")
}

/// One read that gives up when the connection stalls.
async fn read_some(stream: &mut Box<dyn Stream>, buf: &mut [u8]) -> io::Result<usize> {
    tokio::time::timeout(TIMEOUT, stream.read(buf)).await.unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
}

async fn read_header(stream: &mut (impl AsyncRead + Unpin)) -> Result<String, UiError> {
    let mut header = Vec::with_capacity(1024);
    let mut byte = [0u8; 1];
    while !header.ends_with(b"\r\n\r\n") {
        if header.len() > 64 * 1024 || stream.read(&mut byte).await? == 0 {
            return Err(UiError::new("UPDATE_FAILED", "the answer ended early"));
        }
        header.push(byte[0]);
    }
    Ok(String::from_utf8_lossy(&header).into_owned())
}

/// Reads the body, de-chunked, handing each piece to `sink`.
async fn read_body(
    mut stream: Box<dyn Stream>,
    length: Option<u64>,
    chunked: bool,
    mut sink: impl FnMut(&[u8]) -> Result<(), UiError>,
) -> Result<(), UiError> {
    let mut buf = vec![0u8; 64 * 1024];
    if chunked {
        loop {
            let mut line = Vec::new();
            let mut byte = [0u8; 1];
            while !line.ends_with(b"\r\n") {
                if stream.read(&mut byte).await? == 0 {
                    return Err(UiError::new("UPDATE_FAILED", "the answer ended early"));
                }
                line.push(byte[0]);
            }
            let size_text = String::from_utf8_lossy(&line);
            let size = u64::from_str_radix(size_text.trim().split(';').next().unwrap_or(""), 16)
                .map_err(|_| UiError::new("UPDATE_FAILED", "bad chunk"))?;
            if size == 0 {
                return Ok(());
            }
            let mut left = size;
            while left > 0 {
                let want = left.min(buf.len() as u64) as usize;
                let n = read_some(&mut stream, &mut buf[..want]).await?;
                if n == 0 {
                    return Err(UiError::new("UPDATE_FAILED", "the answer ended early"));
                }
                sink(&buf[..n])?;
                left -= n as u64;
            }
            let mut crlf = [0u8; 2];
            stream.read_exact(&mut crlf).await?;
        }
    }
    let mut got = 0u64;
    loop {
        let n = match read_some(&mut stream, &mut buf).await {
            Ok(n) => n,
            // Servers often close TLS without a close_notify after the body.
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof && length.is_none_or(|l| got >= l) => 0,
            Err(e) => return Err(e.into()),
        };
        if n == 0 {
            break;
        }
        sink(&buf[..n])?;
        got += n as u64;
        if length.is_some_and(|l| got >= l) {
            break;
        }
    }
    if length.is_some_and(|l| got < l) {
        return Err(UiError::new("UPDATE_FAILED", "the download ended early"));
    }
    Ok(())
}

/// A small answer (JSON, the sums file) in memory.
pub(crate) async fn get_small(proxy: &ProxyConfig, url: &str) -> Result<Vec<u8>, UiError> {
    let (stream, length, chunked) = open(proxy, url).await?;
    let mut body = Vec::new();
    read_body(stream, length, chunked, |piece| {
        if body.len() + piece.len() > MAX_SMALL {
            return Err(UiError::new("UPDATE_FAILED", "the answer is too large"));
        }
        body.extend_from_slice(piece);
        Ok(())
    })
    .await?;
    Ok(body)
}

/// A file to disk; returns its SHA-256.
async fn get_to(proxy: &ProxyConfig, url: &str, path: &Path, progress: &impl Fn(u64)) -> Result<Vec<u8>, UiError> {
    use std::io::Write;
    let (stream, length, chunked) = tokio::time::timeout(TIMEOUT, open(proxy, url)).await.map_err(|_| timed_out())??;
    let mut file = std::fs::File::create(path)?;
    let mut hasher = ring::digest::Context::new(&ring::digest::SHA256);
    let mut total = 0u64;
    read_body(stream, length, chunked, |piece| {
        file.write_all(piece)?;
        hasher.update(piece);
        total += piece.len() as u64;
        progress(total);
        Ok(())
    })
    .await?;
    file.sync_all()?;
    Ok(hasher.finish().as_ref().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(is_newer("v0.3.1", "0.3.0"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("v0.3.0", "0.3.0"));
        assert!(!is_newer("0.2.9", "0.3.0"));
        assert!(!is_newer("0.4.0-beta", "0.3.0"));
        assert_eq!(parse_version("v1.2"), Some((1, 2, 0)));
    }

    #[test]
    fn picks_the_installer_and_sums() {
        let raw = RawRelease {
            tag_name: "v0.3.1".into(),
            html_url: "https://github.com/x/releases/tag/v0.3.1".into(),
            body: Some("### Novidades".into()),
            draft: false,
            prerelease: false,
            assets: vec![
                RawAsset { name: "Rustgram-0.3.1-x86_64.AppImage".into(), browser_download_url: "https://a/appimage".into(), size: 4 },
                RawAsset { name: "rustgram-windows-x86-0.3.1-setup.exe".into(), browser_download_url: "https://a/x86".into(), size: 1 },
                RawAsset { name: "rustgram-windows-x64-0.3.1-setup.exe".into(), browser_download_url: "https://a/x64".into(), size: 2 },
                RawAsset { name: "SHA256SUMS.txt".into(), browser_download_url: "https://a/sums".into(), size: 3 },
            ],
        };
        let release = release_from(raw.clone(), Some(APPIMAGE)).unwrap();
        assert_eq!((release.asset.unwrap().url.as_str(), release.notes.as_str()), ("https://a/appimage", "### Novidades"));
        let release = release_from(raw, Some(("rustgram-windows-x64-", "-setup.exe"))).unwrap();
        assert_eq!(release.version, "0.3.1");
        assert_eq!(release.asset.unwrap().url, "https://a/x64");
        assert_eq!(release.sums.as_deref(), Some("https://a/sums"));
    }

    #[test]
    fn a_running_executable_is_set_aside_and_comes_back_on_failure() {
        let dir = std::env::temp_dir().join(format!("rustgram-replace-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (new, target) = (dir.join("new"), dir.join("Rustgram.exe"));
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        std::fs::write(&target, "1").unwrap();
        assert!(replace(&new, &target, true).is_err());
        assert_eq!(read(&target), "1");
        for version in ["2", "3"] {
            std::fs::write(&new, version).unwrap();
            replace(&new, &target, true).unwrap();
            assert_eq!(read(&target), version);
        }
        assert_eq!(read(&dir.join("Rustgram.old")), "2");
        remove_replaced(&target);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn prereleases_are_not_offered() {
        let raw = RawRelease { tag_name: "v9.0.0".into(), html_url: String::new(), body: None, draft: false, prerelease: true, assets: vec![] };
        assert_eq!(release_from(raw, None), None);
    }

    #[test]
    fn sums_file() {
        let sums = format!("{}  rustgram-a.exe\n{} *rustgram-b.dmg\n", "a".repeat(64), "B".repeat(64));
        assert_eq!(expected_sum(&sums, "rustgram-a.exe"), Some("a".repeat(64)));
        assert_eq!(expected_sum(&sums, "rustgram-b.dmg"), Some("B".repeat(64)));
        assert_eq!(expected_sum(&sums, "other"), None);
    }

    #[test]
    fn the_sums_file_tells_the_release() {
        let sums = format!("{0}  Rustgram-0.9.7-x86_64.AppImage\n{0} *Rustgram-0.9.7-windows-x64.exe\n{0}  LICENSES.txt\n", "a".repeat(64));
        for (platform, name) in [(APPIMAGE, "Rustgram-0.9.7-x86_64.AppImage"), (WINDOWS_EXE, "Rustgram-0.9.7-windows-x64.exe")] {
            let release = release_from_sums(&sums, platform).unwrap();
            assert_eq!((release.version.as_str(), release.asset.unwrap().url), ("0.9.7", format!("{RELEASES}/download/v0.9.7/{name}")));
        }
        assert_eq!(release_from_sums(&sums, ("rustgram-windows-x64-", "-setup.exe")), None);
        assert_eq!(release_from_sums(&sums.replace("0.9.7", "../1"), APPIMAGE), None);
    }

    #[test]
    fn urls() {
        assert_eq!(split_url("https://api.github.com/repos/a"), Some(("api.github.com".into(), "/repos/a".into())));
        assert_eq!(split_url("http://x/y"), None);
        assert_eq!(split_url("https://user@x/y"), None);
    }

    /// Replaces a stand-in with the published AppImage (needs the network).
    #[tokio::test]
    #[ignore]
    async fn installs_the_published_file() {
        let proxy = ProxyConfig::default();
        let mut release = check_standalone(&proxy, "0.0.1").await.unwrap().expect("a release");
        let dir = std::env::temp_dir().join(format!("rustgram-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("Rustgram.AppImage");
        std::fs::write(&target, "old").unwrap();
        let entries = || std::fs::read_dir(&dir).unwrap().count();

        // A checksum of another file: refused, and nothing changes.
        let asset = release.asset.clone().unwrap();
        release.asset.as_mut().unwrap().url = release.sums.clone().unwrap();
        let error = install_standalone(&proxy, &release, &target, |_| ()).await.unwrap_err();
        assert_eq!(error.code, "UPDATE_CHECKSUM");
        assert_eq!((std::fs::read(&target).unwrap().as_slice(), entries()), (&b"old"[..], 1));

        release.asset = Some(asset.clone());
        let last = std::cell::Cell::new(0);
        install_standalone(&proxy, &release, &target, |bytes| last.set(bytes)).await.unwrap();
        remove_replaced(&target);
        assert_eq!((last.get(), std::fs::metadata(&target).unwrap().len(), entries()), (asset.size, asset.size, 1));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_ne!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o100, 0);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Both ways to ask GitHub name the same files (needs the network).
    #[tokio::test]
    #[ignore]
    async fn finds_the_release_without_the_api() {
        let proxy = ProxyConfig::default();
        for platform in [APPIMAGE, WINDOWS_EXE] {
            let found = ask_downloads(&proxy, Some(platform)).await.flatten().expect("a release");
            assert!(found.asset.as_ref().unwrap().size > 1_000_000, "{found:?}");
            match ask_api(&proxy, Some(platform)).await {
                Ok(api) => assert_eq!(found, Release { notes: String::new(), ..api.unwrap() }),
                Err(error) => assert_eq!(error.code, "UPDATE_LIMIT"),
            }
        }
    }

    /// Asks GitHub for real (needs the network).
    #[tokio::test]
    #[ignore]
    async fn asks_github() {
        let result = check(&ProxyConfig::default(), "0.0.1").await;
        assert!(result.is_ok(), "{result:?}");
    }

    /// Downloads this system's installer of the latest release through the
    /// redirects and checks its size (needs the network).
    #[tokio::test]
    #[ignore]
    async fn downloads_an_asset() {
        let release = check(&ProxyConfig::default(), "0.0.1").await.unwrap().expect("a release");
        let asset = release.asset.expect("an installer for this system");
        let path = std::env::temp_dir().join("rustgram-update-test.bin");
        let digest = get_to(&ProxyConfig::default(), &asset.url, &path, &|_| {}).await.unwrap();
        let size = std::fs::metadata(&path).unwrap().len();
        let _ = std::fs::remove_file(&path);
        assert_eq!(size, asset.size);
        assert_eq!(digest.len(), 32);
    }
}
