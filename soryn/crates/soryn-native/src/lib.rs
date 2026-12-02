//! SORYN native kernel host.
//!
//! Scalar fallbacks live here in pure Rust; hand-written NASM kernels from
//! `native/kernels/` are compiled by `build.rs` behind the `simd-nasm`
//! feature and dispatched to at runtime when present. The scalar path is
//! always built — `cargo build --workspace` never requires NASM.

mod hash;

pub use hash::{fnv1a64, KERNEL_ABI_VERSION};
