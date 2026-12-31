//! HTTP/1.1 as it really is on the wire. Nothing is put in order, so that everything can be shown and sent again byte by byte.

mod body;
mod decode;
mod edit;
mod head;

pub use body::{BodyError, BodyReader, Framing, Progress, request_framing, response_framing};
pub use decode::{Decoded, Problem, decode_body, pretty_body};
pub use edit::{fit_length, message_parts, remove_header, set_header, update_length};
pub use head::{Head, HeadError, MAX_HEAD, parse_head};
