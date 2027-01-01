/// The Huffman code of a symbol. A symbol without a code has the length 0.
#[derive(Clone, Copy, Default)]
pub(super) struct Code {
    pub(super) bits: u32,
    pub(super) length: u32,
}

/// Returns codes of at most `limit` bits. A symbol that occurs more often gets a shorter code. At least one
/// symbol has to occur.
pub(super) fn fitting_codes<const N: usize>(counts: &[u32; N], limit: u32) -> [Code; N] {
    let mut leaves = Vec::with_capacity(N);
    for (symbol, count) in counts.iter().enumerate() {
        if *count > 0 {
            leaves.push((*count, symbol));
        }
    }
    leaves.sort_unstable();
    loop {
        let mut lengths = [0; N];
        let mut longest = 0;
        for ((_, symbol), depth) in leaves.iter().zip(depths(&leaves)) {
            // A single symbol is the root of the tree, but its code needs a bit too.
            lengths[*symbol] = depth.max(1);
            longest = longest.max(depth);
        }
        if longest <= limit {
            return codes(&lengths);
        }
        // Smaller counts differ less, so the tree gets flatter.
        for (count, _) in &mut leaves {
            *count = count.div_ceil(2);
        }
    }
}

/// Builds a Huffman tree and returns the depth of its nodes, first of the leaves. The counts of the leaves have
/// to be sorted.
fn depths(leaves: &[(u32, usize)]) -> Vec<u32> {
    let mut counts = Vec::with_capacity(2 * leaves.len());
    for (count, _) in leaves {
        counts.push(*count);
    }
    let mut parents = vec![0; 2 * leaves.len()];
    // Each step joins the two smallest nodes that have no parent. The counts of the leaves increase, and so
    // do those of the joined nodes, so the smallest one is the next of either.
    let mut leaf = 0;
    let mut joined = leaves.len();
    for parent in leaves.len()..2 * leaves.len() - 1 {
        let mut sum = 0;
        for _ in 0..2 {
            let is_leaf =
                leaf < leaves.len() && (joined == parent || counts[leaf] <= counts[joined]);
            let smallest = if is_leaf { &mut leaf } else { &mut joined };
            sum += counts[*smallest];
            parents[*smallest] = parent;
            *smallest += 1;
        }
        counts.push(sum);
    }
    // The last node is the root, and every parent comes after its children.
    let mut depths = vec![0; counts.len()];
    for node in (0..counts.len() - 1).rev() {
        depths[node] = depths[parents[node]] + 1;
    }
    depths
}

/// Returns the codes with these lengths. DEFLATE stores only the lengths, so a decoder does the same.
pub(super) fn codes<const N: usize>(lengths: &[u32; N]) -> [Code; N] {
    let mut counts = [0; 16];
    for length in lengths {
        counts[*length as usize] += 1;
    }
    counts[0] = 0;
    // The codes of one length are consecutive numbers, after the shorter codes with zeros at their end.
    let mut next = [0u32; 16];
    for length in 1..16 {
        next[length] = (next[length - 1] + counts[length - 1]) * 2;
    }
    let mut codes = [Code::default(); N];
    for (code, length) in codes.iter_mut().zip(lengths) {
        if *length > 0 {
            let next = &mut next[*length as usize];
            // DEFLATE stores the highest bit of a code first.
            code.bits = next.reverse_bits() >> (32 - length);
            code.length = *length;
            *next += 1;
        }
    }
    codes
}

#[cfg(test)]
mod tests {
    use super::fitting_codes;

    #[test]
    fn codes_stay_below_the_limit() {
        // With these counts, each step of the tree joins one leaf with all the leaves before it.
        let counts = [1, 1, 1, 3, 4, 7, 11, 18, 29, 47];
        let lengths = |limit| fitting_codes(&counts, limit).map(|code| code.length);
        assert_eq!(lengths(9), [9, 9, 8, 7, 6, 5, 4, 3, 2, 1]);
        assert_eq!(lengths(8), [5, 5, 5, 5, 4, 4, 3, 3, 2, 2]);
        assert_eq!(lengths(4), [4, 4, 4, 4, 4, 4, 3, 3, 3, 2]);
    }
}
