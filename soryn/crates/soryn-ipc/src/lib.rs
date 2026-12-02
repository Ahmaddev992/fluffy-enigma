//! SORYN IPC — the interop layer itself.
//!
//! One job per channel (spec, "The Interop Layer"):
//! - **C ABI** ([`abi`]) — in-process calls between core, native kernels, and
//!   the automation host. No cross-process calls, nothing that can block.
//! - **gRPC control plane** ([`control`]) — lifecycle, capability
//!   negotiation, and the shm handshake. Bulk buffers never flow here.
//! - **Shared memory** — stage 1; nothing in this crate maps a region yet.
//!
//! The generated protobuf/tonic code is committed under [`controlpb`] so
//! builds never require `protoc`; regenerate it only when the `.proto`
//! changes (see `proto/soryn.control.v1.proto` for the versioning rules).

pub mod abi;
pub mod control;
pub mod controlpb;

pub use abi::{abi_compatible, Channel, IpcError, ABI_VERSION};
pub use control::{ControlState, PROTO_VERSION};
