//! Typed client over `soryn.lab.v1` + `grpc.health.v1`. Errors map to
//! [`LabError`] with the tonic code name preserved, so typed error mapping
//! is asserted end to end (spec D1 acceptance: "echo + typed error
//! mapping").

use soryn_ipc::labpb::health::health_check_response::ServingStatus;
use soryn_ipc::labpb::health::health_client::HealthClient;
use soryn_ipc::labpb::health::HealthCheckRequest;
use soryn_ipc::labpb::lab::lab_client::LabClient as LabServiceClient;
use soryn_ipc::labpb::lab::AnomalyRequest;
use soryn_ipc::labpb::lab::AnomalyResponse;
use soryn_ipc::labpb::lab::EchoRequest;
use soryn_ipc::labpb::lab::EchoResponse;
use soryn_ipc::labpb::lab::RankRequest;
use soryn_ipc::labpb::lab::RankResponse;
use soryn_ipc::labpb::lab::UsageAnalyticsRequest;
use soryn_ipc::labpb::lab::UsageAnalyticsResponse;
use tonic::transport::Channel;
use tonic::Request;

use crate::error::LabError;

/// The service name lab sidecars report health for.
pub const LAB_SERVICE_NAME: &str = "soryn.lab.v1.Lab";

#[derive(Debug, Clone)]
pub struct LabClient {
    lab: LabServiceClient<Channel>,
    health: HealthClient<Channel>,
    endpoint: String,
}

impl LabClient {
    pub fn from_channel(endpoint: impl Into<String>, channel: Channel) -> Self {
        Self {
            lab: LabServiceClient::new(channel.clone()),
            health: HealthClient::new(channel),
            endpoint: endpoint.into(),
        }
    }

    /// Transport round-trip (D1 acceptance).
    pub async fn echo(&self, payload: impl Into<String>) -> Result<EchoResponse, LabError> {
        let request = EchoRequest {
            payload: payload.into(),
            fail_with: None,
        };
        self.lab
            .clone()
            .echo(Request::new(request))
            .await
            .map(|response| response.into_inner())
            .map_err(|status| LabError::rpc(&self.endpoint, status))
    }

    /// Echo that asks the sidecar to fail with a gRPC status code name —
    /// the typed-error mapping probe every backend implementation
    /// (including the Julia spike server) honors.
    pub async fn echo_failing(
        &self,
        payload: impl Into<String>,
        fail_with: &str,
    ) -> Result<EchoResponse, LabError> {
        let request = EchoRequest {
            payload: payload.into(),
            fail_with: Some(fail_with.to_string()),
        };
        self.lab
            .clone()
            .echo(Request::new(request))
            .await
            .map(|response| response.into_inner())
            .map_err(|status| LabError::rpc(&self.endpoint, status))
    }

    /// Usage analytics over a supplied event list (D4). The clock lives in
    /// the request — no wall clock is consulted anywhere on this path.
    pub async fn usage_analytics(
        &self,
        request: UsageAnalyticsRequest,
    ) -> Result<UsageAnalyticsResponse, LabError> {
        self.lab
            .clone()
            .usage_analytics(Request::new(request))
            .await
            .map(|response| response.into_inner())
            .map_err(|status| LabError::rpc(&self.endpoint, status))
    }

    /// Anomaly detection with the clock injected via `now_ms` (D4).
    pub async fn detect_anomalies(
        &self,
        request: AnomalyRequest,
    ) -> Result<AnomalyResponse, LabError> {
        self.lab
            .clone()
            .detect_anomalies(Request::new(request))
            .await
            .map(|response| response.into_inner())
            .map_err(|status| LabError::rpc(&self.endpoint, status))
    }

    /// Recency-weighted ranking with the clock injected via `now_ms` (D4).
    pub async fn rank(&self, request: RankRequest) -> Result<RankResponse, LabError> {
        self.lab
            .clone()
            .rank(Request::new(request))
            .await
            .map(|response| response.into_inner())
            .map_err(|status| LabError::rpc(&self.endpoint, status))
    }

    pub async fn check_health(&self, service: &str) -> Result<ServingStatus, LabError> {
        self.health
            .clone()
            .check(Request::new(HealthCheckRequest {
                service: service.to_string(),
            }))
            .await
            .map(|response| response.into_inner().status())
            .map_err(|status| LabError::rpc(&self.endpoint, status))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::serve_mock;
    use crate::SidecarEndpoint;
    use std::time::Duration;

    #[tokio::test]
    async fn echo_round_trip_and_typed_error_mapping() {
        let endpoint = serve_mock(Duration::from_millis(0)).await;
        let (channel, _guard) = crate::mock::connect_mock(&endpoint).await;
        let client = LabClient::from_channel(endpoint.label(), channel);

        let response = client.echo("hello lab").await.expect("echo succeeds");
        assert_eq!(response.payload, "hello lab");
        assert_eq!(response.sequence, 1);

        let second = client.echo("again").await.expect("second echo");
        assert_eq!(second.sequence, 2);

        let err = client
            .echo_failing("bad", "INVALID_ARGUMENT")
            .await
            .expect_err("mock fails on demand");
        assert_eq!(err.kind(), "rpc");
        match err {
            LabError::Rpc { code, .. } => assert_eq!(code, "INVALID_ARGUMENT"),
            other => panic!("expected Rpc, got {other:?}"),
        }
        let _ = std::fs::remove_file(match endpoint {
            SidecarEndpoint::UnixSocket(path) => path,
            SidecarEndpoint::Tcp(_) => unreachable!("mock serves on uds"),
        });
    }
}
