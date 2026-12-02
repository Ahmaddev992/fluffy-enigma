//! Sidecar endpoints. UDS is the Unix sidecar endpoint; TCP is what the
//! Julia spike serves over (HTTP.jl backend). The Windows named-pipe twin
//! lands with the helper-process work (D3) — additive, like every stage-2
//! seam.

use std::fmt;
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SidecarEndpoint {
    /// Unix domain socket path.
    UnixSocket(PathBuf),
    /// TCP address (loopback for local sidecars).
    Tcp(SocketAddr),
}

impl SidecarEndpoint {
    /// Label used in error messages and logs.
    pub fn label(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for SidecarEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SidecarEndpoint::UnixSocket(path) => write!(f, "unix:{}", path.display()),
            SidecarEndpoint::Tcp(addr) => write!(f, "tcp:{addr}"),
        }
    }
}

impl std::str::FromStr for SidecarEndpoint {
    type Err = String;

    /// Inverse of [`Display`]: `unix:<path>` and `tcp:<addr>`; a bare
    /// `host:port` is TCP (what the Julia sidecar serves over).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some(path) = s.strip_prefix("unix:") {
            if path.is_empty() {
                return Err("unix: endpoint needs a socket path".to_owned());
            }
            return Ok(SidecarEndpoint::UnixSocket(path.into()));
        }
        let addr = s.strip_prefix("tcp:").unwrap_or(s);
        addr.parse::<SocketAddr>()
            .map(SidecarEndpoint::Tcp)
            .map_err(|e| format!("expected 'unix:<path>' or 'host:port': {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_disambiguated() {
        let uds = SidecarEndpoint::UnixSocket(PathBuf::from("/tmp/lab.sock"));
        let tcp = SidecarEndpoint::Tcp("127.0.0.1:9001".parse().unwrap());
        assert_eq!(uds.to_string(), "unix:/tmp/lab.sock");
        assert_eq!(tcp.to_string(), "tcp:127.0.0.1:9001");
    }

    #[test]
    fn parse_round_trips_display_and_accepts_bare_tcp() {
        let uds: SidecarEndpoint = "unix:/tmp/lab.sock".parse().unwrap();
        assert_eq!(
            uds,
            SidecarEndpoint::UnixSocket(PathBuf::from("/tmp/lab.sock"))
        );
        let tcp: SidecarEndpoint = "tcp:127.0.0.1:9001".parse().unwrap();
        assert_eq!(tcp, SidecarEndpoint::Tcp("127.0.0.1:9001".parse().unwrap()));
        let bare: SidecarEndpoint = "127.0.0.1:9001".parse().unwrap();
        assert_eq!(bare, tcp);
        assert!("unix:".parse::<SidecarEndpoint>().is_err());
        assert!("not-an-endpoint".parse::<SidecarEndpoint>().is_err());
    }
}
