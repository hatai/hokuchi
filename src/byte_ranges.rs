use std::ops::Range;

/// How many parts a client can ask for. It gets the whole content for more, because each part costs time and has
/// headers of its own.
const MAX_RANGES: usize = 16;

/// Finds the parts of some content that the header `Range` asks for, as RFC 9110, section 14 says.
///
/// `None` stands for the whole content. The client gets it for an invalid header, for another unit than bytes,
/// for empty content, and if the parts together are larger than the content. If no part is inside the content,
/// the list is empty.
pub(crate) fn find_ranges(header: &[u8], size: u64) -> Option<Vec<Range<u64>>> {
    let start = header.get(..6)?;
    if size == 0 || !start.eq_ignore_ascii_case(b"bytes=") {
        return None;
    }
    let mut ranges = Vec::new();
    let mut count = 0;
    for part in header[6..].split(|&byte| byte == b',') {
        let part = part.trim_ascii();
        // A list can have empty elements.
        if part.is_empty() {
            continue;
        }
        count += 1;
        let range = parse_range(part, size)?;
        if !range.is_empty() {
            ranges.push(range);
        }
    }
    let sum = ranges.iter().map(|range| range.end - range.start).sum();
    let is_right = (1..=MAX_RANGES).contains(&count) && size >= sum;
    is_right.then_some(ranges)
}

/// Reads a part such as `0-99`, `100-` or `-50`. The end in the header is the last byte, and the end in the
/// result is the one after it. The result is empty if the part is outside the content.
fn parse_range(text: &[u8], size: u64) -> Option<Range<u64>> {
    let dash = text.iter().position(|&byte| byte == b'-')?;
    let (first, last) = (&text[..dash], &text[dash + 1..]);
    if first.is_empty() {
        return Some(size.saturating_sub(parse_number(last)?)..size);
    }
    let first = parse_number(first)?;
    if last.is_empty() {
        return Some(first..size);
    }
    let last = parse_number(last)?;
    (first <= last).then(|| first..size.min(last.saturating_add(1)))
}

/// A number that is too large becomes the largest one.
fn parse_number(digits: &[u8]) -> Option<u64> {
    let is_number = !digits.is_empty() && digits.iter().all(u8::is_ascii_digit);
    is_number.then(|| {
        digits.iter().fold(0, |number: u64, digit| {
            let digit = u64::from(digit - b'0');
            number.saturating_mul(10).saturating_add(digit)
        })
    })
}
