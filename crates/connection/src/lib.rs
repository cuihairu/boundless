//! BW-14-02-01 the client connection stack: the wire face of
//! `lib/connection`, the client-side half of the login protocol.
//!
//! The reference client logs on through `ServerConnection::logOnBegin`
//! (`lib/connection/server_connection.cpp:351-412`) and
//! `LoginHandler::start` (`lib/connection/login_handler.cpp:76-125`). The
//! LoginApp leg is one unreliable, off-channel Mercury bundle carrying up
//! to two messages (`loginapp_login_request_protocol.cpp:99-154`): an
//! optional `challengeResponse` answer first, then the `login` *request* --
//! the `ClientServerProtocolVersion` followed by the `LogOnParams`. The
//! reply comes back through the Mercury reply machinery as the status byte
//! plus either a challenge (type string and challenge data), a rejection
//! (optional description) or the `LoginReplyRecord` with an optional
//! server message. The BaseApp leg then sends
//! `BaseAppExtInterface::baseAppLogin` (the login key and the attempt
//! number) and reads the proxy's *current* session key out of the reply.
//!
//! The attempt policy is fixed by the reference
//! (`login_request_protocol.hpp:49-62`): ten requests, an eight-second
//! timeout each, a one-second retry interval, and a challenge resets the
//! attempt budget (`login_handler.cpp:389`).
//!
//! The machine that assembles those pieces lives in
//! [`server_connection`](server_connection): `logOnTo`, the attempt policy,
//! the challenge resend and the BaseApp leg, over the client's own
//! interface and request manager.

//! This crate speaks to a server through [`mercury`]'s
//! `NetworkInterface`/`UdpBundle`/`RequestManager` machinery alone, so the
//! same bytes work in-process (against a loopback-bound interface) and
//! over real sockets. The wire types here are byte-pinned against the
//! server's own ports in `server-runtime` (`loginapp.rs`,
//! `login_request.rs`); consolidating the two homes onto this crate is a
//! later refactor, not part of the client stack.

pub mod baseapp_ext_interface;
pub mod client_server_protocol_version;
pub mod connection_transport;
pub mod log_on_params;
pub mod log_on_status;
pub mod login_challenge;
pub mod login_interface;
pub mod login_reply_record;
pub mod server_connection;
