//! How many bytes each kind of number in a model file takes.

/// The bytes that `numbers` numbers of `kind` take when they are stored in rows of `row`, or none
/// for a kind that isn't known, a row that isn't whole blocks, or a size no file can have.
pub(super) fn tensor_bytes(kind: u32, row: u64, numbers: u64) -> Option<u64> {
    let (block_numbers, block_bytes) = block(kind)?;
    if !row.is_multiple_of(block_numbers) {
        return None;
    }
    (numbers / block_numbers).checked_mul(block_bytes)
}

/// How many numbers one block of `kind` holds, and its size in bytes. A quantized kind packs a
/// group of numbers together with their scale. The list is llama.cpp's, from `ggml.h`.
fn block(kind: u32) -> Option<(u64, u64)> {
    Some(match kind {
        // F32 and I32.
        0 | 26 => (1, 4),
        // F16, I16 and BF16.
        1 | 25 | 30 => (1, 2),
        // I64 and F64.
        27 | 28 => (1, 8),
        // I8 and F8_E4M3.
        24 | 43 => (1, 1),
        // Q4_0 and IQ4_NL.
        2 | 20 => (32, 18),
        // Q4_1.
        3 => (32, 20),
        // Q5_0.
        6 => (32, 22),
        // Q5_1.
        7 => (32, 24),
        // Q8_0.
        8 => (32, 34),
        // Q8_1.
        9 => (32, 36),
        // Q2_K.
        10 => (256, 84),
        // Q3_K and IQ3_S.
        11 | 21 => (256, 110),
        // Q4_K.
        12 => (256, 144),
        // Q5_K.
        13 => (256, 176),
        // Q6_K.
        14 => (256, 210),
        // Q8_K.
        15 => (256, 292),
        // IQ2_XXS and TQ2_0.
        16 | 35 => (256, 66),
        // IQ2_XS.
        17 => (256, 74),
        // IQ3_XXS.
        18 => (256, 98),
        // IQ1_S.
        19 => (256, 50),
        // IQ2_S.
        22 => (256, 82),
        // IQ4_XS.
        23 => (256, 136),
        // IQ1_M.
        29 => (256, 56),
        // TQ1_0.
        34 => (256, 54),
        // MXFP4.
        39 => (32, 17),
        // NVFP4.
        40 => (64, 36),
        // Q1_0.
        41 => (128, 18),
        // Q2_0.
        42 => (64, 18),
        // PTQ1_0.
        143 => (128, 28),
        _ => return None,
    })
}
