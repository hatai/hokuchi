//! A decoder that is slow and strict, so that the tests of `gzip` do not depend on another tool.

/// The number of extra bits and the smallest value of each symbol for a length or a distance.
fn ranges(precision: u32, count: u32, first: usize) -> Vec<(u32, usize)> {
    let mut value = first;
    let mut ranges = Vec::new();
    for symbol in 0..count {
        let extra_bits = (symbol >> precision).saturating_sub(1);
        ranges.push((extra_bits, value));
        value += 1 << extra_bits;
    }
    ranges
}

struct Bits<'a> {
    bytes: &'a [u8],
    /// The position in bits.
    at: usize,
}

impl Bits<'_> {
    fn number(&mut self, count: u32) -> usize {
        let mut number = 0;
        for bit in 0..count {
            number |= usize::from(self.bytes[self.at / 8] >> (self.at % 8) & 1) << bit;
            self.at += 1;
        }
        number
    }

    fn bytes(&mut self, count: usize) -> &[u8] {
        let start = self.at.div_ceil(8);
        self.at = (start + count) * 8;
        &self.bytes[start..start + count]
    }
}

/// The symbols of a Huffman code: for each length, the codes from 0 and their symbols.
struct Decoder(Vec<Vec<usize>>);

impl Decoder {
    fn new(lengths: &[usize]) -> Self {
        let of_length = |length| {
            let symbols = lengths.iter().enumerate();
            let symbols = symbols.filter(move |(_, other)| **other == length);
            symbols.map(|(symbol, _)| symbol).collect::<Vec<_>>()
        };
        let symbols: Vec<_> = (1..16).map(of_length).collect();
        // zlib refuses a code that leaves bits without a meaning, except for a single symbol.
        let used: usize = (1..16)
            .map(|length| symbols[length - 1].len() << (15 - length))
            .sum();
        let is_single = used == 1 << 14 && symbols[0].len() == 1;
        assert!(used == 1 << 15 || is_single, "incomplete code");
        Self(symbols)
    }

    fn symbol(&self, bits: &mut Bits) -> usize {
        let mut code = 0;
        for symbols in &self.0 {
            code = code * 2 + bits.number(1);
            if let Some(symbol) = symbols.get(code) {
                return *symbol;
            }
            code -= symbols.len();
        }
        panic!("unknown code");
    }
}

fn decoders(bits: &mut Bits) -> (Decoder, Decoder) {
    let literals = bits.number(5) + 257;
    let distances = bits.number(5) + 1;
    assert!(literals <= 286 && distances <= 30);
    let order = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let mut lengths = [0; 19];
    for symbol in &order[..bits.number(4) + 4] {
        lengths[*symbol] = bits.number(3);
    }
    let decoder = Decoder::new(&lengths);
    let mut lengths = Vec::new();
    while lengths.len() < literals + distances {
        let (length, count) = match decoder.symbol(bits) {
            16 => (lengths[lengths.len() - 1], 3 + bits.number(2)),
            17 => (0, 3 + bits.number(3)),
            18 => (0, 11 + bits.number(7)),
            length => (length, 1),
        };
        lengths.extend(std::iter::repeat_n(length, count));
    }
    assert_eq!(lengths.len(), literals + distances);
    let distances = lengths.split_off(literals);
    (Decoder::new(&lengths), Decoder::new(&distances))
}

fn fixed_decoders() -> (Decoder, Decoder) {
    let lengths = [vec![8; 144], vec![9; 112], vec![7; 24], vec![8; 8]].concat();
    (Decoder::new(&lengths), Decoder::new(&[5; 32]))
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    !crc
}

/// Decompresses one member without optional fields, and panics if anything in it is wrong.
pub fn gunzip(bytes: &[u8]) -> Vec<u8> {
    assert_eq!(bytes[..10], [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3]);
    let mut bits = Bits { bytes, at: 80 };
    let mut lengths = ranges(2, 28, 3);
    lengths.push((0, 258));
    let distances = ranges(1, 30, 1);
    let mut out = Vec::new();
    let mut is_last = false;
    while !is_last {
        is_last = bits.number(1) == 1;
        let (literal, distance) = match bits.number(2) {
            0 => {
                let sizes: Vec<_> = bits.bytes(4).to_vec();
                let length = u16::from_le_bytes([sizes[0], sizes[1]]);
                assert_eq!(!length, u16::from_le_bytes([sizes[2], sizes[3]]));
                out.extend_from_slice(bits.bytes(length.into()));
                continue;
            }
            1 => fixed_decoders(),
            2 => decoders(&mut bits),
            _ => panic!("unknown kind of block"),
        };
        loop {
            match literal.symbol(&mut bits) {
                256 => break,
                symbol @ 0..256 => out.push(symbol as u8),
                symbol => {
                    let (extra_bits, length) = lengths[symbol - 257];
                    let length = length + bits.number(extra_bits);
                    let (extra_bits, back) = distances[distance.symbol(&mut bits)];
                    let start = out.len() - back - bits.number(extra_bits);
                    for at in start..start + length {
                        out.push(out[at]);
                    }
                }
            }
        }
    }
    let length = out.len() as u32;
    let end = [crc32(&out).to_le_bytes(), length.to_le_bytes()].concat();
    assert_eq!(bits.bytes(8), end);
    assert_eq!(bits.at, bytes.len() * 8, "bytes after the end");
    out
}
