use std::ops::Range;

/// More than any server accepts. It keeps an endless line from filling the memory.
pub const MAX_HEAD: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadError {
    TooLarge,
    BadStartLine,
}

/// The start line and the headers, up to and including the empty line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    raw: Vec<u8>,
    start: Range<usize>,
    fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    /// With its line end and the lines that continue it.
    lines: Range<usize>,
    name: Range<usize>,
    value: Range<usize>,
}

/// Reads the head at the start of `buf`, or tells with `None` that more has to arrive first.
pub fn parse_head(buf: &[u8]) -> Result<Option<Head>, HeadError> {
    let mut start = 0..0;
    let mut fields: Vec<Field> = Vec::new();
    let mut continues = false;
    let mut from = 0;
    while let Some(length) = buf[from..].iter().position(|&b| b == b'\n') {
        let next = from + length + 1;
        if next > MAX_HEAD {
            return Err(HeadError::TooLarge);
        }
        let end = if length > 0 && buf[next - 2] == b'\r' { next - 2 } else { next - 1 };
        if from == 0 {
            start = 0..end;
        } else if end == from {
            let head = Head { raw: buf[..next].to_vec(), start, fields };
            return if head.request().is_some() || head.status().is_some() { Ok(Some(head)) } else { Err(HeadError::BadStartLine) };
        } else if matches!(buf[from], b' ' | b'\t') {
            if let Some(field) = fields.last_mut().filter(|_| continues) {
                field.lines.end = next;
                field.value = trim(buf, field.value.start..end);
            }
        } else if let Some(colon) = buf[from..end].iter().position(|&b| b == b':') {
            let name = trim(buf, from..from + colon);
            fields.push(Field { lines: from..next, name, value: trim(buf, from + colon + 1..end) });
            continues = true;
        } else {
            // Not a header, but it was sent, so it stays in `raw`.
            continues = false;
        }
        from = next;
    }
    if buf.len() > MAX_HEAD { Err(HeadError::TooLarge) } else { Ok(None) }
}

fn trim(buf: &[u8], range: Range<usize>) -> Range<usize> {
    let part = &buf[range.clone()];
    let start = range.start + (part.len() - part.trim_ascii_start().len());
    start..(start + part.trim_ascii().len())
}

fn is_token(text: &[u8]) -> bool {
    !text.is_empty() && text.iter().all(|&b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

impl Head {
    pub fn raw(&self) -> &[u8] {
        &self.raw
    }

    fn is(&self, field: &Field, name: &str) -> bool {
        self.raw[field.name.clone()].eq_ignore_ascii_case(name.as_bytes())
    }

    fn start_line(&self) -> &[u8] {
        &self.raw[self.start.clone()]
    }

    /// Method, target and version, unless this is a response.
    pub fn request(&self) -> Option<(&[u8], &[u8], &[u8])> {
        let line = self.start_line();
        let first = line.iter().position(|&b| b == b' ')?;
        let last = line.iter().rposition(|&b| b == b' ').filter(|&last| last > first)?;
        let (method, target, version) = (&line[..first], &line[first + 1..last], &line[last + 1..]);
        (is_token(method) && version.starts_with(b"HTTP/")).then_some((method, target, version))
    }

    /// The status code, unless this is a request.
    pub fn status(&self) -> Option<u16> {
        let rest = self.start_line().strip_prefix(b"HTTP/")?;
        let code = rest.split(|&b| b == b' ').nth(1)?;
        if code.len() != 3 || !code.iter().all(u8::is_ascii_digit) {
            return None;
        }
        str::from_utf8(code).ok()?.parse().ok()
    }

    /// The first header of that name, without the space around its value.
    pub fn header(&self, name: &str) -> Option<&[u8]> {
        self.fields.iter().find(|field| self.is(field, name)).map(|field| &self.raw[field.value.clone()])
    }

    pub fn headers<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a [u8]> {
        self.fields.iter().filter(move |field| self.is(field, name)).map(|field| &self.raw[field.value.clone()])
    }

    /// The names and values of all headers, in the order in which they were sent.
    pub fn fields(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.fields.iter().map(|field| (&self.raw[field.name.clone()], &self.raw[field.value.clone()]))
    }

    /// The same head without the headers of that name. All other bytes stay as they are.
    pub fn without_header(&self, name: &str) -> Head {
        let mut raw = Vec::with_capacity(self.raw.len());
        let mut from = 0;
        for field in &self.fields {
            if self.is(field, name) {
                raw.extend_from_slice(&self.raw[from..field.lines.start]);
                from = field.lines.end;
            }
        }
        raw.extend_from_slice(&self.raw[from..]);
        self.again(raw)
    }

    /// The same request for another target.
    pub fn with_target(&self, target: &[u8]) -> Head {
        let Some((method, old, _)) = self.request() else { return self.clone() };
        let start = method.len() + 1;
        self.again([&self.raw[..start], target, &self.raw[start + old.len()..]].concat())
    }

    fn again(&self, raw: Vec<u8>) -> Head {
        // Only a target with a line end in it could spoil the head, and then it stays as it was.
        parse_head(&raw).ok().flatten().filter(|head| head.raw.len() == raw.len()).unwrap_or_else(|| self.clone())
    }
}
