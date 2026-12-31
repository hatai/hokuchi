//! Compresses data in the gzip format (RFC 1952). `std.compress.gzip` does this in Blood.

mod block;
mod deflate;
mod huffman;

#[cfg(test)]
#[path = "../tests/common/gunzip.rs"]
mod gunzip;

use deflate::{BLOCK, Deflate};

/// DEFLATE, no name, no time, and Unix as the system. The output then depends only on the input.
const HEADER: [u8; 10] = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];

/// Compresses data in the gzip format.
///
/// The same data always gives the same output. Data that does not get smaller, such as an image, grows by
/// 5 bytes for each 32 KiB, and by the 18 bytes that every output has.
///
/// ```
/// let text = "Mother of pearl. ".repeat(100);
/// let compressed = hokuchi::gzip(text.as_bytes());
///
/// assert!(compressed.starts_with(&[0x1f, 0x8b]));
/// assert!(compressed.len() < 60);
/// ```
pub fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut gzip = Gzip::new(bytes.len());
    gzip.write(bytes, 0, true);
    gzip.finish()
}

/// Compresses a text that can come in pieces. Its size does not depend on the size of the text, except for
/// the output.
struct Gzip {
    deflate: Deflate,
    checksum: u32,
    /// The length of the text. The format stores only these 32 bits of it.
    length: u32,
}

impl Gzip {
    /// Makes tables that fit a text of `size` bytes. Another size is allowed, but the output is then larger
    /// or the tables are.
    fn new(size: usize) -> Self {
        Self {
            deflate: Deflate::new(HEADER.to_vec(), size),
            checksum: 0,
            length: 0,
        }
    }

    /// Compresses `text[start..]`. The bytes before `start` are the end of the text so far, at least the last
    /// 32 KiB of it, because a match can refer to them. `is_last` ends the text.
    fn write(&mut self, text: &[u8], start: usize, is_last: bool) {
        let new = &text[start..];
        self.checksum = crc32(self.checksum, new);
        self.length = self.length.wrapping_add(new.len() as u32);
        let mut at = start;
        loop {
            let end = text.len().min(at + BLOCK);
            let is_end = end == text.len();
            self.deflate.block(&text[..end], at, is_last && is_end);
            if is_end {
                break;
            }
            at = end;
        }
    }

    /// Returns the output after the last piece.
    fn finish(self) -> Vec<u8> {
        let mut out = self.deflate.finish();
        out.extend_from_slice(&self.checksum.to_le_bytes());
        out.extend_from_slice(&self.length.to_le_bytes());
        out
    }
}

/// Continues the CRC-32 of a text, which starts with 0.
fn crc32(checksum: u32, bytes: &[u8]) -> u32 {
    let (words, rest) = bytes.as_chunks::<4>();
    let mut crc = !checksum;
    for word in words {
        let [first, second, third, fourth] = (u32::from_le_bytes(*word) ^ crc).to_le_bytes();
        crc = CRC_TABLES[3][usize::from(first)]
            ^ CRC_TABLES[2][usize::from(second)]
            ^ CRC_TABLES[1][usize::from(third)]
            ^ CRC_TABLES[0][usize::from(fourth)];
    }
    for byte in rest {
        crc = (crc >> 8) ^ CRC_TABLES[0][usize::from(crc as u8 ^ byte)];
    }
    !crc
}

/// The CRC of each byte, then of each byte with one, two and three zeros after it. With them, [`crc32`] takes
/// four bytes in one step.
static CRC_TABLES: [[u32; 256]; 4] = {
    let mut tables = [[0; 256]; 4];
    let mut byte = 0;
    while byte < 256 {
        let mut crc = byte as u32;
        let mut table = 0;
        while table < 4 {
            let mut bit = 0;
            while bit < 8 {
                crc = (crc >> 1) ^ (0xedb8_8320 * (crc & 1));
                bit += 1;
            }
            tables[table][byte] = crc;
            table += 1;
        }
        byte += 1;
    }
    tables
};

#[cfg(test)]
mod tests {
    use super::{Gzip, gunzip::gunzip, gzip};

    /// Compresses a text in pieces, and keeps only its last 32 KiB between them.
    fn gzip_pieces(text: &[u8], size: usize) -> Vec<u8> {
        let mut gzip = Gzip::new(text.len());
        let mut kept = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            let start = kept.len();
            let piece = rest.split_off(..size.min(rest.len())).expect("in range");
            kept.extend_from_slice(piece);
            gzip.write(&kept, start, rest.is_empty());
            kept.drain(..kept.len().saturating_sub(32 * 1024));
        }
        gzip.finish()
    }

    /// Has more than 64 KiB, so the positions in the tables start again from 0.
    fn long_text() -> Vec<u8> {
        let lines = (0..10_000).map(|number| format!("{}: {number}\n", number * number % 1009));
        lines.collect::<String>().into_bytes()
    }

    #[test]
    fn pieces_refer_to_the_pieces_before() {
        let text = long_text();
        let whole = gzip(&text);
        // These pieces are the blocks of the whole text.
        assert!(gzip_pieces(&text, 32 * 1024) == whole);
        for size in [1000, 40_000] {
            let found = gzip_pieces(&text, size);
            assert!(gunzip(&found) == text, "{size}");
            assert!(found.len() < whole.len() * 5 / 4, "{size}: {}", found.len());
        }
    }
}
