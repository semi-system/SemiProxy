//! What is different between two messages.

use std::ops::Range;
use std::time::{Duration, Instant};

use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};

/// Nobody looks through more parts than this, and to draw them takes time.
const MOST: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Words,
    Bytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Difference {
    Same,
    Changed,
    /// It is only on the left.
    Removed,
    /// It is only on the right.
    Added,
}

/// The same place on both sides. All of them together are both messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub difference: Difference,
    pub left: Range<usize>,
    pub right: Range<usize>,
}

/// After `within` it does not look for the smallest difference any more.
pub fn compare(left: &[u8], right: &[u8], unit: Unit, within: Duration) -> Vec<Span> {
    let deadline = Some(Instant::now() + within);
    let mut spans: Vec<Span> = match unit {
        Unit::Bytes => {
            let operations = capture_diff_slices_deadline(Algorithm::Myers, left, right, deadline);
            operations.iter().map(|operation| span(operation, &|at| at, &|at| at)).collect()
        }
        Unit::Words => {
            let (a, b) = (words(left), words(right));
            let operations = capture_diff_slices_deadline(Algorithm::Myers, &a, &b, deadline);
            let (starts_a, starts_b) = (starts(&a), starts(&b));
            operations.iter().map(|operation| span(operation, &|at| starts_a[at], &|at| starts_b[at])).collect()
        }
    };
    if spans.len() > MOST {
        spans.truncate(MOST - 1);
        let (from_left, from_right) = spans.last().map_or((0, 0), |last| (last.left.end, last.right.end));
        spans.push(Span { difference: Difference::Changed, left: from_left..left.len(), right: from_right..right.len() });
    }
    spans
}

fn span(operation: &DiffOp, left: &dyn Fn(usize) -> usize, right: &dyn Fn(usize) -> usize) -> Span {
    let difference = match operation {
        DiffOp::Equal { .. } => Difference::Same,
        DiffOp::Replace { .. } => Difference::Changed,
        DiffOp::Delete { .. } => Difference::Removed,
        DiffOp::Insert { .. } => Difference::Added,
    };
    let (old, new) = (operation.old_range(), operation.new_range());
    Span { difference, left: left(old.start)..left(old.end), right: right(new.start)..right(new.end) }
}

/// Letters and digits that belong together, spaces that belong together, and every other sign for itself.
fn words(text: &[u8]) -> Vec<&[u8]> {
    let kind = |byte: u8| match byte {
        _ if byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80 => 1,
        b' ' | b'\t' => 2,
        _ => 0,
    };
    text.chunk_by(|a, b| kind(*a) != 0 && kind(*a) == kind(*b)).collect()
}

/// Where every word begins, and the end of all.
fn starts(words: &[&[u8]]) -> Vec<usize> {
    let mut at = 0;
    let mut starts = vec![0];
    starts.extend(words.iter().map(|word| {
        at += word.len();
        at
    }));
    starts
}
