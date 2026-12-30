use std::time::{Duration, Instant};
use semi_core::scope::Scope;
use semi_core::sender::{SendOptions, Target, send};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[tokio::test]
async fn slow_upload() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let size = 40_000_000usize;
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut got = 0;
        let mut part = vec![0; 1 << 20];
        while got < size { got += stream.read(&mut part).await.unwrap(); tokio::time::sleep(Duration::from_millis(100)).await; }
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await.unwrap();
    });
    let request = [format!("POST / HTTP/1.1\r\nHost: x\r\nContent-Length: {size}\r\n\r\n").into_bytes(), vec![b'a'; size]].concat();
    let options = SendOptions { timeout: Duration::from_secs(1), ..SendOptions::default() };
    let begun = Instant::now();
    let sent = send(&Target { host: "127.0.0.1".into(), port, tls: false, sni: None }, &request, &options, &Scope::default()).await;
    println!("{:?} after {:?}", sent.map(|sent| String::from_utf8_lossy(&sent.head).into_owned()), begun.elapsed());
}
