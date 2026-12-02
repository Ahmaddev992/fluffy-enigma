//! Julia gRPC interop spike (spec D1, opt-in).
//!
//! Skipped unless a Julia spike server is running and
//! `SORYN_JULIA_LAB_ENDPOINT` names it (e.g. `127.0.0.1:9001`). Run
//! instructions: `soryn/lab/julia/README.md`. Default CI never installs
//! Julia — the ubuntu job stays Julia-free (house rule).

use std::time::Duration;

use soryn_lab::error::LabError;
use soryn_lab::Phase;
use soryn_lab::SidecarConfig;
use soryn_lab::SidecarEndpoint;
use soryn_lab::SidecarHost;

#[tokio::test]
async fn julia_sidecar_round_trips_echo_and_typed_errors() {
    let Some(addr) = std::env::var("SORYN_JULIA_LAB_ENDPOINT").ok() else {
        eprintln!(
            "skipping: SORYN_JULIA_LAB_ENDPOINT is not set. Start the Julia spike \
             server per soryn/lab/julia/README.md and point the variable at it \
             (e.g. 127.0.0.1:9001)."
        );
        return;
    };
    let parsed: std::net::SocketAddr = addr
        .parse()
        .expect("SORYN_JULIA_LAB_ENDPOINT parses as host:port");

    let host = SidecarHost::new(
        SidecarConfig::new(SidecarEndpoint::Tcp(parsed)).with_init_budget(Duration::from_secs(60)),
    );
    let client = host.connect().await.expect("Julia sidecar becomes ready");
    assert_eq!(host.phase(), Phase::Ready);

    // Echo round-trip.
    let response = client.echo("hello from tonic").await.expect("echo works");
    assert_eq!(response.payload, "hello from tonic");
    assert!(response.sequence >= 1, "sidecar assigns monotonic sequence");

    // Typed error mapping: the Julia handler fails the call with
    // INVALID_ARGUMENT and the client maps it to a structured Rpc error.
    let error = client
        .echo_failing("bad", "INVALID_ARGUMENT")
        .await
        .expect_err("spike server fails on demand");
    assert_eq!(error.kind(), "rpc");
    match error {
        LabError::Rpc { code, .. } => assert_eq!(code, "INVALID_ARGUMENT"),
        other => panic!("expected Rpc, got {other:?}"),
    }
}
