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

/* FNV-1a 64-bit over a byte buffer (D1 skeleton; SIMD body lands in D2). */
uint64_t soryn_fnv1a64_avx2(const uint8_t *data, size_t len);

/* ABI-version probe embedded in every kernel object. */
unsigned soryn_abi_version_probe(void);

#ifdef __cplusplus
}
#endif

#endif /* SORYN_NATIVE_H */
