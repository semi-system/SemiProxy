//! What a client says first when it begins TLS. It is looked at before anything is answered.

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Hello {
    /// More has to come first.
    Unfinished,
    /// Whether it would speak HTTP/2.
    Known { http2: bool },
    /// Whoever speaks TLS has to make sense of it.
    Strange,
}

/// Larger ones are not sent by anybody.
const LARGEST: usize = 128 * 1024;
const ALPN: u16 = 16;

pub(crate) fn read(bytes: &[u8]) -> Hello {
    match message(bytes) {
        Ok(Some(message)) => protocols(&message).map_or(Hello::Strange, |http2| Hello::Known { http2 }),
        Ok(None) if bytes.len() < LARGEST => Hello::Unfinished,
        _ => Hello::Strange,
    }
}

/// The first message of the handshake, taken out of its records.
fn message(mut bytes: &[u8]) -> Result<Option<Vec<u8>>, ()> {
    let mut message = Vec::new();
    loop {
        if let Some(&[kind, a, b, c]) = message.first_chunk::<4>() {
            if kind != 1 {
                return Err(());
            }
            let length = usize::from(a) << 16 | usize::from(b) << 8 | usize::from(c);
            if message.len() >= 4 + length {
                return Ok(Some(message[4..4 + length].to_vec()));
            }
        }
        let Some((&[kind, _, _, high, low], rest)) = bytes.split_first_chunk::<5>() else { return Ok(None) };
        if kind != 22 {
            return Err(());
        }
        let length = usize::from(high) << 8 | usize::from(low);
        let Some((part, rest)) = rest.split_at_checked(length) else { return Ok(None) };
        message.extend_from_slice(part);
        bytes = rest;
    }
}

/// `None` if it cannot be read.
fn protocols(message: &[u8]) -> Option<bool> {
    let rest = message.get(34..)?; // After the version and the random bytes.
    let (_, rest) = short(rest)?;
    let (_, rest) = long(rest)?;
    let (_, rest) = short(rest)?;
    if rest.is_empty() {
        return Some(false); // As it was before there were extensions.
    }
    let (mut extensions, _) = long(rest)?;
    while !extensions.is_empty() {
        let (&kind, rest) = extensions.split_first_chunk::<2>()?;
        let (value, rest) = long(rest)?;
        if u16::from_be_bytes(kind) == ALPN {
            let (mut names, _) = long(value)?;
            while !names.is_empty() {
                let (name, rest) = short(names)?;
                if name == b"h2" {
                    return Some(true);
                }
                names = rest;
            }
        }
        extensions = rest;
    }
    Some(false)
}

/// Something with its length in one byte before it, and what comes after it.
fn short(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (&length, rest) = bytes.split_first()?;
    rest.split_at_checked(usize::from(length))
}

/// The same with two bytes.
fn long(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (&length, rest) = bytes.split_first_chunk::<2>()?;
    rest.split_at_checked(usize::from(u16::from_be_bytes(length)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello(extensions: &[u8]) -> Vec<u8> {
        let mut message = vec![3, 3];
        message.extend([7; 32]);
        message.extend([0, 0, 2, 0x13, 1, 1, 0]); // No session, one cipher, no compression.
        message.extend(u16::try_from(extensions.len()).unwrap().to_be_bytes());
        message.extend(extensions);
        let length = u32::try_from(message.len()).unwrap().to_be_bytes();
        [&[1, length[1], length[2], length[3]], message.as_slice()].concat()
    }

    fn record(part: &[u8]) -> Vec<u8> {
        [&[22, 3, 1][..], &u16::try_from(part.len()).unwrap().to_be_bytes(), part].concat()
    }

    const HTTP2: &[u8] = b"\x00\x05\x00\x01\x00\x00\x10\x00\x0e\x00\x0c\x02h2\x08http/1.1";
    const HTTP1: &[u8] = b"\x00\x10\x00\x0b\x00\x09\x08http/1.1";

    #[test]
    fn it_tells_who_speaks_http2() {
        assert_eq!(read(&record(&hello(HTTP2))), Hello::Known { http2: true });
        assert_eq!(read(&record(&hello(HTTP1))), Hello::Known { http2: false });
        assert_eq!(read(&record(&hello(b""))), Hello::Known { http2: false });
    }

    #[test]
    fn it_waits_for_all_of_it() {
        let whole = hello(HTTP2);
        let (first, second) = whole.split_at(30);
        let both = [record(first), record(second)].concat();
        for size in 0..both.len() {
            assert_eq!(read(&both[..size]), Hello::Unfinished, "{size}");
        }
        assert_eq!(read(&both), Hello::Known { http2: true });
    }

    #[test]
    fn nonsense_is_not_understood() {
        assert_eq!(read(b"GET / HTTP/1.1\r\n\r\n"), Hello::Strange);
        assert_eq!(read(&record(&[2, 0, 0, 0])), Hello::Strange);
        let mut short = hello(HTTP2);
        let last = short.len() - 12;
        short[last] = 200; // A name that is longer than everything.
        assert_eq!(read(&record(&short)), Hello::Strange);
    }
}
