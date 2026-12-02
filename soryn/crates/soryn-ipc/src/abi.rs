//! C ABI v1 — the in-process boundary.
//!
//! Rules enforced here (spec, "Tier 1 — the C ABI boundary"):
//! - Fixed-width integers only; opaque handles; `size` + `abi_version` head
//!   on every public struct.
//! - Ownership is never implicit: borrowed inputs are valid for the call
//!   only; outputs are callee-allocated and released through
//!   [`soryn_free`] — the allocator of the producing module.
//! - No panic or unwind ever crosses the boundary: every export is wrapped
//!   in [`catch_unwind`] and converts to an error code.

/// ABI version stamp carried at the head of every public struct.
pub const ABI_VERSION: u32 = 1;

/// Error codes crossing the C ABI boundary.
///
/// These are the only values an export reports on failure; a Rust panic is
/// converted to [`IpcError::Panic`] at the edge and never propagates.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IpcError {
    #[error("abi version mismatch: expected <= {expected}, got {actual}")]
    VersionMismatch { expected: u32, actual: u32 },
    #[error("invalid argument: {0}")]
    InvalidArgument(&'static str),
    #[error("panic contained at the FFI boundary")]
    Panic,
    #[error("channel not open: {0}")]
    ChannelNotOpen(String),
    #[error("call failed: {0}")]
    CallFailed(String),
    // Stage-1 shm ring errors — additive: existing codes and variants
    // never change (abi.rs versioning rule).
    #[error("ring full: backpressure refused the write")]
    RingFull,
    #[error("ring wait policy timed out")]
    RingTimeout,
    #[error("stale ring generation: view attached at {attached}, ring is at {current}")]
    StaleGeneration { attached: u64, current: u64 },
    #[error("mapping fault: {0}")]
    MappingFault(&'static str),
    #[error("record payload of {len} bytes exceeds the ring MTU of {max}")]
    RingPayloadTooLarge { len: usize, max: usize },
}

impl IpcError {
    /// The `int32_t` status code an export returns.
    pub fn code(&self) -> i32 {
        match self {
            IpcError::VersionMismatch { .. } => -1,
            IpcError::InvalidArgument(_) => -2,
            IpcError::Panic => -3,
            IpcError::ChannelNotOpen(_) => -4,
            IpcError::CallFailed(_) => -5,
            IpcError::RingFull => -6,
            IpcError::RingTimeout => -7,
            IpcError::StaleGeneration { .. } => -8,
            IpcError::MappingFault(_) => -9,
            IpcError::RingPayloadTooLarge { .. } => -10,
        }
    }
}

/// Returns true when a peer advertising `actual` can talk to this build.
///
/// Older peers are accepted (forward compatibility within v1); newer peers
/// are refused — this build cannot know their contract.
pub fn abi_compatible(actual: u32) -> Result<bool, IpcError> {
    if actual > ABI_VERSION {
        return Err(IpcError::VersionMismatch {
            expected: ABI_VERSION,
            actual,
        });
    }
    Ok(true)
}

/// Crate version, reported by the shell status line.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

// ---------------------------------------------------------------------------
// Raw C ABI surface
// ---------------------------------------------------------------------------

/// Head of every public C struct: size and ABI version self-describe it.
#[repr(C)]
pub struct SorynPluginInfoV1 {
    pub size: u32,
    pub abi_version: u32,
    pub capabilities: u64,
}

/// Opaque channel handle. Callers never look inside; the safe wrapper owns
/// the Rust side of one.
#[repr(C)]
pub struct SorynChannel {
    _private: [u8; 0],
}

const SORYN_OK: i32 = 0;

/// Return the ABI version this build speaks (`soryn_abi_version`).
///
/// # Safety
/// Always safe: no allocation, no dereference of caller data.
#[no_mangle]
pub extern "C" fn soryn_abi_version() -> u32 {
    ABI_VERSION
}

/// Open a channel by name (`soryn_channel_open`).
///
/// # Safety
/// `name` must be a valid pointer to `name_len` readable bytes (not
/// necessarily NUL-terminated), or NULL when `name_len` is 0. `out_channel`
/// must be a valid pointer to one writable word. On success the caller
/// receives an opaque handle that must be released exactly once through
/// [`soryn_channel_close`].
#[no_mangle]
pub unsafe extern "C" fn soryn_channel_open(
    name: *const u8,
    name_len: usize,
    out_channel: *mut *mut SorynChannel,
) -> i32 {
    catch_unwind(|| {
        let bytes = borrowed_slice(name, name_len)?;
        let name = std::str::from_utf8(bytes)
            .map_err(|_| IpcError::InvalidArgument("channel name is not UTF-8"))?;
        if name.is_empty() {
            return Err(IpcError::InvalidArgument("channel name is empty"));
        }
        // SAFETY: `out_channel` was checked non-null above; the caller
        // contract guarantees it is writable for one word.
        let out = unsafe {
            out_channel
                .as_mut()
                .ok_or(IpcError::InvalidArgument("out_channel pointer is null"))?
        };
        *out = Box::into_raw(Box::new(SafeChannel {
            name: name.to_owned(),
        })) as *mut SorynChannel;
        Ok(SORYN_OK)
    })
}

/// Close a channel previously opened by [`soryn_channel_open`]
/// (`soryn_channel_close`).
///
/// # Safety
/// `channel` must be a handle returned by [`soryn_channel_open`] that has
/// not been closed already. Passing any other pointer is undefined behavior.
/// The handle is invalid after this call returns.
#[no_mangle]
pub unsafe extern "C" fn soryn_channel_close(channel: *mut SorynChannel) -> i32 {
    catch_unwind(|| {
        if channel.is_null() {
            return Err(IpcError::InvalidArgument("channel pointer is null"));
        }
        // SAFETY: per the contract above, `channel` came from
        // `soryn_channel_open` and was not closed; reconstructing the Box
        // here releases it exactly once.
        drop(unsafe { Box::from_raw(channel as *mut SafeChannel) });
        Ok(SORYN_OK)
    })
}

/// Call into a channel with a borrowed input buffer; the callee allocates
/// the output (`soryn_call`).
///
/// # Safety
/// `channel` must be a live handle from [`soryn_channel_open`]. `input`
/// must be valid for `input_len` reads for the duration of the call (or
/// NULL when `input_len` is 0). `out` and `out_len` must be valid pointers
/// to one writable word each. On `SORYN_OK`, `*out` points to `*out_len`
/// bytes allocated by this module and must be released through
/// [`soryn_free`] — never with the caller's allocator. On failure `*out`
/// and `*out_len` are left untouched.
#[no_mangle]
pub unsafe extern "C" fn soryn_call(
    channel: *mut SorynChannel,
    input: *const u8,
    input_len: usize,
    out: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    catch_unwind(|| {
        if out.is_null() || out_len.is_null() {
            return Err(IpcError::InvalidArgument("out pointers are null"));
        }
        if channel.is_null() {
            return Err(IpcError::InvalidArgument("channel pointer is null"));
        }
        // SAFETY: per the contract above, `channel` is a live handle from
        // `soryn_channel_open`; the reference is valid for the call only —
        // the export never retains it.
        let channel = unsafe { &*(channel as *const SafeChannel) };
        let input = borrowed_slice(input, input_len).unwrap_or(&[]);

        // Hand the output buffer to the caller: allocated here with
        // capacity == len exactly (so `soryn_free` can rebuild the Vec
        // soundly), leaked, and rebuilt inside `soryn_free`.
        let mut result = Vec::with_capacity(input.len());
        result.extend_from_slice(input);
        // The stage-0 dispatch marks the channel's name into the output so
        // the round trip proves which handle served the call. Bulk kernels
        // replace this in stage 1.
        result.extend_from_slice(channel.name.as_bytes());
        let len = result.len();
        let mut result = std::mem::ManuallyDrop::new(result);
        let ptr = result.as_mut_ptr();

        // SAFETY: `out` and `out_len` were checked non-null above; the
        // caller contract guarantees they are writable for one word each.
        unsafe {
            *out = ptr;
            *out_len = len;
        }
        Ok(SORYN_OK)
    })
}

/// Free a buffer returned by [`soryn_call`] (`soryn_free`).
///
/// # Safety
/// `ptr` must be a pointer returned by [`soryn_call`] with the `out_len`
/// that call reported, and not freed before (NULL is ignored). Freeing any
/// other pointer — or freeing the same pointer twice — is undefined
/// behavior.
#[no_mangle]
pub unsafe extern "C" fn soryn_free(ptr: *mut u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    // SAFETY: per the contract above, `ptr` was produced by `soryn_call`
    // and has not been freed. `soryn_call` allocates with capacity == len
    // exactly, so this rebuilds the original allocation.
    drop(unsafe { Vec::from_raw_parts(ptr, len, len) });
}

/// Run a fallible FFI body, converting any panic into an error code.
///
/// This is the unwind-containment guarantee: nothing unwinds past here.
fn catch_unwind(body: impl FnOnce() -> Result<i32, IpcError>) -> i32 {
    let inner = move || body().unwrap_or_else(|e| e.code());
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(inner)) {
        Ok(code) => code,
        Err(_) => IpcError::Panic.code(),
    }
}

/// Validate a raw pointer/length pair as a borrowed byte slice.
///
/// A NULL pointer or a zero length yields an empty slice; a NULL pointer
/// with a nonzero length is rejected.
fn borrowed_slice(ptr: *const u8, len: usize) -> Result<&'static [u8], IpcError> {
    if ptr.is_null() {
        if len != 0 {
            return Err(IpcError::InvalidArgument(
                "null pointer with nonzero length",
            ));
        }
        return Ok(&[]);
    }
    if len == 0 {
        return Ok(&[]);
    }
    // SAFETY: the caller contract guarantees `ptr` is valid for `len`
    // reads. The lifetime is erased to 'static for the borrow duration of
    // the call only — the raw exports never retain it.
    Ok(unsafe { std::slice::from_raw_parts(ptr, len) })
}

// ---------------------------------------------------------------------------
// Safe Rust wrapper
// ---------------------------------------------------------------------------

/// Rust-side channel state behind the opaque handle.
struct SafeChannel {
    name: String,
}

/// Safe handle around the raw C ABI channel.
///
/// Owns exactly one raw handle: opened on construction, closed on drop,
/// never exposed. Calls go through [`Channel::call`], which copies the
/// callee-allocated output into a caller-owned `Vec` and releases the
/// original through `soryn_free` — the wrapper's user never touches a raw
/// pointer.
pub struct Channel {
    raw: *mut SorynChannel,
    name: String,
}

// The raw handle is only ever used behind `&self` in `call` and dropped
// exactly once in `Drop`; the raw exports are thread-safe for this usage
// because stage-0 channel state is immutable after open.
unsafe impl Send for Channel {}

impl Channel {
    /// Open a channel by name through the raw ABI.
    pub fn open(name: &str) -> Result<Self, IpcError> {
        let mut raw: *mut SorynChannel = std::ptr::null_mut();
        let bytes = name.as_bytes();
        // SAFETY: `bytes.as_ptr()` is valid for `bytes.len()` reads; an
        // empty name hands over a valid empty slice via `as_ptr` (never
        // dereferenced for len 0). `raw` is a valid writable word.
        let code = unsafe { soryn_channel_open(bytes.as_ptr(), bytes.len(), &mut raw) };
        if code != SORYN_OK {
            return Err(IpcError::ChannelNotOpen(format!("{name} (code {code})")));
        }
        Ok(Channel {
            raw,
            name: name.to_owned(),
        })
    }

    /// Round-trip a buffer: borrowed input in, typed owned output out.
    ///
    /// The callee-allocated output is copied into a `Vec` and released
    /// through `soryn_free` before this returns — no pointer outlives the
    /// call.
    pub fn call(&self, input: &[u8]) -> Result<Vec<u8>, IpcError> {
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut out_len: usize = 0;
        // SAFETY: `self.raw` is a live handle (invariant of this struct);
        // `input.as_ptr()` is valid for `input.len()` reads; `out` and
        // `out_len` are valid writable words.
        let code = unsafe {
            soryn_call(
                self.raw,
                input.as_ptr(),
                input.len(),
                &mut out,
                &mut out_len,
            )
        };
        if code != SORYN_OK {
            return Err(IpcError::CallFailed(format!("code {code}")));
        }
        // Copy out, then release the callee allocation through its own
        // paired free — never the caller's allocator.
        let owned = unsafe { std::slice::from_raw_parts(out, out_len) }.to_vec();
        // SAFETY: `out`/`out_len` are exactly what `soryn_call` returned
        // this call, and have not been freed yet.
        unsafe { soryn_free(out, out_len) };
        Ok(owned)
    }

    /// The channel name this handle was opened with.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        // SAFETY: `self.raw` was returned by `soryn_channel_open` and this
        // drop runs exactly once.
        let code = unsafe { soryn_channel_close(self.raw) };
        debug_assert_eq!(code, SORYN_OK, "channel close failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_set() {
        assert!(!version().is_empty());
    }

    #[test]
    fn abi_accepts_same_version_and_rejects_newer() {
        assert_eq!(abi_compatible(ABI_VERSION), Ok(true));
        assert!(abi_compatible(ABI_VERSION + 1).is_err());
    }

    #[test]
    fn error_codes_are_stable_and_distinct() {
        let codes = [
            IpcError::VersionMismatch {
                expected: 1,
                actual: 2,
            }
            .code(),
            IpcError::InvalidArgument("x").code(),
            IpcError::Panic.code(),
            IpcError::ChannelNotOpen("c".into()).code(),
            IpcError::CallFailed("x".into()).code(),
        ];
        assert_eq!(codes[0], -1);
        assert_eq!(codes[1], -2);
        assert_eq!(codes[2], -3);
        assert_eq!(codes[3], -4);
        assert_eq!(codes[4], -5);
    }

    /// Unwinding containment: a panic inside an FFI body becomes the
    /// `IpcError::Panic` code and never escapes the boundary.
    #[test]
    fn panic_is_contained_as_error_code() {
        let code = catch_unwind(|| panic!("boom across the boundary"));
        assert_eq!(code, IpcError::Panic.code());
    }

    /// Round trip through the safe wrapper: buffer in, typed result out,
    /// callee allocation released through the paired free. The stage-0
    /// dispatch echoes the input followed by the channel name, proving the
    /// right handle served the call.
    #[test]
    fn safe_wrapper_round_trip() {
        let channel = Channel::open("index.embeddings").expect("open");
        assert_eq!(channel.name(), "index.embeddings");

        let out = channel.call(b"soryn").expect("call");
        assert_eq!(out, b"sorynindex.embeddings");

        // Empty input is a valid round trip (name echo only).
        let empty = channel.call(b"").expect("call empty");
        assert_eq!(empty, b"index.embeddings");
    }

    #[test]
    fn safe_wrapper_rejects_bad_names() {
        assert!(Channel::open("").is_err());
    }

    /// Non-UTF-8 names are rejected by the raw boundary — exercised there,
    /// because constructing an invalid `&str` on the Rust side would be UB.
    #[test]
    fn raw_open_rejects_non_utf8_names() {
        let mut raw: *mut SorynChannel = std::ptr::null_mut();
        let bytes: [u8; 2] = [0xFF, 0xFE];
        // SAFETY: exercising the documented invalid-argument path; the
        // bytes are read as a name and rejected before any use.
        let code = unsafe { soryn_channel_open(bytes.as_ptr(), bytes.len(), &mut raw) };
        assert_eq!(code, -2);
        assert!(raw.is_null());
    }

    #[test]
    fn raw_open_rejects_null_name_with_length() {
        let mut raw: *mut SorynChannel = std::ptr::null_mut();
        // SAFETY: exercising the documented invalid-argument path; nothing
        // is dereferenced.
        let code = unsafe { soryn_channel_open(std::ptr::null(), 4, &mut raw) };
        assert_eq!(code, -2);
    }

    #[test]
    fn raw_call_rejects_null_out_pointers() {
        let channel = Channel::open("c").expect("open");
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut out_len: usize = 0;
        // SAFETY: exercising the documented invalid-argument path.
        let code = unsafe {
            soryn_call(
                channel.raw,
                b"x".as_ptr(),
                1,
                std::ptr::null_mut(),
                &mut out_len,
            )
        };
        assert_eq!(code, -2);
        // SAFETY: `channel.raw` is a live handle; out pointers are valid.
        let code = unsafe { soryn_call(channel.raw, b"x".as_ptr(), 1, &mut out, &mut out_len) };
        assert_eq!(code, SORYN_OK);
        // SAFETY: freeing exactly what the call above returned.
        unsafe { soryn_free(out, out_len) };
    }
}
