//! Build script for `soryn-native`.
//!
//! NASM assembly is compiled by invoking `nasm` directly — never the `cc`
//! crate's asm path, which does not expose the object-format control the
//! MSVC/MinGW split needs. The default build is offline-safe: nothing here
//! shells out unless the `simd-nasm` feature is enabled.

use std::path::PathBuf;

fn main() {
    use std::env;

    println!("cargo:rerun-if-changed=build.rs");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR set by cargo"));

    #[cfg(feature = "simd-nasm")]
    compile_nasm_kernels(&out_dir);

    #[cfg(not(feature = "simd-nasm"))]
    let _ = &out_dir;
}

/// Compile each NASM kernel for the target's object format.
///
/// Format follows the ABI family split:
/// - `windows-msvc` / `windows-gnu` → Win64 COFF (`-f win64`)
/// - `apple` → Mach-O64
/// - everything else → ELF64
///
/// Link wiring (static archive per family) lands with the D2 kernels; D1
/// proves the assemble-inside-cargo path on every CI family.
#[cfg(feature = "simd-nasm")]
fn compile_nasm_kernels(out_dir: &PathBuf) {
    use std::env;
    use std::process::Command;

    let env_target = env::var("TARGET").expect("TARGET set by cargo");
    let target: &str = &env_target;
    let (format, ext) = if target.contains("windows") {
        ("win64", "obj")
    } else if target.contains("apple") {
        ("macho64", "o")
    } else {
        ("elf64", "o")
    };

    println!("cargo:rerun-if-changed=../../native/kernels");
    println!("cargo:rerun-if-changed=../../native/include");

    let src = PathBuf::from("../../native/kernels/hash/fnv1a64_avx2.asm");
    let obj = out_dir.join(format!("fnv1a64_avx2.{ext}"));
    let status = Command::new("nasm")
        .arg("-f")
        .arg(format)
        .arg("-I")
        .arg("../../native/include/")
        .arg(&src)
        .arg("-o")
        .arg(&obj)
        .status()
        .unwrap_or_else(|e| {
            panic!("nasm not found (feature simd-nasm requires NASM on PATH): {e}")
        });
    if !status.success() {
        panic!("nasm failed for fnv1a64_avx2");
    }
}
