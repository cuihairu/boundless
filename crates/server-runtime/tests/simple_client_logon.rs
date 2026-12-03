//! BW-14-02-01 the simple client's login, end to end over loopback UDP.
//!
//! The client machine (`connection::ServerConnection`) drives the real
//! LoginApp external face (`loginapp_interface::open`):
//!
//! * the `login` request -- protocol version plus `LogOnParams` -- rides
//!   Mercury's request/reply machinery to the face's bound socket;
//! * the `delay` challenge round-trips: the issued duration echoes back in
//!   the resend's `challengeResponse`, and the login rides along again;
//! * the accepted attempt leaves as a `DBAppInterface::logOn` request to
//!   the stand-in DBApp (a raw socket playing the alpha's UDP face), whose
//!   success reply names the stand-in BaseApp in its `LoginReplyRecord`;
//! * the BaseApp leg presents the record's login key in `baseAppLogin` and
//!   reads the proxy's fresh session key out of the answer
//!   (`Proxy::attachToClient`'s wire product);
//! * `enableEntities` and `disconnectClient` reach the BaseApp, and the
//!   handler hears `onLoggedOn` / `onLoggedOff`.
//!
//! Every face holds an `Rc`, so both ends share the test thread: the pump
//! below walks the LoginApp's dispatcher, the client's and the two
//! stand-in sockets in rotation -- the way a host that owns the machine
//! drives `logOnTo` in its own loop.

use std::cell::RefCell;
use std::net::UdpSocket;
use std::rc::Rc;
use std::time::{Duration, Instant};

use connection::connection_transport::ConnectionTransport;
use connection::log_on_params::LOG_ON_PARAMS_HAS_DIGEST;
use connection::log_on_status::LogOnStatus;
use connection::server_connection::{
    LoginAttemptPolicy, ServerConnection, ServerConnectionHandler,
};
use foundation::stream::BinaryStream;
use mercury::endpoint::Address;
use mercury::event_dispatcher::EventDispatcher;
use mercury::interface_element::REPLY_MESSAGE_IDENTIFIER;
use mercury::packet::flags;
use platform::socket::{htons, ntohs};
use server_runtime::login_challenge::CHALLENGE_DELAY;
use server_runtime::loginapp_interface::{LoginAppConfig, open};
use server_runtime::loginapp_login::LoginFacesConfig;

/// `127.0.0.1`, network byte order.
const LOOPBACK_IP: u32 = 0x0100_007f;

/// The login key the success reply's record names; the BaseApp regenerates
/// it, and the client refuses an unchanged key.
const LOGIN_KEY: u32 = 0x1111_1111;

/// The fresh session key the stand-in BaseApp answers `baseAppLogin` with.
const FRESH_KEY: u32 = 0xABCD_1234;

/// The salt the record carries (`Address::salt`, never compared).
const RECORD_SALT: u16 = 0x0BB7;

/// The credentials the client machine streams in its params.
const USERNAME: &str = "a";
const PASSWORD: &str = "demo-pass";

// -- the stand-ins' view of the server's bundles -------------------------

/// One message walked off a stand-in's datagram.
struct ParsedMessage {
    id: u8,
    /// The reply order a request carries; `None` on a plain message.
    reply_id: Option<i32>,
    body: Vec<u8>,
}

/// The message styles a leg sends: `Some(size)` is a fixed-length element
/// of that size, `None` a variable-length one carrying a two-byte length
/// field.
fn style_of(styles: &[(u8, Option<usize>)], id: u8) -> Option<usize> {
    styles
        .iter()
        .find(|(style_id, _)| *style_id == id)
        .map(|(_, size)| *size)
        .unwrap_or_else(|| panic!("the stand-in has no style for element id {id}"))
}

/// Walk a bundle: `[flags u16][messages...][footers]`. The footers ride
/// outside the messages; peel them off the tail the way the receive path
/// does (`UdpChannel::processPacket` / `processOrderedPacket`): checksum,
/// acks, sequence number, first-request offset. A reliable or on-channel
/// packet carries the sequence footer, so the request footer is *not* the
/// last two bytes of the datagram. Plain messages sit before the first
/// request; the requests hang off the chain the first-request footer
/// names, each carrying `[reply id i32][next u16]` after its header and
/// each `next` naming the following request's id byte (0 ends the chain).
fn parse_bundle(datagram: &[u8], styles: &[(u8, Option<usize>)]) -> Vec<ParsedMessage> {
    let flags_word = u16::from_le_bytes(datagram[0..2].try_into().unwrap());
    let mut messages = Vec::new();
    let mut end = datagram.len();
    if flags_word & flags::HAS_CHECKSUM != 0 {
        end -= 4;
    }
    if flags_word & flags::HAS_ACKS != 0 {
        let count = datagram[end - 1] as usize;
        end -= 1 + 4 * count;
    }
    if flags_word & flags::HAS_SEQUENCE_NUMBER != 0 {
        end -= 4;
    }
    if flags_word & flags::HAS_REQUESTS == 0 {
        parse_plains(&mut messages, datagram, 2, end, styles);
        return messages;
    }
    end -= 2;
    let first_request = u16::from_le_bytes(datagram[end..end + 2].try_into().unwrap()) as usize;
    parse_plains(&mut messages, datagram, 2, first_request, styles);
    let mut offset = first_request;
    while offset != 0 && offset < end {
        let id = datagram[offset];
        let style = style_of(styles, id);
        let mut cursor = offset + 1;
        if style.is_none() {
            cursor += 2; // the length field
        }
        let reply_id = i32::from_le_bytes(datagram[cursor..cursor + 4].try_into().unwrap());
        cursor += 4;
        let link = u16::from_le_bytes(datagram[cursor..cursor + 2].try_into().unwrap());
        cursor += 2;
        let body = match style {
            Some(size) => datagram[cursor..cursor + size].to_vec(),
            None => {
                let len = u16::from_le_bytes(datagram[offset + 1..offset + 3].try_into().unwrap())
                    as usize;
                datagram[cursor..cursor + len].to_vec()
            }
        };
        messages.push(ParsedMessage {
            id,
            reply_id: Some(reply_id),
            body,
        });
        offset = link as usize;
    }
    messages
}

fn parse_plains(
    messages: &mut Vec<ParsedMessage>,
    datagram: &[u8],
    mut cursor: usize,
    end: usize,
    styles: &[(u8, Option<usize>)],
) {
    while cursor < end {
        let id = datagram[cursor];
        cursor += 1;
        match style_of(styles, id) {
            None => {
                let len =
                    u16::from_le_bytes(datagram[cursor..cursor + 2].try_into().unwrap()) as usize;
                cursor += 2;
                messages.push(ParsedMessage {
                    id,
                    reply_id: None,
                    body: datagram[cursor..cursor + len].to_vec(),
                });
                cursor += len;
            }
            Some(size) => {
                messages.push(ParsedMessage {
                    id,
                    reply_id: None,
                    body: datagram[cursor..cursor + size].to_vec(),
                });
                cursor += size;
            }
        }
    }
}

/// The reply frame a stand-in answers with: `[flags 0][0xFF id]
/// [4-byte length][4-byte reply id][body]`, the length counting the reply
/// id with the body.
fn reply_frame(reply_id: i32, body: &[u8]) -> Vec<u8> {
    let mut frame = Vec::new();
    frame.extend_from_slice(&0u16.to_le_bytes());
    frame.push(REPLY_MESSAGE_IDENTIFIER);
    frame.extend_from_slice(&((4 + body.len()) as u32).to_le_bytes());
    frame.extend_from_slice(&reply_id.to_le_bytes());
    frame.extend_from_slice(body);
    frame
}

/// The DBApp's success answer (`handle_db_reply`'s stream): the status
/// byte, the record naming the stand-in BaseApp, the server message.
fn db_success_body(base_port: u16) -> Vec<u8> {
    let mut body = BinaryStream::new();
    body.write_u8(LogOnStatus::LoggedOn.as_u8());
    // `LoginReplyRecord::write_to_stream`: ip, port, salt, key
    // (`login_request.rs`), the port in wire order.
    body.write_u32(LOOPBACK_IP);
    body.write_u16(htons(base_port));
    body.write_u16(RECORD_SALT);
    body.write_u32(LOGIN_KEY);
    let _ = body.write_string("logged on");
    body.as_bytes().to_vec()
}

/// The BaseApp's answer to `baseAppLogin`: the regenerated session key.
fn session_key_body(key: u32) -> Vec<u8> {
    let mut body = BinaryStream::new();
    body.write_u32(key);
    body.as_bytes().to_vec()
}

/// The DBApp leg's element styles: `logOn` (id 8) is variable-length.
fn db_app_styles() -> &'static [(u8, Option<usize>)] {
    &[(8, None)]
}

/// The BaseApp leg's element styles: `baseAppLogin` (id 0) fixed 5,
/// `enableEntities` (id 9) fixed 0, `disconnectClient` (id 11) fixed 1.
fn base_app_styles() -> &'static [(u8, Option<usize>)] {
    &[(0, Some(5)), (9, Some(0)), (11, Some(1))]
}

/// `ServerConnectionHandler` that records what the machine told it.
#[derive(Default)]
struct RecordingHandler {
    logged_on: RefCell<u32>,
    logged_off: RefCell<u32>,
    failures: RefCell<Vec<(LogOnStatus, String)>>,
}

impl ServerConnectionHandler for RecordingHandler {
    fn on_logged_off(&self) {
        *self.logged_off.borrow_mut() += 1;
    }

    fn on_logged_on(&self) {
        *self.logged_on.borrow_mut() += 1;
    }

    fn on_log_on_failure(&self, status: LogOnStatus, message: &str) {
        self.failures
            .borrow_mut()
            .push((status, message.to_string()));
    }
}

#[test]
fn the_simple_client_logs_on_through_the_login_app() {
    let server_dispatcher = Rc::new(EventDispatcher::new());

    // The stand-in legs: the DBApp alpha and the BaseApp the record names.
    let db_app = UdpSocket::bind("127.0.0.1:0").expect("the DBApp stand-in binds");
    let base_app = UdpSocket::bind("127.0.0.1:0").expect("the BaseApp stand-in binds");
    db_app.set_nonblocking(true).expect("nonblocking sets");
    base_app.set_nonblocking(true).expect("nonblocking sets");
    let db_app_port = db_app.local_addr().expect("a local addr").port();
    let base_app_port = base_app.local_addr().expect("a local addr").port();

    // The LoginApp external face: logins allowed, the `delay` challenge,
    // an ephemeral loopback port.
    let mut faces_config = LoginFacesConfig::new();
    faces_config.gate.allow_login = true;
    faces_config.challenge_type = CHALLENGE_DELAY.to_string();
    let config = LoginAppConfig {
        external_port: 0,
        external_interface: "127.0.0.1".to_string(),
        allow_probe: false,
        log_probes: false,
        should_offset_external_port_by_uid: false,
    };
    let login = open(&config, faces_config, Rc::clone(&server_dispatcher));
    let login_port = ntohs(login.interface().address().port);

    // The DBApp alpha registers; registration is the ready state
    // (`notifyDBAppAlpha`, loginapp.cpp:516-521).
    login.notify_db_app_alpha(&Address::new(LOOPBACK_IP, htons(db_app_port)));

    // The client machine: a short attempt budget keeps a broken chain from
    // stretching the test past its deadline.
    let conn = ServerConnection::with_policy(LoginAttemptPolicy {
        num_requests: 3,
        timeout_interval: 2.0,
        retry_interval: 0.25,
    });
    let handler = Rc::new(RecordingHandler::default());
    conn.set_handler(Rc::clone(&handler) as Rc<dyn ServerConnectionHandler>);
    let started = conn.log_on_to(
        "127.0.0.1",
        USERNAME,
        PASSWORD,
        login_port,
        ConnectionTransport::Udp,
    );
    assert_eq!(started, LogOnStatus::NotSet, "the login attempt starts");

    // The pump: both ends live on this thread, so each turn walks the
    // LoginApp's dispatcher, the client's, and the two stand-in sockets.
    let client_dispatcher = conn.dispatcher();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut db_app_saw_logon = false;
    let mut base_app_login: Option<(u32, u8)> = None;
    let mut enable_entities_seen = false;
    let mut disconnect_seen = false;
    let mut buffer = [0u8; 2048];

    while !conn.is_done() && Instant::now() < deadline {
        server_dispatcher.poller().process_pending_events(0.002);
        server_dispatcher.process_timers();
        client_dispatcher.poller().process_pending_events(0.002);
        client_dispatcher.process_timers();

        // The DBApp leg: answer each `logOn` with the success the fixture
        // account would resolve to.
        while let Ok((size, peer)) = db_app.recv_from(&mut buffer) {
            for message in parse_bundle(&buffer[..size], db_app_styles()) {
                assert_eq!(message.id, 8, "the DBApp leg carries logOn");
                let reply_id = message.reply_id.expect("logOn is a request");
                let mut body = BinaryStream::from_slice(&message.body);
                // `write_logon_request`: the source address, then the
                // params (`db_login.rs`).
                let source_ip = body.read_u32().expect("the source ip");
                let source_port = body.read_u16().expect("the source port");
                let _source_salt = body.read_u16().expect("the source salt");
                assert_eq!(source_ip, LOOPBACK_IP, "the forward names the client");
                assert_ne!(ntohs(source_port), 0, "the client's port rides along");
                let params_flags = body.read_u8().expect("the params flags");
                let username = body.read_string().expect("the username");
                let password = body.read_string().expect("the password");
                let encryption_key = body.read_string().expect("the encryption key");
                assert_eq!(username, USERNAME, "the credentials reach the DBApp leg");
                assert_eq!(password, PASSWORD);
                assert!(
                    !encryption_key.is_empty(),
                    "the cipher key rides the params"
                );
                assert_ne!(
                    params_flags & LOG_ON_PARAMS_HAS_DIGEST,
                    0,
                    "the digest flag rides the params"
                );
                db_app_saw_logon = true;
                db_app
                    .send_to(
                        &reply_frame(reply_id, &db_success_body(base_app_port)),
                        peer,
                    )
                    .expect("the DBApp answers");
            }
        }

        // The BaseApp leg: answer `baseAppLogin` with the fresh session
        // key, and note the session's client messages.
        while let Ok((size, _peer)) = base_app.recv_from(&mut buffer) {
            for message in parse_bundle(&buffer[..size], base_app_styles()) {
                match message.id {
                    0 => {
                        let reply_id = message.reply_id.expect("baseAppLogin is a request");
                        let mut body = BinaryStream::from_slice(&message.body);
                        let key = body.read_u32().expect("the login key");
                        let attempt = body.read_u8().expect("the attempt number");
                        assert_eq!(key, LOGIN_KEY, "the record's key is presented");
                        assert_eq!(attempt, 1, "the BaseApp leg's first attempt");
                        base_app_login = Some((key, attempt));
                        base_app
                            .send_to(&reply_frame(reply_id, &session_key_body(FRESH_KEY)), _peer)
                            .expect("the BaseApp answers");
                    }
                    9 => enable_entities_seen = true,
                    11 => disconnect_seen = true,
                    other => panic!("an unexpected BaseApp message id {other}"),
                }
            }
        }
    }
    assert!(
        conn.is_done(),
        "the login finished inside the deadline (status {:?}, msg '{}')",
        conn.status(),
        conn.server_msg()
    );

    // The login won, and every leg saw its part of it.
    assert_eq!(
        conn.status(),
        LogOnStatus::LoggedOn,
        "{}",
        conn.server_msg()
    );
    assert!(conn.is_online(), "the BaseApp accepted the login");
    assert_eq!(conn.session_key(), FRESH_KEY);
    let record = conn.reply_record();
    assert_eq!(record.session_key(), FRESH_KEY);
    assert_eq!(record.server_addr().ip, LOOPBACK_IP);
    assert_eq!(
        ntohs(record.server_addr().port),
        base_app_port,
        "the record names the BaseApp"
    );
    assert_eq!(*handler.logged_on.borrow(), 1);
    assert!(
        handler.failures.borrow().is_empty(),
        "{:?}",
        handler.failures.borrow()
    );
    assert!(db_app_saw_logon, "the DBApp leg saw the logOn request");
    assert!(base_app_login.is_some(), "the BaseApp leg saw baseAppLogin");

    // The face's accounting: the initial attempt and the post-challenge
    // resend, no failures, one logged-on user.
    assert_eq!(login.faces().num_login_attempts(), 2);
    assert_eq!(login.faces().num_login_failures(), 0);
    assert_eq!(login.users_count(), 1);

    // The session's client messages reach the BaseApp, and the disconnect
    // ends the session.
    conn.enable_entities();
    conn.disconnect(true);
    let drain_deadline = Instant::now() + Duration::from_secs(2);
    while !(enable_entities_seen && disconnect_seen) && Instant::now() < drain_deadline {
        while let Ok((size, _)) = base_app.recv_from(&mut buffer) {
            for message in parse_bundle(&buffer[..size], base_app_styles()) {
                match message.id {
                    9 => enable_entities_seen = true,
                    11 => disconnect_seen = true,
                    other => panic!("an unexpected BaseApp message id {other}"),
                }
            }
        }
    }
    assert!(enable_entities_seen, "enableEntities reaches the proxy");
    assert!(disconnect_seen, "disconnectClient reaches the proxy");
    assert!(!conn.is_online(), "the disconnect ends the session");
    assert_eq!(*handler.logged_off.borrow(), 1);
}

/// A DBApp that receives the forward but never answers does not hang the
/// attempt: the forward's own request timeout (`DEFAULT_REQUEST_TIMEOUT`,
/// five seconds) fires `DatabaseReplyHandler::handleException`, and the
/// client gets the DBApp-overload rejection with the standard text -- never
/// the silent exhaustion of a pending-forever handler.
#[test]
fn a_silent_dbapp_still_drains_to_a_rejection() {
    let server_dispatcher = Rc::new(EventDispatcher::new());

    // The DBApp stand-in binds and stays silent; nothing reads its socket.
    let _db_app = UdpSocket::bind("127.0.0.1:0").expect("the DBApp stand-in binds");

    let mut faces_config = LoginFacesConfig::new();
    faces_config.gate.allow_login = true;
    let config = LoginAppConfig {
        external_port: 0,
        external_interface: "127.0.0.1".to_string(),
        allow_probe: false,
        log_probes: false,
        should_offset_external_port_by_uid: false,
    };
    let login = open(&config, faces_config, Rc::clone(&server_dispatcher));
    let login_port = ntohs(login.interface().address().port);
    login.notify_db_app_alpha(&Address::new(LOOPBACK_IP, htons(1)));

    // The client budget outlasts the DBApp request's five-second timeout,
    // the way the production policy (8s) does: the rejection must win the
    // race against the client's own exhaustion.
    let conn = ServerConnection::with_policy(LoginAttemptPolicy {
        num_requests: 2,
        timeout_interval: 9.0,
        retry_interval: 0.5,
    });
    let handler = Rc::new(RecordingHandler::default());
    conn.set_handler(Rc::clone(&handler) as Rc<dyn ServerConnectionHandler>);
    assert_eq!(
        conn.log_on_to(
            "127.0.0.1",
            USERNAME,
            PASSWORD,
            login_port,
            ConnectionTransport::Udp
        ),
        LogOnStatus::NotSet,
        "the login attempt starts"
    );

    let client_dispatcher = conn.dispatcher();
    let deadline = Instant::now() + Duration::from_secs(15);
    while !conn.is_done() && Instant::now() < deadline {
        server_dispatcher.poller().process_pending_events(0.002);
        server_dispatcher.process_timers();
        client_dispatcher.poller().process_pending_events(0.002);
        client_dispatcher.process_timers();
    }
    assert!(
        conn.is_done(),
        "the drained rejection arrives inside the deadline (status {:?}, msg '{}')",
        conn.status(),
        conn.server_msg()
    );
    assert_eq!(
        conn.status(),
        LogOnStatus::LoginRejectedDbAppOverload,
        "{}",
        conn.server_msg()
    );
    assert_eq!(conn.server_msg(), "No reply from DBApp.");
    let failures = handler.failures.borrow();
    assert_eq!(
        failures.as_slice(),
        [(
            LogOnStatus::LoginRejectedDbAppOverload,
            "No reply from DBApp.".to_string()
        )]
    );
    // The initial attempt plus the client's retry that lands while the
    // forward is in flight -- the loginapp counts every login message.
    assert_eq!(login.faces().num_login_attempts(), 2);
    assert_eq!(login.faces().num_login_failures(), 1);
    assert_eq!(login.users_count(), 0);
}
