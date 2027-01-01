use super::block::{BitWriter, write_block};

/// The largest distance of a match in DEFLATE (RFC 1951).
const WINDOW: usize = 1 << 15;
/// The largest number of bytes in a block. It fits in a stored block, and large texts then get new codes when
/// their content changes.
pub(super) const BLOCK: usize = 1 << 15;
/// DEFLATE allows 3, but such a match saves little, because its distance can need up to 28 bits.
const MIN_LENGTH: usize = 4;
const MAX_LENGTH: usize = 258;
/// The most places that a search compares, so that no text can make it slow.
const MAX_TRIES: usize = 32;
/// The same for a search that already has a match, because a longer one saves less.
const MAX_LONGER_TRIES: usize = 8;
/// A search ends when it finds a match of this length.
const GOOD_LENGTH: usize = 64;

/// A part of a block.
#[derive(Clone, Copy)]
pub(super) enum Token {
    Literal(u8),
    Match(Match),
}

/// A copy of `length` bytes that starts `distance` bytes earlier.
#[derive(Clone, Copy)]
pub(super) struct Match {
    pub(super) length: u16,
    pub(super) distance: u16,
}

/// Compresses a text block by block.
///
/// It keeps the lowest 16 bits of positions in the text. They name a wrong place if the text there is too
/// far away, so a search compares the text at each place.
pub(super) struct Deflate {
    out: BitWriter,
    /// The last position for each hash of 4 bytes.
    newest: Vec<u16>,
    /// The position before it with the same hash, for each position in the window.
    older: Vec<u16>,
    /// The first position that is not in these tables yet.
    next: u16,
    /// The position of the next block.
    position: u16,
    /// The parts of the current block.
    tokens: Vec<Token>,
}

impl Deflate {
    /// Appends to `out`. The tables get as many places as the text has bytes, because a short text should
    /// not pay for large ones.
    pub(super) fn new(out: Vec<u8>, size: usize) -> Self {
        let places = size.min(WINDOW).next_power_of_two();
        Self {
            out: BitWriter::new(out),
            newest: vec![0; places],
            older: vec![0; places],
            next: 0,
            position: 0,
            tokens: Vec::with_capacity(size.min(BLOCK)),
        }
    }

    /// Compresses `text[start..]`, which is at most [`BLOCK`] bytes, as one block. The bytes before `start` are the
    /// end of the blocks before it, at least their last 32 KiB.
    pub(super) fn block(&mut self, text: &[u8], start: usize, is_last: bool) {
        let block = &text[start..];
        let first = self.position.wrapping_sub(start as u16);
        self.tokens.clear();
        let mut at = start;
        while at < text.len() {
            let Some(mut found) = self.find_match(text, at, first, MIN_LENGTH - 1, MAX_TRIES)
            else {
                self.tokens.push(Token::Literal(text[at]));
                at += 1;
                continue;
            };
            // A longer match one byte later is worth a literal.
            while let Some(longer) =
                self.find_match(text, at + 1, first, found.length.into(), MAX_LONGER_TRIES)
            {
                self.tokens.push(Token::Literal(text[at]));
                at += 1;
                found = longer;
            }
            self.tokens.push(Token::Match(found));
            at += usize::from(found.length);
        }
        self.position = self.position.wrapping_add(block.len() as u16);
        write_block(&mut self.out, &self.tokens, block, is_last);
    }

    /// Returns the output after the last block.
    pub(super) fn finish(self) -> Vec<u8> {
        self.out.finish()
    }

    /// Finds a match of more than `length` bytes for the text at `at`, and compares at most `tries` places.
    /// `first` is the position of `text[0]`.
    fn find_match(
        &mut self,
        text: &[u8],
        at: usize,
        first: u16,
        length: usize,
        tries: usize,
    ) -> Option<Match> {
        let position = first.wrapping_add(at as u16);
        self.add_positions(text, at, position);

        let limit = MAX_LENGTH.min(text.len() - at);
        let enough = GOOD_LENGTH.min(limit);
        if length >= enough {
            return None;
        }
        let rest = &text[at..at + limit];
        let mask = self.newest.len() - 1;
        let mut candidate = self.newest[hash(word(rest, 0)) & mask];
        // A longer match also has the 4 bytes at its new end, and most places differ there.
        let mut end = length - 3;
        let mut end_word = word(rest, end);
        let mut found = None;
        let mut last_distance = 0;
        let reach = WINDOW.min(at);
        for _ in 0..tries {
            let distance = position.wrapping_sub(candidate);
            // The places get older. An empty place or one that was used again ends the search.
            if distance <= last_distance || usize::from(distance) > reach {
                break;
            }
            last_distance = distance;
            let from = at - usize::from(distance);
            if word(text, from + end) == end_word && text[from..from + end] == rest[..end] {
                let same = end + 4;
                let common = same + common_length(&text[from + same..from + limit], &rest[same..]);
                found = Some(Match {
                    length: common as u16,
                    distance,
                });
                if common >= enough {
                    break;
                }
                end = common - 3;
                end_word = word(rest, end);
            }
            candidate = self.older[usize::from(candidate) & mask];
        }
        found
    }

    /// Adds the positions before `at` to the tables, except at the end of `text`, where a hash needs bytes that
    /// come with the next block.
    fn add_positions(&mut self, text: &[u8], at: usize, position: u16) {
        let mask = self.newest.len() - 1;
        let from = at - usize::from(position.wrapping_sub(self.next));
        let end = at.min(text.len().saturating_sub(3));
        for index in from..end {
            let newest = &mut self.newest[hash(word(text, index)) & mask];
            self.older[usize::from(self.next) & mask] = *newest;
            *newest = self.next;
            self.next = self.next.wrapping_add(1);
        }
    }
}

/// Returns the 4 bytes at `at` as a number.
fn word(text: &[u8], at: usize) -> u32 {
    let bytes = &text[at..at + 4];
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// Mixes the bits of a word into the lowest 15 bits.
fn hash(word: u32) -> usize {
    (word.wrapping_mul(0x9e37_79b1) >> 17) as usize
}

/// Returns how many bytes at the start of two texts are equal. Both have the same length.
fn common_length(left: &[u8], right: &[u8]) -> usize {
    let (left_words, left_rest) = left.as_chunks::<8>();
    let (right_words, right_rest) = right.as_chunks::<8>();
    let mut length = 0;
    for (left, right) in left_words.iter().zip(right_words) {
        let difference = u64::from_le_bytes(*left) ^ u64::from_le_bytes(*right);
        if difference != 0 {
            return length + difference.trailing_zeros() as usize / 8;
        }
        length += 8;
    }
    for (left, right) in left_rest.iter().zip(right_rest) {
        if left != right {
            break;
        }
        length += 1;
    }
    length
}

#[cfg(test)]
mod tests {
    use super::Deflate;

    #[test]
    fn short_blocks_also_fill_the_tables() {
        let text = [b'a'; 100];
        let mut deflate = Deflate::new(Vec::new(), text.len());
        for end in 1..=text.len() {
            deflate.block(&text[..end], end - 1, false);
        }
        // A hash needs 4 bytes, so the last 3 positions wait. If more waited, their bytes could be gone.
        assert_eq!(deflate.next, 97);
    }
}
