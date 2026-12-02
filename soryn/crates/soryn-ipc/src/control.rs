//! gRPC control plane (tier 2) — generated types plus the stage-0 service.
//!
//! The control plane owns lifecycle, capability negotiation, and (in stage 1)
//! the shared-memory handshake. It never carries bulk buffers. Nothing maps
//! a region without an `OpenChannel` grant — the grant shape is fixed here
//! so the contract does not change when shm lands.

use crate::abi::{IpcError, ABI_VERSION};
use crate::controlpb::{
    channel_manager_server::ChannelManager, rpc_server::Rpc, CallRequest, CallResponse,
    CloseChannelRequest, CloseChannelResponse, GetCapabilitiesRequest, GetCapabilitiesResponse,
    HandshakeRequest, HandshakeResponse, OpenChannelRequest, OpenChannelResponse,
};
use std::collections::HashMap;
use std::sync::Mutex;
use tonic::{Request, Response, Status};

/// Protocol version of the `soryn.control.v1` package.
pub const PROTO_VERSION: u32 = 1;

/// What a peer must present before any channel is granted.
///
/// The handshake is the gate: a peer that cannot agree on versions gets a
/// structured refusal (`Status::failed_precondition`), not a protocol error
/// mid-stream.
#[derive(Debug, Clone)]
pub struct PeerIdentity {
    pub abi_version: u32,
    pub proto_version: u32,
    pub client_name: String,
}

/// Stage-0 control-plane state: peers that completed the handshake, and the
/// channel grants issued to them.
#[derive(Debug, Default)]
pub struct ControlState {
    peers: Mutex<HashMap<String, PeerIdentity>>,
    channels: Mutex<HashMap<String, ChannelGrant>>,
}

/// A granted channel. Shared memory itself is stage 1; the grant records the
/// geometry the ring will use so the contract is exercised from day one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelGrant {
    pub mapping_name: String,
    pub mapping_size: u64,
    pub slot_size: u32,
    pub ring_layout_version: u32,
    pub channel_token: Vec<u8>,
}

/// Errors the control plane reports as structured gRPC statuses.
#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    #[error("handshake required before this call")]
    HandshakeRequired,
    #[error("abi version mismatch: expected <= {expected}, got {actual}")]
    VersionMismatch { expected: u32, actual: u32 },
    #[error("channel {name} is already open")]
    ChannelAlreadyOpen { name: String },
    #[error("channel {name} is not open")]
    ChannelNotOpen { name: String },
    #[error("channel token does not match the grant")]
    TokenMismatch,
}

impl ControlError {
    /// Map to the tonic status the contract promises.
    pub fn to_status(&self) -> Status {
        match self {
            ControlError::HandshakeRequired => Status::failed_precondition(self.to_string()),
            ControlError::VersionMismatch { .. } => Status::failed_precondition(self.to_string()),
            ControlError::ChannelAlreadyOpen { .. } => Status::already_exists(self.to_string()),
            ControlError::ChannelNotOpen { .. } => Status::not_found(self.to_string()),
            ControlError::TokenMismatch => Status::permission_denied(self.to_string()),
        }
    }
}

impl From<ControlError> for Status {
    fn from(e: ControlError) -> Status {
        e.to_status()
    }
}

impl ControlState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a peer after a successful version exchange.
    ///
    /// Pure state transition, separated from the gRPC layer so it is
    /// testable without a transport.
    pub fn register_peer(&self, peer: PeerIdentity) -> Result<(), ControlError> {
        if peer.abi_version > ABI_VERSION {
            return Err(ControlError::VersionMismatch {
                expected: ABI_VERSION,
                actual: peer.abi_version,
            });
        }
        if peer.proto_version != PROTO_VERSION {
            return Err(ControlError::VersionMismatch {
                expected: PROTO_VERSION,
                actual: peer.proto_version,
            });
        }
        self.peers
            .lock()
            .expect("peer registry poisoned")
            .insert(peer.client_name.clone(), peer);
        Ok(())
    }

    /// Whether a peer has completed the handshake.
    pub fn peer_registered(&self, client_name: &str) -> bool {
        self.peers
            .lock()
            .expect("peer registry poisoned")
            .contains_key(client_name)
    }

    /// Issue a channel grant. The token is derived from the channel name and
    /// a per-process counter — stage 0 has no crypto requirement; the token
    /// is an opaque handle, not a secret.
    pub fn open_channel(
        &self,
        client_name: &str,
        name: &str,
        min_capacity: u64,
    ) -> Result<ChannelGrant, ControlError> {
        if !self.peer_registered(client_name) {
            return Err(ControlError::HandshakeRequired);
        }
        if name.is_empty() {
            return Err(ControlError::ChannelNotOpen {
                name: name.to_owned(),
            });
        }
        let mut channels = self.channels.lock().expect("channel table poisoned");
        if channels.contains_key(name) {
            return Err(ControlError::ChannelAlreadyOpen {
                name: name.to_owned(),
            });
        }
        let grant = ChannelGrant {
            mapping_name: format!("soryn::{name}"),
            mapping_size: min_capacity.max(1),
            slot_size: 4096,
            ring_layout_version: 1,
            channel_token: ChannelGrant::token_for(name),
        };
        channels.insert(name.to_owned(), grant.clone());
        Ok(grant)
    }

    /// Release a channel grant; the token must match.
    pub fn close_channel(&self, name: &str, channel_token: &[u8]) -> Result<(), ControlError> {
        let mut channels = self.channels.lock().expect("channel table poisoned");
        match channels.get(name) {
            Some(grant) if grant.channel_token == channel_token => {
                channels.remove(name);
                Ok(())
            }
            Some(_) => Err(ControlError::TokenMismatch),
            None => Err(ControlError::ChannelNotOpen {
                name: name.to_owned(),
            }),
        }
    }

    /// The grant for an open channel, if any.
    pub fn channel(&self, name: &str) -> Option<ChannelGrant> {
        self.channels
            .lock()
            .expect("channel table poisoned")
            .get(name)
            .cloned()
    }
}

impl ChannelGrant {
    fn token_for(name: &str) -> Vec<u8> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        format!("{name}#{n}").into_bytes()
    }
}

/// gRPC service: version exchange and channel lifecycle.
pub struct ChannelManagerService {
    state: std::sync::Arc<ControlState>,
    server_name: String,
}

impl ChannelManagerService {
    pub fn new(state: std::sync::Arc<ControlState>, server_name: impl Into<String>) -> Self {
        ChannelManagerService {
            state,
            server_name: server_name.into(),
        }
    }
}

#[tonic::async_trait]
impl ChannelManager for ChannelManagerService {
    async fn handshake(
        &self,
        request: Request<HandshakeRequest>,
    ) -> Result<Response<HandshakeResponse>, Status> {
        let req = request.into_inner();
        let peer = PeerIdentity {
            abi_version: req.abi_version,
            proto_version: req.proto_version,
            client_name: req.client_name,
        };
        self.state.register_peer(peer)?;
        Ok(Response::new(HandshakeResponse {
            abi_version: ABI_VERSION,
            proto_version: PROTO_VERSION,
            server_name: self.server_name.clone(),
        }))
    }

    async fn open_channel(
        &self,
        request: Request<OpenChannelRequest>,
    ) -> Result<Response<OpenChannelResponse>, Status> {
        let req = request.into_inner();
        let grant = self
            .state
            .open_channel(&req.client_name, &req.name, req.min_capacity)?;
        Ok(Response::new(OpenChannelResponse {
            mapping_name: grant.mapping_name,
            mapping_size: grant.mapping_size,
            slot_size: grant.slot_size,
            ring_layout_version: grant.ring_layout_version,
            channel_token: grant.channel_token,
        }))
    }

    async fn close_channel(
        &self,
        request: Request<CloseChannelRequest>,
    ) -> Result<Response<CloseChannelResponse>, Status> {
        let req = request.into_inner();
        self.state.close_channel(&req.name, &req.channel_token)?;
        Ok(Response::new(CloseChannelResponse {}))
    }

    async fn get_capabilities(
        &self,
        _request: Request<GetCapabilitiesRequest>,
    ) -> Result<Response<GetCapabilitiesResponse>, Status> {
        Ok(Response::new(GetCapabilitiesResponse {
            // Stage-0 capability bitmask: control plane only. Bits are owned
            // by the capability registry in soryn-core once it consumes this.
            capabilities: 0,
        }))
    }
}

/// gRPC service: single request/response calls at control rate.
#[derive(Default)]
pub struct RpcService {
    state: std::sync::Arc<ControlState>,
}

impl RpcService {
    pub fn new(state: std::sync::Arc<ControlState>) -> Self {
        RpcService { state }
    }
}

#[tonic::async_trait]
impl Rpc for RpcService {
    async fn call(&self, request: Request<CallRequest>) -> Result<Response<CallResponse>, Status> {
        let req = request.into_inner();
        // Bulk data never flows here — that is the channel rule. A payload
        // over the slot size is a design bug, refused loudly.
        const MAX_CONTROL_PAYLOAD: usize = 4096;
        if req.payload.len() > MAX_CONTROL_PAYLOAD {
            return Err(Status::invalid_argument(format!(
                "payload of {} bytes exceeds the control-plane budget of {MAX_CONTROL_PAYLOAD}",
                req.payload.len()
            )));
        }
        if self.state.channel(&req.channel).is_none() {
            return Err(ControlError::ChannelNotOpen { name: req.channel }.to_status());
        }
        // Stage-0 echo: the kernel dispatch replaces this in stage 1.
        Ok(Response::new(CallResponse {
            payload: req.payload,
        }))
    }
}

impl IpcError {
    /// Bridge an ABI-layer error into the control plane's error type.
    pub fn into_control(self) -> ControlError {
        match self {
            IpcError::VersionMismatch { expected, actual } => {
                ControlError::VersionMismatch { expected, actual }
            }
            IpcError::ChannelNotOpen(name) => ControlError::ChannelNotOpen { name },
            other => ControlError::ChannelNotOpen {
                name: other.to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(name: &str) -> PeerIdentity {
        PeerIdentity {
            abi_version: ABI_VERSION,
            proto_version: PROTO_VERSION,
            client_name: name.to_owned(),
        }
    }

    #[test]
    fn register_peer_accepts_compatible_and_rejects_newer() {
        let state = ControlState::new();
        assert!(state.register_peer(peer("client-a")).is_ok());
        assert!(state.peer_registered("client-a"));
        assert!(!state.peer_registered("client-b"));

        let newer = PeerIdentity {
            abi_version: ABI_VERSION + 1,
            proto_version: PROTO_VERSION,
            client_name: "client-c".into(),
        };
        assert!(matches!(
            state.register_peer(newer),
            Err(ControlError::VersionMismatch { .. })
        ));
    }

    #[test]
    fn open_channel_requires_handshake_first() {
        let state = ControlState::new();
        assert!(matches!(
            state.open_channel("nobody", "index.embeddings", 1024),
            Err(ControlError::HandshakeRequired)
        ));
    }

    #[test]
    fn channel_grant_round_trip_with_token() {
        let state = ControlState::new();
        state.register_peer(peer("client-a")).unwrap();
        let grant = state
            .open_channel("client-a", "index.embeddings", 1024)
            .expect("grant");
        assert_eq!(grant.mapping_name, "soryn::index.embeddings");
        assert_eq!(grant.mapping_size, 1024);
        assert!(!grant.channel_token.is_empty());

        // Wrong token is refused; right token closes.
        assert!(matches!(
            state.close_channel("index.embeddings", b"wrong"),
            Err(ControlError::TokenMismatch)
        ));
        assert!(state
            .close_channel("index.embeddings", &grant.channel_token)
            .is_ok());
        assert!(state.channel("index.embeddings").is_none());
    }

    #[test]
    fn double_open_is_rejected() {
        let state = ControlState::new();
        state.register_peer(peer("client-a")).unwrap();
        state
            .open_channel("client-a", "index.embeddings", 1024)
            .expect("first grant");
        assert!(matches!(
            state.open_channel("client-a", "index.embeddings", 1024),
            Err(ControlError::ChannelAlreadyOpen { .. })
        ));
    }

    #[test]
    fn errors_map_to_the_promised_statuses() {
        assert_eq!(
            ControlError::HandshakeRequired.to_status().code(),
            tonic::Code::FailedPrecondition
        );
        assert_eq!(
            ControlError::ChannelAlreadyOpen { name: "x".into() }
                .to_status()
                .code(),
            tonic::Code::AlreadyExists
        );
        assert_eq!(
            ControlError::ChannelNotOpen { name: "x".into() }
                .to_status()
                .code(),
            tonic::Code::NotFound
        );
        assert_eq!(
            ControlError::TokenMismatch.to_status().code(),
            tonic::Code::PermissionDenied
        );
    }
}
