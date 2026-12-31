use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use semi_core::browser::{BrowserError, arguments, find_browsers, profile};
use semi_core::engine::{Engine, Event, Table};
use semi_core::store::State;
use semi_testserver::{Script, TestServer, TlsOptions};

#[test]
fn arguments_are_exact() {
    assert_eq!(
        arguments("127.0.0.1:8080".parse().unwrap(), Path::new("/p"), "HASH="),
        [
            "--user-data-dir=/p",
            "--proxy-server=http://127.0.0.1:8080",
            "--proxy-bypass-list=<-loopback>",
            "--ignore-certificate-errors-spki-list=HASH=",
            "--test-type",
            "--disable-quic",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--disable-features=msImplicitSignin,msForceBrowserSignIn,msSmartScreenProtection",
        ]
    );
}

#[test]
fn a_proxy_that_listens_everywhere_is_reached_on_this_computer() {
    let list = arguments("0.0.0.0:81".parse().unwrap(), Path::new("/p"), "");
    assert_eq!(list[1], "--proxy-server=http://127.0.0.1:81");
    let list = arguments("[::]:81".parse().unwrap(), Path::new("/p"), "");
    assert_eq!(list[1], "--proxy-server=http://[::1]:81");
}

#[test]
fn it_needs_a_proxy_and_a_program() {
    let folder = tempfile::tempdir().unwrap();
    let engine = Engine::start(folder.path(), Arc::new(|| {})).unwrap();
    assert_eq!(engine.open_browser(None), Err(BrowserError::NotListening));
    engine.listen(vec!["127.0.0.1:0".parse().unwrap()]);
    while !engine.poll().iter().any(|event| matches!(event, Event::Listening(_))) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let missing = folder.path().join("missing");
    assert!(matches!(engine.open_browser(Some(&missing)), Err(BrowserError::Start(_))));
}

/// The real thing: every browser of this computer visits a site whose certificate it would not trust by itself.
#[test]
fn a_real_browser_goes_through_the_proxy() {
    let browsers = find_browsers();
    if browsers.is_empty() {
        assert!(std::env::var_os("CI").is_none(), "there should be a browser");
        eprintln!("There is no browser here, so nothing was tried");
        return;
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let page = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 27\r\n\r\n<p id=it>through the proxy\n";
    let server = runtime.block_on(TestServer::tls(Script::Reply(page.to_vec()), TlsOptions::default()));
    for browser in browsers {
        eprintln!("{} at {}", browser.name, browser.path.display());
        let folder = tempfile::tempdir().unwrap();
        let engine = Engine::start(folder.path(), Arc::new(|| {})).unwrap();
        engine.listen(vec!["127.0.0.1:0".parse().unwrap()]);
        let proxy = loop {
            let found = engine.poll().into_iter().find_map(|event| match event {
                Event::Listening(results) => Some(results[0].bound.clone().unwrap()),
                _ => None,
            });
            if let Some(proxy) = found {
                break proxy;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let output = std::process::Command::new(&browser.path)
            .args(arguments(proxy, &folder.path().join("profile"), &engine.spki_hash()))
            .args(["--headless=new", "--disable-gpu", "--timeout=20000", "--dump-dom"])
            .arg(format!("https://localhost:{}/visited", server.port()))
            .stderr(Stdio::null())
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&output.stdout);
        assert!(shown.contains("through the proxy"), "{} shows: {shown}", browser.name);
        std::thread::sleep(Duration::from_millis(200));
        let row = engine.page(Table::History, 0, 1000).into_iter().find(|row| row.target == "/visited").expect("a row");
        assert_eq!((row.tls, row.host.as_str(), row.status, row.state), (true, "localhost", Some(200), State::Done));
    }
}

/// A browser that is open keeps the proxy with which it was started, whatever it is told later.
#[test]
fn every_port_has_a_profile_of_its_own() {
    let folder = Path::new("/data");
    let one = profile(folder, "127.0.0.1:8080".parse().unwrap());
    assert_eq!(one, folder.join("browser").join("8080"));
    assert_ne!(one, profile(folder, "127.0.0.1:8081".parse().unwrap()));
}
