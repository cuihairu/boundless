//! `lib/connection/connection_transport.hpp`: the transport a login may
//! ride.

/// `ConnectionTransport`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionTransport {
    /// `CONNECTION_TRANSPORT_UDP`, the default.
    #[default]
    Udp,
    /// `CONNECTION_TRANSPORT_TCP`.
    Tcp,
    /// `CONNECTION_TRANSPORT_WEBSOCKETS`.
    WebSockets,
}

impl ConnectionTransport {
    /// `ServerConnection::transportToCString`: the log line spelling.
    pub fn c_str(self) -> &'static str {
        match self {
            ConnectionTransport::Udp => "UDP",
            ConnectionTransport::Tcp => "TCP",
            ConnectionTransport::WebSockets => "WebSockets",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn udp_is_the_default_and_spells_like_the_reference() {
        assert_eq!(ConnectionTransport::default(), ConnectionTransport::Udp);
        assert_eq!(ConnectionTransport::Udp.c_str(), "UDP");
        assert_eq!(ConnectionTransport::Tcp.c_str(), "TCP");
        assert_eq!(ConnectionTransport::WebSockets.c_str(), "WebSockets");
    }
}
