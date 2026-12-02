/*
 * soryn/native.h — SORYN native-kernel C ABI, single source of truth.
 *
 * Included by the C++ probe objects; NASM kernels mirror
 * SORYN_NATIVE_ABI_VERSION directly (see native/kernels/hash/
 * abi_probe_win64.asm), and the Rust mirror is kept honest by
 * crates/soryn-native/tests/abi_version.rs. ABI v1 is frozen: new
 * capabilities arrive as new exports, never as signature changes.
 */

#ifndef SORYN_NATIVE_H
#define SORYN_NATIVE_H

#define SORYN_NATIVE_ABI_VERSION 1u

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* FNV-1a 64-bit over a byte buffer. */
uint64_t soryn_fnv1a64_avx2(const uint8_t *data, size_t len);

/* D2 kernels — each pairs with a scalar oracle in crates/soryn-native/src.
 * Every export is additive: ABI v1 signatures are frozen. */

/* Chunked xxhash-style 64-bit mixer (hash.rs oracle). */
uint64_t soryn_chunk_hash64_avx2(const uint8_t *data, size_t len);

/* Whitespace-delimited token-start scan (text.rs oracle): writes at most
 * `cap` token-start offsets to `out`, returns the number written. */
size_t soryn_scan_tokens_avx2(const uint8_t *data, size_t len,
                              uint32_t *out, size_t cap);

/* Fixed-order f32 dot product (search.rs oracle defines the summation
 * contract); returns in xmm0 for both ABIs. */
float soryn_dot_f32_avx2(const float *a, const float *b, size_t n);

/* ABI-version probe embedded in every kernel object. */
unsigned soryn_abi_version_probe(void);

#ifdef __cplusplus
}
#endif

#endif /* SORYN_NATIVE_H */
