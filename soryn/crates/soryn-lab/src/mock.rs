//! In-process mock lab server — the contract-test double for every Rust
//! side. It implements the same contract the Julia spike server serves:
//! `soryn.lab.v1.Lab` echo (with the on-demand failure probe) and
//! `grpc.health.v1` health. Default CI never needs Julia: the ubuntu job
//! stays Julia-free and model-free (house rule).
//!
//! It also backs the `lab-mock` binary, which tests spawn as a real child
//! process for the kill/drain lifecycle tests.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use soryn_ipc::labpb::health::health_check_response::ServingStatus;
use soryn_ipc::labpb::health::health_server::Health;
use soryn_ipc::labpb::health::health_server::HealthServer;
use soryn_ipc::labpb::health::HealthCheckRequest;
use soryn_ipc::labpb::health::HealthCheckResponse;
use soryn_ipc::labpb::lab::lab_server::Lab;
use soryn_ipc::labpb::lab::lab_server::LabServer;
use soryn_ipc::labpb::lab::AnomalyRequest;
use soryn_ipc::labpb::lab::AnomalyResponse;
use soryn_ipc::labpb::lab::EchoRequest;
use soryn_ipc::labpb::lab::EchoResponse;
use soryn_ipc::labpb::lab::RankRequest;
use soryn_ipc::labpb::lab::RankResponse;
use soryn_ipc::labpb::lab::UsageAnalyticsRequest;
use soryn_ipc::labpb::lab::UsageAnalyticsResponse;
use tokio::net::TcpListener;
use tokio::net::UnixListener;
use tokio::net::UnixStream;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::wrappers::UnixListenerStream as UnixIncoming;
use tonic::transport::Channel;
use tonic::transport::Endpoint;
use tonic::transport::Server;
use tonic::Request;
use tonic::Response;
use tonic::Status;
use tower::service_fn;

use crate::client::LAB_SERVICE_NAME;
use crate::endpoint::SidecarEndpoint;
use crate::error::LabError;

/// Mock lab service. Echo plus the on-demand failure probe; sequence is a
/// per-instance monotonic counter so tests can observe distinct calls.
#[derive(Debug, Default)]
pub struct MockLab {
    sequence: AtomicU64,
}

impl MockLab {
    pub fn new() -> Self {
        Self::default()
    }
}

#[tonic::async_trait]
impl Lab for MockLab {
    async fn echo(&self, request: Request<EchoRequest>) -> Result<Response<EchoResponse>, Status> {
        let request = request.into_inner();
        if let Some(fail_with) = request.fail_with {
            return Err(status_from_name(&fail_with, &request.payload));
        }
        let sequence = self.sequence.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(Response::new(EchoResponse {
            payload: request.payload,
            sequence,
        }))
    }

    async fn usage_analytics(
        &self,
        request: Request<UsageAnalyticsRequest>,
    ) -> Result<Response<UsageAnalyticsResponse>, Status> {
        // The mock serves the same reference implementations the Rust
        // contract tests exercise — it is a contract double for the Julia
        // sidecar, not a different implementation.
        Ok(Response::new(crate::pipelines::usage_analytics(
            request.into_inner(),
        )))
    }

    async fn detect_anomalies(
        &self,
        request: Request<AnomalyRequest>,
    ) -> Result<Response<AnomalyResponse>, Status> {
        Ok(Response::new(crate::pipelines::detect_anomalies(
            request.into_inner(),
        )))
    }

    async fn rank(&self, request: Request<RankRequest>) -> Result<Response<RankResponse>, Status> {
        Ok(Response::new(crate::pipelines::rank(request.into_inner())))
    }
}

/// Mock health service. Serves `SERVING` for the lab service (and the
/// empty-service wildcard), `NOT_SERVING` while the simulated init has not
/// finished, `SERVICE_UNKNOWN` for anything else. Cheap to clone, so the
/// simulated-init task and the server share state without an Arc wrapper.
#[derive(Debug, Clone)]
pub struct MockHealth {
    serving: Arc<AtomicBool>,
}

impl MockHealth {
    pub fn new(serving: bool) -> Self {
        Self {
            serving: Arc::new(AtomicBool::new(serving)),
        }
    }

    pub fn set_serving(&self, serving: bool) {
        self.serving.store(serving, Ordering::SeqCst);
    }

    fn status(&self, service: &str) -> ServingStatus {
        if !service.is_empty() && service != LAB_SERVICE_NAME {
            return ServingStatus::ServiceUnknown;
        }
        if self.serving.load(Ordering::SeqCst) {
            ServingStatus::Serving
        } else {
            ServingStatus::NotServing
        }
    }
}

#[tonic::async_trait]
impl Health for MockHealth {
    async fn check(
        &self,
        request: Request<HealthCheckRequest>,
    ) -> Result<Response<HealthCheckResponse>, Status> {
        let status = self.status(&request.into_inner().service);
        Ok(Response::new(HealthCheckResponse {
            status: status as i32,
        }))
    }

    type WatchStream = std::pin::Pin<
        Box<dyn tokio_stream::Stream<Item = Result<HealthCheckResponse, Status>> + Send>,
    >;

    async fn watch(
        &self,
        request: Request<HealthCheckRequest>,
    ) -> Result<Response<Self::WatchStream>, Status> {
        let status = self.status(&request.into_inner().service);
        let stream = tokio_stream::once(Ok(HealthCheckResponse {
            status: status as i32,
        }));
        Ok(Response::new(Box::pin(stream)))
    }
}

/// Maps a gRPC status code name to a tonic `Status` — the same contract the
/// Julia spike server implements for the typed-error probe.
pub fn status_from_name(code_name: &str, message: &str) -> Status {
    match LabError::code_from_name(code_name) {
        Some(code) => Status::new(code, format!("mock failure: {message}")),
        None => Status::invalid_argument(format!("unknown status code name: {code_name}")),
    }
}

/// Start an in-process mock server on a fresh UDS endpoint. `init_delay`
/// keeps health at NOT_SERVING for that long (the "SERVING only after
/// init" scenario).
pub async fn serve_mock(init_delay: Duration) -> SidecarEndpoint {
    let socket = unique_socket_path("soryn-lab-mock");
    serve_mock_at(SidecarEndpoint::UnixSocket(socket), init_delay).await
}

/// Start an in-process mock server on an explicit endpoint. For TCP, port 0
/// is resolved to the bound port in the returned endpoint.
pub async fn serve_mock_at(endpoint: SidecarEndpoint, init_delay: Duration) -> SidecarEndpoint {
    let lab = MockLab::new();
    let health = MockHealth::new(false);
    let health_waiter = health.clone();
    tokio::spawn(async move {
        if !init_delay.is_zero() {
            tokio::time::sleep(init_delay).await;
        }
        health_waiter.set_serving(true);
    });

    let returned = match &endpoint {
        SidecarEndpoint::UnixSocket(path) => {
            let _ = std::fs::remove_file(path); // stale socket from a killed prior run
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let listener = UnixListener::bind(path).expect("mock server binds its uds socket");
            let incoming = UnixIncoming::new(listener);
            tokio::spawn(
                Server::builder()
                    .add_service(LabServer::new(lab))
                    .add_service(HealthServer::new(health))
                    .serve_with_incoming(incoming),
            );
            endpoint
        }
        SidecarEndpoint::Tcp(addr) => {
            let listener = TcpListener::bind(*addr).await.expect("mock binds tcp");
            let bound = listener
                .local_addr()
                .expect("bound tcp listener reports its address");
            tokio::spawn(
                Server::builder()
                    .add_service(LabServer::new(lab))
                    .add_service(HealthServer::new(health))
                    .serve_with_incoming(TcpListenerStream::new(listener)),
            );
            SidecarEndpoint::Tcp(bound)
        }
    };
    // Give the listener a beat to accept; the health poll loop tolerates a
    // not-yet-accepting socket anyway, but tests get less flaky.
    tokio::time::sleep(Duration::from_millis(20)).await;
    returned
}

/// Open a client channel to a mock endpoint (no health gate).
pub async fn connect_mock(endpoint: &SidecarEndpoint) -> (Channel, ()) {
    (
        open_channel(endpoint.clone())
            .await
            .expect("mock is reachable"),
        (),
    )
}

/// Owned endpoint on purpose: the returned future is `'static` and
/// type-erased, which keeps the sidecar supervision chain free of
/// lifetime-dependent Send proofs (see `crate::sidecar::SidecarHost`).
pub(crate) fn open_channel(
    endpoint: SidecarEndpoint,
) -> crate::LabFuture<'static, Result<Channel, LabError>> {
    match endpoint {
        SidecarEndpoint::UnixSocket(path) => Box::pin(async move { lazy_uds_channel(path) }),
        SidecarEndpoint::Tcp(addr) => Box::pin(async move {
            let uri = format!("http://{addr}");
            Endpoint::from_shared(uri)
                .map_err(|e| LabError::connect(addr, e))?
                .connect()
                .await
                .map_err(|e| LabError::connect(addr, e))
        }),
    }
}

/// Build the lazy UDS channel in a plain sync fn: the connector's
/// `From<Box<dyn Error>>` obligation then checks concretely here. Inside an
/// opaque future it fails to generalize (rustc#106727-class — the eager
/// `connect_with_connector` form failed even at a `dyn` coercion).
fn lazy_uds_channel(path: PathBuf) -> Result<Channel, LabError> {
    let build = Endpoint::from_shared("http://soryn.lab".to_string())
        .map_err(|e| LabError::connect("unix socket", e))?;
    Ok(
        build.connect_with_connector_lazy(service_fn(move |_: tonic::codegen::http::Uri| {
            let path = path.clone();
            async move {
                UnixStream::connect(&path)
                    .await
                    .map(hyper_util::rt::TokioIo::new)
            }
        })),
    )
}

/// A fresh, collision-free socket path under the temp dir.
pub fn unique_socket_path(prefix: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock is after epoch")
        .as_nanos();
    std::env::temp_dir().join(format!("{prefix}-{}-{nanos}.sock", std::process::id()))
}
