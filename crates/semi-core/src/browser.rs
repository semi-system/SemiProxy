//! Opens a browser that is on this computer already, with a profile of its own that only knows the proxy.

use std::ffi::OsString;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browser {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserError {
    NoneFound,
    /// Without a proxy that listens it could not show anything.
    NotListening,
    Start(String),
}

impl fmt::Display for BrowserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BrowserError::NoneFound => write!(f, "No browser was found. Choose Chrome, Edge, Chromium or Brave in the settings"),
            BrowserError::NotListening => write!(f, "The proxy is not listening. Change its port in the settings"),
            BrowserError::Start(reason) => write!(f, "The browser did not start: {reason}"),
        }
    }
}

impl std::error::Error for BrowserError {}

/// Those that understand our arguments, the most usual first.
pub fn find_browsers() -> Vec<Browser> {
    #[cfg(windows)]
    let known = [
        ("Chrome", r"Google\Chrome\Application\chrome.exe"),
        ("Edge", r"Microsoft\Edge\Application\msedge.exe"),
        ("Chromium", r"Chromium\Application\chrome.exe"),
        ("Brave", r"BraveSoftware\Brave-Browser\Application\brave.exe"),
    ];
    #[cfg(windows)]
    let folders: Vec<PathBuf> =
        ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
    #[cfg(not(windows))]
    let known = [
        ("Chrome", "google-chrome-stable"),
        ("Chrome", "google-chrome"),
        ("Edge", "microsoft-edge-stable"),
        ("Edge", "microsoft-edge"),
        ("Chromium", "chromium"),
        ("Chromium", "chromium-browser"),
        ("Brave", "brave-browser"),
    ];
    #[cfg(not(windows))]
    let folders: Vec<PathBuf> = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect()).unwrap_or_default();

    let mut found: Vec<Browser> = Vec::new();
    for (name, program) in known {
        let path = folders.iter().map(|folder| folder.join(program)).find(|path| path.is_file());
        if let Some(path) = path.filter(|_| !found.iter().any(|browser| browser.name == name)) {
            found.push(Browser { name: name.into(), path });
        }
    }
    found
}

/// Where the browser for this proxy keeps its things. One that is open already does not change its proxy, so every port needs its own.
pub fn profile(folder: &Path, proxy: SocketAddr) -> PathBuf {
    folder.join("browser").join(proxy.port().to_string())
}

pub fn arguments(proxy: SocketAddr, profile: &Path, spki: &str) -> Vec<OsString> {
    let ip = match proxy.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        ip => ip,
    };
    let mut user_data = OsString::from("--user-data-dir=");
    user_data.push(profile);
    let mut list = vec![
        user_data,
        format!("--proxy-server=http://{}", SocketAddr::new(ip, proxy.port())).into(),
        // Sites on this computer would go around the proxy otherwise.
        "--proxy-bypass-list=<-loopback>".into(),
        // It accepts our authority, although it is not installed anywhere.
        format!("--ignore-certificate-errors-spki-list={spki}").into(),
        // Without it a bar warns of the line above in every window.
        "--test-type".into(),
        "--disable-quic".into(),
    ];
    // Nothing that the user has not asked for should fill the history.
    let quiet =
        ["--no-first-run", "--no-default-browser-check", "--disable-background-networking", "--disable-component-update", "--disable-sync"];
    list.extend(quiet.map(OsString::from));
    // Edge would sign in with the account of Windows by itself, and what proves who the user is would be in the project. It would also
    // tell Microsoft every address that is visited, which are often those of somebody else's site that is not public yet.
    list.push("--disable-features=msImplicitSignin,msForceBrowserSignIn,msSmartScreenProtection".into());
    list
}

pub(crate) fn start(program: &Path, arguments: Vec<OsString>, profile: &Path) -> Result<(), BrowserError> {
    let failed = |error: std::io::Error| BrowserError::Start(error.to_string());
    let mut folder = std::fs::DirBuilder::new();
    folder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
    folder.create(profile).map_err(failed)?;
    let mut child =
        Command::new(program).args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(failed)?;
    // Somebody has to be there when it ends, or it would stay as a zombie.
    std::thread::spawn(move || child.wait());
    Ok(())
}
