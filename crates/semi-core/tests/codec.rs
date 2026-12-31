use semi_core::codec::{Codec, decode, encode, guess, hash_names, hashes};

#[test]
fn there_and_back() {
    let all: Vec<u8> = (0..=255).collect();
    for codec in [Codec::Url, Codec::UrlAll, Codec::Html, Codec::Base64, Codec::Hex, Codec::Gzip] {
        assert_eq!(decode(codec, &encode(codec, &all)).unwrap(), all, "{codec:?}");
        assert_eq!(encode(codec, b"").is_empty(), codec != Codec::Gzip, "{codec:?}");
    }
}

#[test]
fn they_look_as_expected() {
    assert_eq!(encode(Codec::Url, "a b&c=/é~".as_bytes()), b"a%20b%26c%3d%2f%c3%a9~");
    assert_eq!(encode(Codec::UrlAll, b"a b"), b"%61%20%62");
    assert_eq!(encode(Codec::Html, b"<a href=\"x\">'&'</a>"), b"&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;");
    assert_eq!(encode(Codec::Base64, b"any carnal pleas"), b"YW55IGNhcm5hbCBwbGVhcw==");
    assert_eq!(encode(Codec::Hex, b"\x00\xffA"), b"00ff41");
}

#[test]
fn decoding_forgives_what_people_paste() {
    assert_eq!(decode(Codec::Url, b"a+b%20c%zz%4").unwrap(), b"a b c%zz%4");
    for text in [&b"YW55"[..], b"YW55\r\n", b" YW\n55 "] {
        assert_eq!(decode(Codec::Base64, text).unwrap(), b"any");
    }
    // Without the padding, and in the alphabet of URLs.
    assert_eq!(decode(Codec::Base64, b"_-8").unwrap(), b"\xff\xef");
    assert_eq!(decode(Codec::Hex, b"0x00 FF:41").unwrap(), b"\x00\xffA");
    assert_eq!(decode(Codec::Html, "&lt;&#65;&#x42;&eacute;&nbsp;&unknown;&".as_bytes()).unwrap(), "<ABé\u{a0}&unknown;&".as_bytes());
}

#[test]
fn what_cannot_be_decoded_says_why() {
    assert_eq!(decode(Codec::Base64, b"YW*5").unwrap_err(), "This is not Base64: character 3 is '*'");
    assert_eq!(decode(Codec::Hex, b"0g").unwrap_err(), "This is not hex: character 2 is 'g'");
    assert_eq!(decode(Codec::Hex, b"000").unwrap_err(), "This is not hex: one digit is missing");
    assert!(decode(Codec::Gzip, b"plain").is_err());
}

#[test]
fn hashes_are_right() {
    let expected = [
        ("MD5", "900150983cd24fb0d6963f7d28e17f72"),
        ("SHA-1", "a9993e364706816aba3e25717850c26c9cd0d89d"),
        ("SHA-256", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
    ];
    for (name, value) in expected {
        assert_eq!(hashes(name, b"abc").as_deref(), Some(value));
    }
    assert!(hash_names().contains(&"SHA-512") && hash_names().iter().all(|name| hashes(name, b"").is_some()));
    assert_eq!(hashes("nothing", b"abc"), None);
}

#[test]
fn it_guesses_how_something_was_written() {
    let gzip = encode(Codec::Gzip, b"packed");
    for (text, codec, decoded) in [
        (&b"a%20b"[..], Codec::Url, &b"a b"[..]),
        (b"&lt;b&gt;", Codec::Html, b"<b>"),
        (b"68656c6c6f", Codec::Hex, b"hello"),
        (b"eyJhIjoxfQ==", Codec::Base64, b"{\"a\":1}"),
        (&gzip, Codec::Gzip, b"packed"),
        (&encode(Codec::Base64, &gzip), Codec::Base64, &gzip),
    ] {
        assert_eq!(guess(text), Some((codec, decoded.to_vec())), "{}", String::from_utf8_lossy(text));
    }
    for plain in ["", "username", "hello world", "a & b", "100%", "12345678", "abcd"] {
        assert_eq!(guess(plain.as_bytes()), None, "{plain}");
    }
}
