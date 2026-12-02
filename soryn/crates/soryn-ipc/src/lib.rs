//! SORYN IPC — the interop layer itself.
//!
//! One job per channel (spec, "The Interop Layer"):
//! - **C ABI** ([`abi`]) — in-process calls between core, native kernels, and
//!   the automation host. No cross-process calls, nothing that can block.
//! - **gRPC control plane** ([`control`]) — lifecycle, capability
//!   negotiation, and the shm handshake. Bulk buffers never flow here.
//! - **Shared memory** ([`shm`]) — stage 1: one cross-process SPSC ring
//!   per channel behind the `OpenChannel` grant, with epoch/generation
//!   stamps, a producer heartbeat, and per-stream backpressure.
//!
//! The generated protobuf/tonic code is committed under [`controlpb`] so
//! builds never require `protoc`; regenerate it only when the `.proto`
//! changes (see `proto/soryn.control.v1.proto` for the versioning rules).

pub mod abi;
pub mod control;
pub mod controlpb;
pub mod labpb;
pub mod shm;

pub use abi::{abi_compatible, register_call_handler, CallHandler, Channel, IpcError, ABI_VERSION};
pub use control::{ControlState, PROTO_VERSION};
pub use shm::{RingConsumer, RingCore, RingPolicy, RingProducer, ShmMapping, ZeroCopyFrame};
