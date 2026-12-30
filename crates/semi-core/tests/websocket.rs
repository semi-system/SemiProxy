//! Reading along with WebSockets.

mod common;

use std::io::Write;

use common::{Setup, read};
use flate2::write::DeflateEncoder;
use flate2::{Compression, FlushCompress, Status};
use semi_core::store::State;
use semi_core::websocket::{FrameKind, LARGEST, Reader, WsMessage};
use semi_testserver::{Script, TestServer};
use tokio::io::AsyncWriteExt;

const FIN: u8 = 0x80;
const PACKED: u8 = 0x40;

fn frame(first: u8, data: &[u8], mask: Option<[u8; 4]>) -> Vec<u8> {
    let masked = if mask.is_some() { 0x80 } else { 0 };
    let mut out = vec![first];
    match data.len() {
        length @ 0..=125 => out.push(masked | u8::try_from(length).unwrap()),
        length @ 126..=65535 => {
            out.push(masked | 126);
            out.extend(u16::try_from(length).unwrap().to_be_bytes());
        }
        length => {
            out.push(masked | 127);
            out.extend((length as u64).to_be_bytes());
        }
    }
    out.extend(mask.into_iter().flatten());
    let mask = mask.unwrap_or_default();
    out.extend(data.iter().enumerate().map(|(at, byte)| byte ^ mask[at % 4]));
    out
}

fn message(kind: FrameKind, data: &[u8]) -> WsMessage {
    WsMessage { kind, data: data.to_vec(), length: data.len() as u64 }
}

#[test]
fn frames_become_messages_however_they_arrive() {
    let large = vec![b'x'; 70_000];
    let bytes = [
        frame(FIN | 1, b"hello", Some([1, 2, 3, 4])),
        frame(2, b"one", None),
        frame(FIN | 9, b"ping", None), // It may come between the parts of another one.
        frame(FIN, b"two", Some([9, 9, 9, 9])),
        frame(FIN | 1, b"", None),
        frame(FIN | 2, &large, Some([5, 6, 7, 8])),
        frame(FIN | 8, b"\x03\xe8bye", None),
    ]
    .concat();
    let expected = [
        message(FrameKind::Text, b"hello"),
        message(FrameKind::Ping, b"ping"),
        message(FrameKind::Binary, b"onetwo"),
        message(FrameKind::Text, b""),
        message(FrameKind::Binary, &large),
        message(FrameKind::Close, b"\x03\xe8bye"),
    ];
    for size in [1, 2, 3, 1000, bytes.len()] {
        let mut reader = Reader::new(None);
        let found: Vec<_> = bytes.chunks(size).flat_map(|part| reader.feed(part)).collect();
        assert!(found == expected, "{size}: {}", found.len());
    }
}

/// As a browser does it: one stream for everything, whose end is left away after every message.
fn packed(texts: &[&[u8]]) -> Vec<Vec<u8>> {
    let mut stream = flate2::Compress::new(Compression::default(), false);
    let pack = |text: &&[u8]| {
        let mut out = Vec::with_capacity(text.len() + 100);
        assert_eq!(stream.compress_vec(text, &mut out, FlushCompress::Sync).unwrap(), Status::Ok);
        assert!(out.ends_with(&[0, 0, 0xff, 0xff]));
        out.truncate(out.len() - 4);
        out
    };
    texts.iter().map(pack).collect()
}

#[test]
fn compressed_messages_are_opened() {
    let long = b"abc ".repeat(50_000);
    let texts: [&[u8]; 4] = [b"the same words", b"the same words", b"", &long];
    let parts = packed(&texts);
    assert!(parts[1].len() < 10, "the second one needs the first one");
    let mut reader = Reader::new(Some(false));
    for (part, text) in parts.iter().zip(texts) {
        let (first, second) = part.split_at(part.len() / 2);
        let bytes = [frame(PACKED | 1, first, None), frame(FIN, second, None)].concat();
        assert!(reader.feed(&bytes) == [message(FrameKind::Text, text)]);
    }
    // One that is not compressed can still come.
    assert_eq!(reader.feed(&frame(FIN | 1, b"plain", None)), [message(FrameKind::Text, b"plain")]);

    let mut alone = Reader::new(Some(true));
    for _ in 0..2 {
        assert_eq!(alone.feed(&frame(FIN | PACKED | 1, &parts[0], None)), [message(FrameKind::Text, texts[0])]);
    }
}

#[test]
fn a_small_message_can_be_very_large() {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    for _ in 0..64 {
        encoder.write_all(&vec![0; 1 << 20]).unwrap();
    }
    encoder.flush().unwrap();
    let packed = encoder.get_ref().clone();
    let found = Reader::new(Some(true)).feed(&frame(FIN | PACKED | 2, &packed[..packed.len() - 4], None));
    assert_eq!((found[0].data.len(), found[0].length), (LARGEST, 64 << 20));
}

#[test]
fn nonsense_ends_the_reading() {
    for bytes in [frame(FIN | 3, b"x", None), frame(FIN | PACKED | 1, b"x", None), frame(FIN, b"x", None), frame(0x20 | 1, b"x", None)] {
        let mut reader = Reader::new(None);
        assert_eq!(reader.feed(&bytes), []);
        assert_eq!(reader.feed(&frame(FIN | 1, b"later", None)), []);
    }
}

#[tokio::test]
async fn the_proxy_keeps_what_was_said() {
    let setup = Setup::new().await;
    let switch = b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n";
    let server = TestServer::plain(Script::Upgrade(switch.to_vec())).await;
    let mut client = setup.client().await;
    let request = format!("GET http://{}/chat HTTP/1.1\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n", server.addr());
    client.write_all(request.as_bytes()).await.unwrap();
    assert_eq!(read(&mut client, switch.len()).await, switch);
    // The server sends everything back.
    for text in ["first", "second"] {
        let bytes = frame(FIN | 1, text.as_bytes(), Some([1, 2, 3, 4]));
        client.write_all(&bytes).await.unwrap();
        assert_eq!(read(&mut client, bytes.len()).await, bytes);
    }
    client.shutdown().await.unwrap();
    setup.row_when(1, State::Done).await;
    let said = setup.store.read(|connection| {
        let mut statement = connection.prepare("SELECT exchange, outgoing, kind, data FROM ws_message ORDER BY id")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
        Ok(rows.collect::<Result<Vec<(i64, bool, u8, Vec<u8>)>, _>>()?)
    });
    let expected = [(true, "first"), (false, "first"), (true, "second"), (false, "second")];
    assert_eq!(said.unwrap(), expected.map(|(outgoing, text)| (1, outgoing, 1, text.as_bytes().to_vec())));
}
