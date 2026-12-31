//! SHA-1, SHA-256, SHA-384 and SHA-512, as FIPS 180-4 defines them.

use std::slice;

macro_rules! hash {
    ($name:ident, $start:expr, $compress:ident, $length:literal) => {
        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl $name {
            /// Starts a hash without data.
            pub fn new() -> Self {
                Self {
                    state: $start,
                    blocks: Blocks::new(),
                }
            }

            /// Adds the next piece of the data. The size of the pieces does not change the hash.
            pub fn update(&mut self, data: impl AsRef<[u8]>) {
                let compress = |blocks: &_| $compress(&mut self.state, blocks);
                self.blocks.update(data.as_ref(), compress);
            }

            /// Returns the hash of all pieces.
            pub fn finish(mut self) -> [u8; $length] {
                let compress = |blocks: &_| $compress(&mut self.state, blocks);
                self.blocks.finish(compress);
                join(self.state.map(|word| word.to_be_bytes()))
            }

            /// Returns the hash of data that is complete.
            pub fn digest(data: impl AsRef<[u8]>) -> [u8; $length] {
                let mut hash = Self::new();
                hash.update(data);
                hash.finish()
            }
        }
    };
}

/// SHA-1, a hash of 20 bytes. Use it only for a protocol that needs it, such as WebSocket.
///
/// An attacker can build two texts with the same SHA-1 hash, so use [`Sha256`] for everything else.
/// Nobody has audited this code for security.
#[derive(Clone)]
pub struct Sha1 {
    state: [u32; 5],
    blocks: Blocks<64>,
}

/// SHA-256, a hash of 32 bytes.
///
/// Nobody has audited this code for security. Do not store passwords with this hash. It is fast, so an
/// attacker can try many passwords.
///
/// ```
/// use hokuchi::Sha256;
///
/// let mut hash = Sha256::new();
/// hash.update("Hello, ");
/// hash.update("World!");
/// let hash = hash.finish();
/// assert_eq!(hash, Sha256::digest("Hello, World!"));
/// assert_eq!(hash[..4], [0xdf, 0xfd, 0x60, 0x21]);
/// ```
#[derive(Clone)]
pub struct Sha256 {
    state: [u32; 8],
    blocks: Blocks<64>,
}

/// SHA-384, a hash of 48 bytes. The warnings of [`Sha256`] also hold here.
#[derive(Clone)]
pub struct Sha384 {
    state: [u64; 8],
    blocks: Blocks<128>,
}

/// SHA-512, a hash of 64 bytes. The warnings of [`Sha256`] also hold here.
#[derive(Clone)]
pub struct Sha512 {
    state: [u64; 8],
    blocks: Blocks<128>,
}

hash!(Sha1, SHA1_START, compress_sha1, 20);
hash!(Sha256, SHA512_START.map(high), compress_sha256, 32);
hash!(Sha384, SHA384_START, compress_sha512, 48);
hash!(Sha512, SHA512_START, compress_sha512, 64);

/// Cuts the data into blocks of `N` bytes, and keeps the start of a block until the rest arrives.
#[derive(Clone)]
struct Blocks<const N: usize> {
    block: [u8; N],
    /// The bytes of all data so far.
    len: u64,
}

impl<const N: usize> Blocks<N> {
    fn new() -> Self {
        Self {
            block: [0; N],
            len: 0,
        }
    }

    /// Returns how many bytes of the block are in use, which is less than `N`.
    fn filled(&self) -> usize {
        (self.len % N as u64) as usize
    }

    fn update(&mut self, data: &[u8], mut compress: impl FnMut(&[[u8; N]])) {
        let filled = self.filled();
        self.len += data.len() as u64;
        let Some((head, data)) = data.split_at_checked(N - filled) else {
            self.block[filled..filled + data.len()].copy_from_slice(data);
            return;
        };
        self.block[filled..].copy_from_slice(head);
        compress(slice::from_ref(&self.block));
        let (blocks, rest) = data.as_chunks();
        compress(blocks);
        self.block[..rest.len()].copy_from_slice(rest);
    }

    /// Adds the bit 1, zeros, and the number of bits in the data. SHA-384 and SHA-512 have 16 bytes for the number,
    /// of which the first 8 are always zero here.
    fn finish(mut self, mut compress: impl FnMut(&[[u8; N]])) {
        let filled = self.filled();
        self.block[filled] = 0x80;
        self.block[filled + 1..].fill(0);
        if filled >= N - N / 8 {
            compress(slice::from_ref(&self.block));
            self.block.fill(0);
        }
        self.block[N - 8..].copy_from_slice(&(self.len << 3).to_be_bytes());
        compress(slice::from_ref(&self.block));
    }
}

/// Joins as many of the words as the hash has room for. SHA-384 leaves two of them out.
fn join<const WORD: usize, const WORDS: usize, const N: usize>(
    words: [[u8; WORD]; WORDS],
) -> [u8; N] {
    let mut hash = [0; N];
    hash.copy_from_slice(&words.as_flattened()[..N]);
    hash
}

fn compress_sha1(state: &mut [u32; 5], blocks: &[[u8; 64]]) {
    for block in blocks {
        let mut words = [0; 80];
        for (word, bytes) in words.iter_mut().zip(block.as_chunks().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..80 {
            words[i] = (words[i - 3] ^ words[i - 8] ^ words[i - 14] ^ words[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = *state;
        let mut run = |words: &[u32], constant: u32, mix: fn(u32, u32, u32) -> u32| {
            for word in words {
                let next = a
                    .rotate_left(5)
                    .wrapping_add(mix(b, c, d))
                    .wrapping_add(e)
                    .wrapping_add(constant)
                    .wrapping_add(*word);
                (a, b, c, d, e) = (next, a, b.rotate_left(30), c, d);
            }
        };
        run(&words[..20], 0x5a82_7999, |b, c, d| d ^ (b & (c ^ d)));
        run(&words[20..40], 0x6ed9_eba1, |b, c, d| b ^ c ^ d);
        run(&words[40..60], 0x8f1b_bcdc, |b, c, d| {
            c ^ ((b ^ c) & (d ^ c))
        });
        run(&words[60..], 0xca62_c1d6, |b, c, d| b ^ c ^ d);
        for (old, new) in state.iter_mut().zip([a, b, c, d, e]) {
            *old = old.wrapping_add(new);
        }
    }
}

fn compress_sha256(state: &mut [u32; 8], blocks: &[[u8; 64]]) {
    for block in blocks {
        let mut words = [0; 64];
        for (word, bytes) in words.iter_mut().zip(block.as_chunks().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let (x, y) = (words[i - 15], words[i - 2]);
            words[i] = (words[i - 16])
                .wrapping_add(x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3))
                .wrapping_add(words[i - 7])
                .wrapping_add(y.rotate_right(17) ^ y.rotate_right(19) ^ (y >> 10));
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        // Groups of 8 rounds make the benchmark `sha256` faster than a single loop over all rounds.
        let (groups, _) = words.as_chunks::<8>();
        for (words, constants) in groups.iter().zip(ROUNDS.as_chunks::<8>().0) {
            for i in 0..8 {
                let first = h
                    .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                    .wrapping_add(g ^ (e & (f ^ g)))
                    .wrapping_add(high(constants[i]))
                    .wrapping_add(words[i]);
                let second = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22))
                    .wrapping_add(b ^ ((a ^ b) & (c ^ b)));
                (e, f, g, h) = (d.wrapping_add(first), e, f, g);
                (a, b, c, d) = (first.wrapping_add(second), a, b, c);
            }
        }
        for (old, new) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *old = old.wrapping_add(new);
        }
    }
}

fn compress_sha512(state: &mut [u64; 8], blocks: &[[u8; 128]]) {
    for block in blocks {
        let mut words = [0; 80];
        for (word, bytes) in words.iter_mut().zip(block.as_chunks().0) {
            *word = u64::from_be_bytes(*bytes);
        }
        for i in 16..80 {
            let (x, y) = (words[i - 15], words[i - 2]);
            words[i] = (words[i - 16])
                .wrapping_add(x.rotate_right(1) ^ x.rotate_right(8) ^ (x >> 7))
                .wrapping_add(words[i - 7])
                .wrapping_add(y.rotate_right(19) ^ y.rotate_right(61) ^ (y >> 6));
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        // The same groups as in `compress_sha256`.
        let (groups, _) = words.as_chunks::<8>();
        for (words, constants) in groups.iter().zip(ROUNDS.as_chunks::<8>().0) {
            for i in 0..8 {
                let first = h
                    .wrapping_add(e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41))
                    .wrapping_add(g ^ (e & (f ^ g)))
                    .wrapping_add(constants[i])
                    .wrapping_add(words[i]);
                let second = (a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39))
                    .wrapping_add(b ^ ((a ^ b) & (c ^ b)));
                (e, f, g, h) = (d.wrapping_add(first), e, f, g);
                (a, b, c, d) = (first.wrapping_add(second), a, b, c);
            }
        }
        for (old, new) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *old = old.wrapping_add(new);
        }
    }
}

/// Returns the first 32 bits. SHA-256 uses the same primes as SHA-512, but only this part of the words.
fn high(word: u64) -> u32 {
    (word >> 32) as u32
}

const SHA1_START: [u32; 5] = [
    0x6745_2301,
    0xefcd_ab89,
    0x98ba_dcfe,
    0x1032_5476,
    0xc3d2_e1f0,
];

/// The fractions of the square roots of the first 8 primes.
const SHA512_START: [u64; 8] = [
    0x6a09_e667_f3bc_c908,
    0xbb67_ae85_84ca_a73b,
    0x3c6e_f372_fe94_f82b,
    0xa54f_f53a_5f1d_36f1,
    0x510e_527f_ade6_82d1,
    0x9b05_688c_2b3e_6c1f,
    0x1f83_d9ab_fb41_bd6b,
    0x5be0_cd19_137e_2179,
];

/// The fractions of the square roots of the next 8 primes.
const SHA384_START: [u64; 8] = [
    0xcbbb_9d5d_c105_9ed8,
    0x629a_292a_367c_d507,
    0x9159_015a_3070_dd17,
    0x152f_ecd8_f70e_5939,
    0x6733_2667_ffc0_0b31,
    0x8eb4_4a87_6858_1511,
    0xdb0c_2e0d_64f9_8fa7,
    0x47b5_481d_befa_4fa4,
];

/// The fractions of the cube roots of the first 80 primes.
const ROUNDS: [u64; 80] = [
    0x428a_2f98_d728_ae22,
    0x7137_4491_23ef_65cd,
    0xb5c0_fbcf_ec4d_3b2f,
    0xe9b5_dba5_8189_dbbc,
    0x3956_c25b_f348_b538,
    0x59f1_11f1_b605_d019,
    0x923f_82a4_af19_4f9b,
    0xab1c_5ed5_da6d_8118,
    0xd807_aa98_a303_0242,
    0x1283_5b01_4570_6fbe,
    0x2431_85be_4ee4_b28c,
    0x550c_7dc3_d5ff_b4e2,
    0x72be_5d74_f27b_896f,
    0x80de_b1fe_3b16_96b1,
    0x9bdc_06a7_25c7_1235,
    0xc19b_f174_cf69_2694,
    0xe49b_69c1_9ef1_4ad2,
    0xefbe_4786_384f_25e3,
    0x0fc1_9dc6_8b8c_d5b5,
    0x240c_a1cc_77ac_9c65,
    0x2de9_2c6f_592b_0275,
    0x4a74_84aa_6ea6_e483,
    0x5cb0_a9dc_bd41_fbd4,
    0x76f9_88da_8311_53b5,
    0x983e_5152_ee66_dfab,
    0xa831_c66d_2db4_3210,
    0xb003_27c8_98fb_213f,
    0xbf59_7fc7_beef_0ee4,
    0xc6e0_0bf3_3da8_8fc2,
    0xd5a7_9147_930a_a725,
    0x06ca_6351_e003_826f,
    0x1429_2967_0a0e_6e70,
    0x27b7_0a85_46d2_2ffc,
    0x2e1b_2138_5c26_c926,
    0x4d2c_6dfc_5ac4_2aed,
    0x5338_0d13_9d95_b3df,
    0x650a_7354_8baf_63de,
    0x766a_0abb_3c77_b2a8,
    0x81c2_c92e_47ed_aee6,
    0x9272_2c85_1482_353b,
    0xa2bf_e8a1_4cf1_0364,
    0xa81a_664b_bc42_3001,
    0xc24b_8b70_d0f8_9791,
    0xc76c_51a3_0654_be30,
    0xd192_e819_d6ef_5218,
    0xd699_0624_5565_a910,
    0xf40e_3585_5771_202a,
    0x106a_a070_32bb_d1b8,
    0x19a4_c116_b8d2_d0c8,
    0x1e37_6c08_5141_ab53,
    0x2748_774c_df8e_eb99,
    0x34b0_bcb5_e19b_48a8,
    0x391c_0cb3_c5c9_5a63,
    0x4ed8_aa4a_e341_8acb,
    0x5b9c_ca4f_7763_e373,
    0x682e_6ff3_d6b2_b8a3,
    0x748f_82ee_5def_b2fc,
    0x78a5_636f_4317_2f60,
    0x84c8_7814_a1f0_ab72,
    0x8cc7_0208_1a64_39ec,
    0x90be_fffa_2363_1e28,
    0xa450_6ceb_de82_bde9,
    0xbef9_a3f7_b2c6_7915,
    0xc671_78f2_e372_532b,
    0xca27_3ece_ea26_619c,
    0xd186_b8c7_21c0_c207,
    0xeada_7dd6_cde0_eb1e,
    0xf57d_4f7f_ee6e_d178,
    0x06f0_67aa_7217_6fba,
    0x0a63_7dc5_a2c8_98a6,
    0x113f_9804_bef9_0dae,
    0x1b71_0b35_131c_471b,
    0x28db_77f5_2304_7d84,
    0x32ca_ab7b_40c7_2493,
    0x3c9e_be0a_15c9_bebc,
    0x431d_67c4_9c10_0d4c,
    0x4cc5_d4be_cb3e_42b6,
    0x597f_299c_fc65_7e2a,
    0x5fcb_6fab_3ad6_faec,
    0x6c44_198c_4a47_5817,
];
