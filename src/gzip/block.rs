use super::{
    deflate::{Match, Token},
    huffman::{Code, codes, fitting_codes},
};
use std::sync::LazyLock;

const END_OF_BLOCK: usize = 256;
/// The symbols for literals, the end of the block and lengths. The last two never occur, but they have fixed
/// codes.
const LITERALS: usize = 288;
const DISTANCES: usize = 30;
/// The order of the symbols in the header of a block with codes of its own.
const HEADER_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Writes a block in the smallest of the three formats. `text` is what the tokens stand for.
pub(super) fn write_block(out: &mut BitWriter, tokens: &[Token], text: &[u8], is_last: bool) {
    /// The codes that every decoder knows.
    static FIXED: LazyLock<Codes> = LazyLock::new(Codes::fixed);

    let counts = Counts::of(tokens);
    let own = Codes::fitting(&counts);
    let header = Header::of(&own);
    let fixed_bits = FIXED.bits(&counts);
    let own_bits = header.bits() + own.bits(&counts);

    out.write(is_last.into(), 1);
    let padding = (out.count + 2).wrapping_neg() % 8;
    let stored_bits = padding + 32 + 8 * text.len() as u32;
    let smallest = stored_bits.min(fixed_bits).min(own_bits);
    if smallest == stored_bits {
        out.write(0, 2);
        out.align();
        let length = text.len() as u16;
        out.out.extend_from_slice(&length.to_le_bytes());
        out.out.extend_from_slice(&(!length).to_le_bytes());
        out.out.extend_from_slice(text);
    } else if smallest == fixed_bits {
        out.write(1, 2);
        FIXED.write(out, tokens);
    } else {
        out.write(2, 2);
        header.write(out);
        own.write(out, tokens);
    }
}

/// How often each symbol occurs in a block.
struct Counts {
    literals: [u32; LITERALS],
    distances: [u32; DISTANCES],
    /// The number of extra bits after all symbols.
    extra_bits: u32,
}

impl Counts {
    fn of(tokens: &[Token]) -> Self {
        let mut counts = Self {
            literals: [0; LITERALS],
            distances: [0; DISTANCES],
            extra_bits: 0,
        };
        counts.literals[END_OF_BLOCK] = 1;
        for token in tokens {
            match token {
                Token::Literal(byte) => counts.literals[usize::from(*byte)] += 1,
                Token::Match(found) => {
                    let (length, distance) = (Symbol::length(found), Symbol::distance(found));
                    counts.literals[length.number] += 1;
                    counts.distances[distance.number] += 1;
                    counts.extra_bits += length.extra_bits + distance.extra_bits;
                }
            }
        }
        counts
    }
}

/// A symbol for a range of lengths or distances. The extra bits say which one of them it is.
#[derive(Clone, Copy)]
struct Symbol {
    number: usize,
    extra: u32,
    extra_bits: u32,
}

impl Symbol {
    fn length(found: &Match) -> Self {
        // The longest match has a symbol of its own.
        if found.length == 258 {
            return Self {
                number: 285,
                extra: 0,
                extra_bits: 0,
            };
        }
        let mut symbol = Self::of(u32::from(found.length) - 3, 2);
        symbol.number += END_OF_BLOCK + 1;
        symbol
    }

    fn distance(found: &Match) -> Self {
        Self::of(u32::from(found.distance) - 1, 1)
    }

    /// After every `2 ^ precision` symbols, the ranges get twice as large.
    fn of(value: u32, precision: u32) -> Self {
        let extra_bits = (value | 1).ilog2().saturating_sub(precision);
        Self {
            number: ((extra_bits << precision) + (value >> extra_bits)) as usize,
            extra: value % (1 << extra_bits),
            extra_bits,
        }
    }
}

/// The codes for the symbols of a block.
struct Codes {
    literals: [Code; LITERALS],
    distances: [Code; DISTANCES],
}

impl Codes {
    fn fixed() -> Self {
        let mut literals = [8; LITERALS];
        literals[144..256].fill(9);
        literals[256..280].fill(7);
        Self {
            literals: codes(&literals),
            distances: codes(&[5; DISTANCES]),
        }
    }

    fn fitting(counts: &Counts) -> Self {
        // A block needs a code for at least one distance, also if it has no match.
        let mut distances = counts.distances;
        distances[0] = distances[0].max(1);
        Self {
            literals: fitting_codes(&counts.literals, 15),
            distances: fitting_codes(&distances, 15),
        }
    }

    /// The size of a block with these codes.
    fn bits(&self, counts: &Counts) -> u32 {
        let mut bits = counts.extra_bits;
        for (code, count) in self.literals.iter().zip(&counts.literals) {
            bits += code.length * count;
        }
        for (code, count) in self.distances.iter().zip(&counts.distances) {
            bits += code.length * count;
        }
        bits
    }

    fn write(&self, out: &mut BitWriter, tokens: &[Token]) {
        for token in tokens {
            match token {
                Token::Literal(byte) => out.write_code(self.literals[usize::from(*byte)]),
                Token::Match(found) => {
                    let length = Symbol::length(found);
                    out.write_code(self.literals[length.number]);
                    out.write(length.extra, length.extra_bits);
                    let distance = Symbol::distance(found);
                    out.write_code(self.distances[distance.number]);
                    out.write(distance.extra, distance.extra_bits);
                }
            }
        }
        out.write_code(self.literals[END_OF_BLOCK]);
    }
}

/// The lengths of the codes of a block, in the form that a decoder reads before the block. They are compressed
/// with a Huffman code too.
struct Header {
    /// The number of literals and distances up to the last one with a code.
    literals: usize,
    distances: usize,
    /// A length from 0 to 15, or a repetition: 16 repeats the last length, and 17 and 18 repeat zeros.
    symbols: Vec<Symbol>,
    codes: [Code; 19],
    /// The number of lengths of `codes` up to the last one that is not 0, in [`HEADER_ORDER`].
    order: usize,
}

impl Header {
    fn of(codes: &Codes) -> Self {
        let mut lengths = Vec::new();
        let literals = push_lengths(&codes.literals, &mut lengths);
        let distances = push_lengths(&codes.distances, &mut lengths);
        let symbols = repeat_lengths(&lengths);
        let mut counts = [0; 19];
        for symbol in &symbols {
            counts[symbol.number] += 1;
        }
        let codes = fitting_codes(&counts, 7);
        let mut order = HEADER_ORDER.len();
        while codes[HEADER_ORDER[order - 1]].length == 0 {
            order -= 1;
        }
        Self {
            literals,
            distances,
            symbols,
            codes,
            order,
        }
    }

    fn bits(&self) -> u32 {
        let mut bits = 14 + 3 * self.order as u32;
        for symbol in &self.symbols {
            bits += self.codes[symbol.number].length + symbol.extra_bits;
        }
        bits
    }

    fn write(&self, out: &mut BitWriter) {
        out.write(self.literals as u32 - 257, 5);
        out.write(self.distances as u32 - 1, 5);
        out.write(self.order as u32 - 4, 4);
        for number in &HEADER_ORDER[..self.order] {
            out.write(self.codes[*number].length, 3);
        }
        for symbol in &self.symbols {
            out.write_code(self.codes[symbol.number]);
            out.write(symbol.extra, symbol.extra_bits);
        }
    }
}

/// Adds the lengths up to the last one that is not 0, and returns their number.
fn push_lengths(codes: &[Code], lengths: &mut Vec<u32>) -> usize {
    let mut count = codes.len();
    while codes[count - 1].length == 0 {
        count -= 1;
    }
    for code in &codes[..count] {
        lengths.push(code.length);
    }
    count
}

/// Replaces repeated lengths with the symbols from 16 to 18.
fn repeat_lengths(lengths: &[u32]) -> Vec<Symbol> {
    let mut symbols = Vec::with_capacity(lengths.len());
    for run in lengths.chunk_by(|left, right| left == right) {
        let length = run[0];
        let single = Symbol {
            number: length as usize,
            extra: 0,
            extra_bits: 0,
        };
        let mut repeated = run;
        let mut most = 138;
        if length > 0 {
            // Such a length has to occur once before a symbol can repeat it.
            symbols.push(single);
            repeated = &run[1..];
            most = 6;
        }
        for part in repeated.chunks(most) {
            let count = part.len() as u32;
            let (number, least, extra_bits) = match (length, count) {
                (_, ..3) => {
                    symbols.extend(part.iter().map(|_| single));
                    continue;
                }
                (1.., _) => (16, 3, 2),
                (0, ..11) => (17, 3, 3),
                (0, _) => (18, 11, 7),
            };
            symbols.push(Symbol {
                number,
                extra: count - least,
                extra_bits,
            });
        }
    }
    symbols
}

/// Writes numbers with any number of bits. The first one goes to the lowest bits of a byte.
pub(super) struct BitWriter {
    out: Vec<u8>,
    /// The bits that are not in `out` yet, and their number, which is less than 32.
    bits: u64,
    count: u32,
}

impl BitWriter {
    pub(super) fn new(out: Vec<u8>) -> Self {
        Self {
            out,
            bits: 0,
            count: 0,
        }
    }

    /// Writes the lowest `count` bits of `value`. The others have to be 0, and `count` is at most 32.
    fn write(&mut self, value: u32, count: u32) {
        self.bits += u64::from(value) << self.count;
        self.count += count;
        if let Some(rest) = self.count.checked_sub(32) {
            self.out
                .extend_from_slice(&(self.bits as u32).to_le_bytes());
            self.bits >>= 32;
            self.count = rest;
        }
    }

    fn write_code(&mut self, code: Code) {
        self.write(code.bits, code.length);
    }

    /// Fills the last byte with zeros.
    fn align(&mut self) {
        let bytes = self.count.div_ceil(8) as usize;
        self.out
            .extend_from_slice(&self.bits.to_le_bytes()[..bytes]);
        self.bits = 0;
        self.count = 0;
    }

    pub(super) fn finish(mut self) -> Vec<u8> {
        self.align();
        self.out
    }
}
