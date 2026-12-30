#![no_main]

use libfuzzer_sys::fuzz_target;
use semi_http::{parse_head, request_framing, response_framing};

fuzz_target!(|data: &[u8]| {
    let Ok(Some(head)) = parse_head(data) else { return };
    assert!(data.starts_with(head.raw()));
    // What was found once is found again, and nothing that comes after it matters.
    assert_eq!(parse_head(head.raw()), Ok(Some(head.clone())));
    let _ = request_framing(&head);
    let _ = response_framing(&head, b"GET");
    let shorter = head.without_header("Host");
    assert!(shorter.header("Host").is_none() && shorter.raw().len() <= head.raw().len());
});
