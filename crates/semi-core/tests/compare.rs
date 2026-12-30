//! What is different between two messages.

use std::time::{Duration, Instant};

use semi_core::compare::{Difference, Span, Unit, compare};

const SOON: Duration = Duration::from_secs(5);

/// What is different, with the text of both sides.
fn differences(unit: Unit, left: &[u8], right: &[u8]) -> Vec<(Difference, String, String)> {
    let spans = compare(left, right, unit, SOON);
    check(&spans, left, right);
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let changed = spans.into_iter().filter(|span| span.difference != Difference::Same);
    changed.map(|span| (span.difference, text(&left[span.left]), text(&right[span.right]))).collect()
}

/// Together the parts are both messages, without a gap.
fn check(spans: &[Span], left: &[u8], right: &[u8]) {
    let (mut at_left, mut at_right) = (0, 0);
    for span in spans {
        assert_eq!((span.left.start, span.right.start), (at_left, at_right));
        (at_left, at_right) = (span.left.end, span.right.end);
        if span.difference == Difference::Same {
            assert_eq!(left[span.left.clone()], right[span.right.clone()]);
        }
    }
    assert_eq!((at_left, at_right), (left.len(), right.len()));
}

#[test]
fn words_are_compared_as_a_whole() {
    assert_eq!(differences(Unit::Words, b"id=100&name=bob", b"id=200&name=bob"), [(Difference::Changed, "100".into(), "200".into())]);
    assert_eq!(differences(Unit::Words, "một hai".as_bytes(), "một ba hai".as_bytes()), [(Difference::Added, String::new(), "ba ".into())]);
    assert_eq!(differences(Unit::Words, b"a b c", b"a c"), [(Difference::Removed, "b ".into(), String::new())]);
}

#[test]
fn bytes_are_compared_one_by_one() {
    assert_eq!(differences(Unit::Bytes, b"id=100", b"id=200"), [(Difference::Changed, "1".into(), "2".into())]);
}

#[test]
fn nothing_and_the_same() {
    assert_eq!(compare(b"", b"", Unit::Words, SOON), []);
    assert_eq!(differences(Unit::Bytes, b"same", b"same"), []);
    assert_eq!(differences(Unit::Bytes, b"", b"new"), [(Difference::Added, String::new(), "new".into())]);
}

#[test]
fn it_ends_even_if_nothing_is_the_same() {
    // Without a pattern, so that there is no short way.
    let noise = |mut seed: u32| -> Vec<u8> {
        let next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed.to_le_bytes()[0]
        };
        std::iter::repeat_with(next).take(2_000_000).collect()
    };
    let (left, right) = (noise(1), noise(99));
    let begun = Instant::now();
    let spans = compare(&left, &right, Unit::Bytes, Duration::from_millis(500));
    assert!(begun.elapsed() < Duration::from_secs(if cfg!(debug_assertions) { 20 } else { 3 }), "{:?}", begun.elapsed());
    check(&spans, &left, &right);
    assert!(spans.len() <= 20_000, "{}", spans.len());
}
