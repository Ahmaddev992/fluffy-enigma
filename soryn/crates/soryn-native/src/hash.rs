//! FNV-1a 64-bit hash: scalar reference plus the NASM-dispatch seam.
//!
//! The scalar implementation is the correctness baseline (spec stage 1:
//! "scalar implementations are the correctness baseline"); the NASM kernel
//! in `native/kernels/hash/` must match it bitwise, verified in D2.

/// ABI contract version for the kernel skeleton. Mirrors the
/// `SORYN_NATIVE_ABI_VERSION` in `native/include/soryn/native.h`.
pub const KERNEL_ABI_VERSION: u32 = 1;

/// FNV-1a 64-bit, byte-at-a-time. This is the reference every accelerated
/// variant is differentially tested against.
pub fn fnv1a64(data: &[u8]) -> u64 {
    // Offsets/basis from the FNV-1a reference parameters.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in data {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference vectors computed independently for this crate's tests.
    #[test]
    fn matches_reference_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"abc"), 0xe71f_a219_0541_574b);
        assert_eq!(fnv1a64(b"soryn"), 0x7f75_5e60_a672_5534);
    }
}
