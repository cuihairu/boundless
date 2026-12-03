//! `lib/connection/server_connection.cpp` + the login machine it drives:
//! `LoginHandler` (`login_handler.cpp`), the two request protocols
//! (`loginapp_login_request_protocol.cpp`,
//! `baseapp_login_request_protocol.cpp`) and the UDP transport
//! (`login_request_transport.cpp`), flattened onto the port's Mercury
//! machinery.
//!
//! The wire behaviour the reference assembles from those pieces:
//!
//! * `logOnTo`/`logOnBegin` (`server_connection.cpp:351-412`): resolve
//!   `serverName` -- a dotted quad or a name, with `:port` overriding the
//!   default `PORT_LOGIN` -- and start the LoginApp leg. An already-online
//!   connection reports `ALREADY_ONLINE_LOCALLY`, an unresolvable host
//!   `DNS_LOOKUP_FAILED`.
//! * The LoginApp leg sends one unreliable off-channel bundle per attempt
//!   (`loginapp_login_request_protocol.cpp:99-126`): an optional
//!   `challengeResponse` message first, then the `login` request carrying
//!   `ClientServerProtocolVersion` and the `LogOnParams`. Attempts follow
//!   the fixed policy (`login_request_protocol.hpp:49-62`): ten requests,
//!   eight-second timeouts, one-second retries; a solved challenge resets
//!   the budget (`login_handler.cpp:389`). Exhaustion fails with
//!   `LOGIN_REJECTED_NO_LOGINAPP_RESPONSE` once no child request is
//!   outstanding (`login_handler.cpp:301-311`).
//! * The reply arrives through the Mercury reply machinery: a status byte,
//!   then a challenge (type string + data), a rejection (optional
//!   description) or the 12-byte `LoginReplyRecord` plus an optional
//!   server message (`loginapp_login_request_protocol.cpp:160-355`).
//! * The BaseApp leg re-runs the same attempt policy against the record's
//!   address, sending `BaseAppExtInterface::baseAppLogin` -- the login key
//!   and the attempt number -- and reading the proxy's *current* session
//!   key out of the reply (`baseapp_login_request_protocol.cpp:177-249`).
//!   A zero key and an unchanged key are both rejected
//!   (`login_handler.cpp:526-541`).
//!
//! Faces that arrive with their own cards, noted where they bite: the
//! reply-record decrypt (the client-side `EncryptionFilter`, BW-06-03) --
//! this machine always reads the cleartext form; the `TCP`/`WebSockets`
//! transports (`login_request_transport.cpp:140-`); the game channel the
//! winning BaseApp reply hands over (this machine stays off-channel);
//! and the ICMP no-such-port notice, whose only client-visible effect
//! here would be the "(connection refused)" suffix on the exhaustion
//! message.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use foundation::stream::BinaryStream;
use foundation::time_queue::{TimerHandle, TimerHandler};
use mercury::bundle_dispatch::dispatch_messages;
use mercury::endpoint::{Address, NONE, convert_address};
use mercury::event_dispatcher::EventDispatcher;
use mercury::interface_element::InterfaceElement;
use mercury::interface_table::InterfaceTable;
use mercury::interfaces::{InputMessageHandler, ReplyMessageHandler};
use mercury::misc::Reason;
use mercury::network_interface::{InterfaceType, NetworkInterface};
use mercury::nub_exception::NubException;
use mercury::packet::{HEADER_SIZE, Packet, flags};
use mercury::packet_receiver::PacketSink;
use mercury::request_manager::RequestManager;
use mercury::udp_bundle::{ReliableType, UdpBundle};
use mercury::unpacked_message_header::UnpackedMessageHeader;
use platform::socket::htons;

use crate::baseapp_ext_interface::{
    base_app_login_element, disconnect_client_element, enable_entities_element,
};
use crate::client_server_protocol_version::ClientServerProtocolVersion;
use crate::connection_transport::ConnectionTransport;
use crate::log_on_params::{LOG_ON_PARAMS_PASS_THRU, LogOnParams};
use crate::log_on_status::{LogOnStatus, generated};
use crate::login_challenge::{LoginChallenge, create_challenge};
use crate::login_interface::{challenge_response_element, login_element};
use crate::login_reply_record::LoginReplyRecord;

/// `PORT_LOGIN` (`lib/network/portmap.hpp:7`), the port a `logOnTo` uses
/// when neither the argument nor a `host:port` suffix names one.
pub const PORT_LOGIN: u16 = 20013;

/// The attempt policy (`login_request_protocol.hpp:49-62`): ten requests,
/// an eight-second timeout each, a one-second retry interval. The reference
/// keeps the values on the protocol objects behind a TODO comment about
/// configurability; the port takes them as a value so tests (and a later
/// config face) can drive shorter budgets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoginAttemptPolicy {
    /// `numRequests`.
    pub num_requests: u32,
    /// `timeoutInterval`, seconds.
    pub timeout_interval: f32,
    /// `retryInterval`, seconds.
    pub retry_interval: f32,
}

impl Default for LoginAttemptPolicy {
    fn default() -> Self {
        Self {
            num_requests: 10,
            timeout_interval: 8.0,
            retry_interval: 1.0,
        }
    }
}

/// `ServerConnectionHandler` (`lib/connection/server_connection_handler.hpp`):
/// the connection events the app layer hears.
pub trait ServerConnectionHandler {
    /// `onLoggedOff`.
    fn on_logged_off(&self);

    /// `onLoggedOn`.
    fn on_logged_on(&self);

    /// `onLogOnFailure`: the login ended with `status` and the description.
    fn on_log_on_failure(&self, status: LogOnStatus, message: &str);
}

/// The login's stage: which server process the attempts are travelling to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// No login is running.
    Idle,
    /// Attempts are going to the LoginApp.
    LoginApp,
    /// Attempts are going to the BaseApp named by the reply record.
    BaseApp,
    /// The login ended (success or failure); no more attempts.
    Done,
}

/// One outstanding child request: the attempt number and the reply handler
/// the Mercury machinery holds, so `finish` can cancel the orders.
struct ChildRequest {
    attempt_num: u32,
    replies: Rc<AttemptReplies>,
}

/// The machine's mutable state.
struct State {
    /// `pInterface_`; created on the first `logOnTo`, kept across logons.
    interface: Option<Rc<NetworkInterface>>,
    /// The interface's request manager -- the reply orders route through it.
    manager: Option<Rc<RequestManager>>,
    /// The dispatch table serving `InterfaceElement::REPLY` onto the
    /// manager; kept here and by the sink.
    table: Option<Rc<InterfaceTable>>,
    /// The stage.
    stage: Stage,
    /// `status_`.
    status: LogOnStatus,
    /// `serverMsg_`.
    server_msg: String,
    /// `username_`.
    username: String,
    /// The login address the attempts are travelling to.
    login_app_addr: Address,
    /// The BaseApp address the reply record named.
    base_app_addr: Address,
    /// `pParams_`.
    params: Option<LogOnParams>,
    /// `replyRecord_`.
    reply_record: LoginReplyRecord,
    /// `sessionKey_`: the key the BaseApp regenerated.
    session_key: u32,
    /// `numAttemptsMade_`.
    num_attempts: u32,
    /// `retryTimer_`.
    retry_timer: Option<TimerHandle<u64>>,
    /// `childRequests_`.
    children: Vec<ChildRequest>,
    /// The challenge being solved, between its issue and the resend.
    challenge: Option<Box<dyn LoginChallenge>>,
    /// `challengeCalculationDuration`.
    calc_duration: f32,
    /// `isDone_`.
    is_done: bool,
    /// Whether the BaseApp accepted the login (`isOnline`'s port-side
    /// stand-in: the reference watches the game channel, which arrives
    /// with the channel work).
    online: bool,
    /// The entity-def digest streamed with the params
    /// (`pParams->digest( this->digest() )`).
    digest: [u8; 16],
}

/// `ServerConnection`: the client-side connection to a BigWorld server.
pub struct ServerConnection {
    /// `dispatcher_`: the machine owns its dispatcher, like the reference.
    dispatcher: Rc<EventDispatcher>,
    /// The attempt policy, shared by both legs.
    policy: LoginAttemptPolicy,
    /// `pBlockCipher_->key()` (`server_connection.cpp:360-361`): the
    /// session key the params carry. The reference generates raw bytes via
    /// OpenSSL; the port generates printable hex so `LogOnParams`' `String`
    /// carrier stays valid.
    cipher_key: String,
    /// The retry pump: the timer handler re-arming every retry
    /// (`LoginHandler::handleTimeout`, login_handler.cpp:644-647), holding
    /// the machine weakly so a pending timer cannot pin it.
    retry_pump: Rc<RetryPump>,
    /// `pHandler_`'s login half.
    handler: RefCell<Option<Rc<dyn ServerConnectionHandler>>>,
    state: RefCell<State>,
}

impl ServerConnection {
    /// Constructor: the default policy and a generated cipher key.
    pub fn new() -> Rc<Self> {
        Self::with_policy(LoginAttemptPolicy::default())
    }

    /// Constructor with a policy; the key is generated.
    pub fn with_policy(policy: LoginAttemptPolicy) -> Rc<Self> {
        Self::with_policy_and_key(policy, &generate_cipher_key())
    }

    /// Constructor with a policy and an explicit cipher key, so a test can
    /// pin the login's bytes.
    pub fn with_policy_and_key(policy: LoginAttemptPolicy, key: &str) -> Rc<Self> {
        assert!(
            !key.is_empty(),
            "an empty encryption key is refused by the LoginApp's gate"
        );
        Rc::new(Self {
            dispatcher: Rc::new(EventDispatcher::new()),
            policy,
            cipher_key: key.to_string(),
            retry_pump: Rc::new(RetryPump {
                conn: RefCell::new(Weak::new()),
            }),
            handler: RefCell::new(None),
            state: RefCell::new(State {
                interface: None,
                manager: None,
                table: None,
                stage: Stage::Done,
                status: LogOnStatus::NotSet,
                server_msg: String::new(),
                username: String::new(),
                login_app_addr: NONE,
                base_app_addr: NONE,
                params: None,
                reply_record: LoginReplyRecord::new(NONE, 0),
                session_key: 0,
                num_attempts: 0,
                retry_timer: None,
                children: Vec::new(),
                challenge: None,
                calc_duration: -1.0,
                is_done: true,
                online: false,
                digest: [0; 16],
            }),
        })
    }

    /// Register the handler that hears `onLoggedOn` / `onLogOnFailure` /
    /// `onLoggedOff` (`ServerConnection::setMessageHandler`'s login half).
    pub fn set_handler(&self, handler: Rc<dyn ServerConnectionHandler>) {
        *self.handler.borrow_mut() = Some(handler);
    }

    /// `setConstants`' digest half: the entity-def digest streamed with the
    /// login. Defaults to the zeroed digest the reference's cleared field
    /// streams.
    pub fn set_digest(&self, digest: [u8; 16]) {
        self.state.borrow_mut().digest = digest;
    }

    /// `dispatcher()` (`server_connection.hpp:325`): the machine's own
    /// dispatcher, for a host that drives the login in its own loop --
    /// [`Self::log_on_to`] to start, this dispatcher pumped until
    /// [`Self::is_done`].
    pub fn dispatcher(&self) -> Rc<EventDispatcher> {
        Rc::clone(&self.dispatcher)
    }

    /// `logOnBegin` (`server_connection.cpp:351-412`): start the login.
    /// Returns `NOT_SET` when the attempts are now running -- drive the
    /// dispatcher and watch [`ServerConnection::status`] -- or the
    /// pre-flight status when the login failed before any attempt.
    ///
    /// `server_name` is a dotted quad or a hostname, optionally
    /// `name:port`; `port == 0` means `PORT_LOGIN`.
    pub fn log_on_to(
        self: &Rc<Self>,
        server_name: &str,
        username: &str,
        password: &str,
        port: u16,
        transport: ConnectionTransport,
    ) -> LogOnStatus {
        // `initialiseConnectionState` (`server_connection.cpp:223-249`).
        {
            let mut state = self.state.borrow_mut();
            if let Some(mut timer) = state.retry_timer.take() {
                timer.cancel();
            }
            let drained = std::mem::take(&mut state.children);
            drop(state);
            for child in drained {
                self.cancel_child(&child);
            }
            let mut state = self.state.borrow_mut();
            state.stage = Stage::Idle;
            state.status = LogOnStatus::NotSet;
            state.server_msg = String::new();
            state.session_key = 0;
            state.num_attempts = 0;
            state.challenge = None;
            state.calc_duration = -1.0;
            state.is_done = false;
            // `isOnline_` is NOT reset here: it stays until `disconnect`
            // or the log-off notice, which is what makes a second
            // `logOnBegin` refuse with ALREADY_ONLINE_LOCALLY
            // (`server_connection.cpp:365-369`).
            state.reply_record = LoginReplyRecord::new(NONE, 0);
        }

        // The pump's weak handle is wired now that the caller's `Rc` owns
        // the machine (the constructor cannot know it).
        *self.retry_pump.conn.borrow_mut() = Rc::downgrade(self);

        // The transports other than UDP ride `login_request_transport.cpp`'s
        // TCP/WebSockets arms; they arrive with the stream-filter work.
        if transport != ConnectionTransport::Udp {
            self.fail(LogOnStatus::ConnectionFailed, "Only UDP logons are ported");
            return self.state.borrow().status;
        }

        // The params: credentials, the cipher key, the digest
        // (`server_connection.cpp:360-363`).
        let mut params = LogOnParams::with_credentials(username, password, &self.cipher_key);
        params.set_digest(self.state.borrow().digest);
        params.set_nonce(generate_nonce());
        {
            let mut state = self.state.borrow_mut();
            state.username = params.username().to_string();
            state.params = Some(params);
        }

        // "make sure we are not already logged on"
        // (`server_connection.cpp:365-369`).
        if self.is_online() {
            self.fail(LogOnStatus::AlreadyOnlineLocally, "Already logged on");
            return self.state.borrow().status;
        }

        // The interface is created lazily, on an ephemeral port
        // (`server_connection.cpp:252-260`).
        if self.state.borrow().interface.is_none() {
            let (interface, _receiver) = NetworkInterface::new_on_dispatcher(
                InterfaceType::External,
                Rc::clone(&self.dispatcher),
                0,
                "",
            );
            let manager = Rc::new(RequestManager::new(true, Rc::clone(&self.dispatcher)));
            interface.set_request_manager(Some(Rc::clone(&manager)));

            // Replies route through the table's `REPLY` element onto the
            // manager, the same wiring every reference interface owns
            // (network_interface.cpp:124, 147).
            let table = Rc::new(InterfaceTable::new());
            table.serve(
                &InterfaceElement::reply(),
                Some(Rc::clone(&manager) as Rc<dyn InputMessageHandler>),
            );
            interface.set_packet_sink(Some(Rc::new(ClientInterfaceDispatch {
                table: Rc::clone(&table),
            })));

            let mut state = self.state.borrow_mut();
            state.interface = Some(interface);
            state.manager = Some(manager);
            state.table = Some(table);
        }

        // `logOnBegin`'s address resolution (`server_connection.cpp:381-405`):
        // `:port` overrides, the name resolves, ip 0 fails.
        let mut login_port = if port != 0 { port } else { PORT_LOGIN };
        let host = match server_name.rsplit_once(':') {
            Some((host, suffix)) if !host.is_empty() => match suffix.parse::<u16>() {
                Ok(overridden) => {
                    login_port = overridden;
                    host
                }
                Err(_) => server_name,
            },
            _ => server_name,
        };
        let ip = convert_address(host).filter(|ip| *ip != 0);
        let Some(ip) = ip else {
            // `logOnComplete`'s wording (`server_connection.cpp:475-480`).
            self.fail(LogOnStatus::DnsLookupFailed, "DNS lookup failed");
            return self.state.borrow().status;
        };

        {
            let mut state = self.state.borrow_mut();
            state.login_app_addr = Address::new(ip, htons(login_port));
            state.base_app_addr = NONE;
            state.stage = Stage::LoginApp;
        }

        self.send_next_request();
        self.state.borrow().status
    }

    /// The deprecated `logOn` (`server_connection.cpp:304-338`) collapsed:
    /// register the handler, start the login and block on the dispatcher
    /// until it ends, then report the status.
    pub fn log_on(
        self: &Rc<Self>,
        handler: Rc<dyn ServerConnectionHandler>,
        server_name: &str,
        username: &str,
        password: &str,
        port: u16,
        transport: ConnectionTransport,
    ) -> LogOnStatus {
        self.set_handler(handler);
        let started = self.log_on_to(server_name, username, password, port, transport);
        if started != LogOnStatus::NotSet {
            return started;
        }
        self.dispatcher.process_until_break();
        self.status()
    }

    /// Whether the attempts are still running.
    pub fn is_done(&self) -> bool {
        self.state.borrow().is_done
    }

    /// `LoginHandler::status()`: how the login ended (or `NOT_SET` while it
    /// runs).
    pub fn status(&self) -> LogOnStatus {
        self.state.borrow().status
    }

    /// `serverMsg()`: the description the failure or the successful login
    /// assembled.
    pub fn server_msg(&self) -> String {
        self.state.borrow().server_msg.clone()
    }

    /// `errorMsg()`: the same string under the reference's alias.
    pub fn error_msg(&self) -> String {
        self.server_msg()
    }

    /// `isOnline()`: the BaseApp accepted the login and no log-off has run.
    pub fn is_online(&self) -> bool {
        self.state.borrow().online
    }

    /// `sessionKey()`: the key the BaseApp reply carried.
    pub fn session_key(&self) -> u32 {
        self.state.borrow().session_key
    }

    /// `replyRecord()`: the record the successful LoginApp reply carried
    /// (with the session key the BaseApp regenerated, once that leg won).
    pub fn reply_record(&self) -> LoginReplyRecord {
        self.state.borrow().reply_record
    }

    /// `enableEntities` (`server_connection.cpp:521-531`): tell the proxy
    /// this client is ready for entity traffic.
    pub fn enable_entities(&self) {
        let (interface, base_app_addr) = {
            let state = self.state.borrow();
            match &state.interface {
                Some(interface) if state.online => (Rc::clone(interface), state.base_app_addr),
                _ => return,
            }
        };
        let mut bundle = UdpBundle::new(0);
        bundle.start_message(&enable_entities_element(), ReliableType::No);
        interface.send(&base_app_addr, &mut bundle, None);
    }

    /// `disconnect` (`server_connection.cpp:551-605`): optionally tell the
    /// proxy (`disconnectClient`, reason 0) and drop the session state.
    /// The channel condemnation is the channel work's face; the interface
    /// stays for the next logon.
    pub fn disconnect(&self, inform_server: bool) {
        let online = {
            let state = self.state.borrow();
            match (&state.interface, state.online) {
                (Some(interface), true) => {
                    if inform_server {
                        let base_app_addr = state.base_app_addr;
                        let mut bundle = UdpBundle::new(0);
                        bundle.start_message(&disconnect_client_element(), ReliableType::No);
                        let mut body = BinaryStream::new();
                        body.write_u8(0); // reason not yet used.
                        bundle.write_bytes(body.as_bytes());
                        interface.send(&base_app_addr, &mut bundle, None);
                    }
                    true
                }
                _ => false,
            }
        };

        if online {
            {
                let mut state = self.state.borrow_mut();
                state.online = false;
                state.session_key = 0;
                state.stage = Stage::Done;
                state.is_done = true;
            }
            let handler = self.handler.borrow().clone();
            if let Some(handler) = handler {
                handler.on_logged_off();
            }
        }
    }

    /// `LoginHandler::sendNextRequest` (`login_handler.cpp:228-257`): one
    /// more attempt, with a retry timer armed behind it while the budget
    /// lasts.
    fn send_next_request(self: &Rc<Self>) {
        let attempt_num = {
            let mut state = self.state.borrow_mut();
            state.num_attempts += 1;
            state.num_attempts
        };

        // The next retry is armed only while attempts remain
        // (`login_handler.cpp:243-248`). A resend driven by a reply (not by
        // the timer firing) leaves the once-off armed, so the old handle is
        // cancelled before the new one replaces it.
        if attempt_num < self.policy.num_requests {
            if let Some(mut timer) = self.state.borrow_mut().retry_timer.take() {
                timer.cancel();
            }
            let handle = self.dispatcher.add_once_off_timer(
                (self.policy.retry_interval * 1_000_000.0) as i64,
                Rc::clone(&self.retry_pump) as Rc<dyn TimerHandler<u64>>,
                0,
                "ServerConnection::sendNextRequest",
            );
            self.state.borrow_mut().retry_timer = Some(handle);
        }

        let replies = Rc::new(AttemptReplies {
            conn: Rc::downgrade(self),
            attempt_num,
        });
        {
            let mut state = self.state.borrow_mut();
            state.children.push(ChildRequest {
                attempt_num,
                replies: Rc::clone(&replies),
            });
        }

        let (interface, addr, stage, response, params, login_key) = {
            let state = self.state.borrow();
            let interface = match &state.interface {
                Some(interface) => Rc::clone(interface),
                None => return,
            };
            let addr = match state.stage {
                Stage::BaseApp => state.base_app_addr,
                _ => state.login_app_addr,
            };
            // A solved challenge rides ahead of the login request
            // (`loginapp_login_request_protocol.cpp:108-118`): the
            // calculation duration as a float, then the response blob.
            let response = state.challenge.as_ref().map(|challenge| {
                let mut body = BinaryStream::new();
                body.write_f32(state.calc_duration);
                challenge.write_response_to_stream(&mut body);
                body
            });
            let params = state.params.clone();
            let login_key = state.reply_record.session_key();
            (interface, addr, state.stage, response, params, login_key)
        };

        let timeout_micros = (self.policy.timeout_interval * 1_000_000.0) as i32;
        let mut bundle = UdpBundle::new(0);

        match stage {
            Stage::LoginApp => {
                if let Some(response) = response {
                    bundle.start_message(&challenge_response_element(), ReliableType::No);
                    bundle.write_bytes(response.as_bytes());
                }

                bundle.start_request(
                    &login_element(),
                    Rc::clone(&replies) as Rc<dyn ReplyMessageHandler>,
                    attempt_num as usize,
                    timeout_micros,
                    ReliableType::No,
                );
                // `addRequestDataToStream`: the protocol version then the
                // params (`loginapp_login_request_protocol.cpp:132-143`).
                let mut body = BinaryStream::new();
                ClientServerProtocolVersion::current().write_to_stream(&mut body);
                if let Some(params) = &params {
                    params.add_to_stream(&mut body, LOG_ON_PARAMS_PASS_THRU);
                }
                bundle.write_bytes(body.as_bytes());
            }
            Stage::BaseApp => {
                // The login key and the attempt number
                // (`baseapp_login_request_protocol.cpp:184-191`).
                bundle.start_request(
                    &base_app_login_element(),
                    Rc::clone(&replies) as Rc<dyn ReplyMessageHandler>,
                    attempt_num as usize,
                    timeout_micros,
                    ReliableType::No,
                );
                let mut body = BinaryStream::new();
                body.write_u32(login_key);
                body.write_u8(attempt_num as u8);
                bundle.write_bytes(body.as_bytes());
            }
            _ => return,
        }

        interface.send(&addr, &mut bundle, None);
    }

    /// The reply a request's order delivered
    /// (`LoginRequest::handleMessage` -> `onReply`).
    fn on_reply_message(self: &Rc<Self>, attempt_num: u32, data: &mut BinaryStream) {
        // This reply's child left the pool when its order completed.
        self.drop_child(attempt_num);

        let stage = self.state.borrow().stage;
        match stage {
            Stage::LoginApp => self.on_login_app_reply(data),
            Stage::BaseApp => self.on_base_app_reply(data),
            _ => {}
        }
    }

    /// `LoginAppLoginRequestProtocol::onReply`
    /// (`loginapp_login_request_protocol.cpp:160-242`).
    fn on_login_app_reply(self: &Rc<Self>, data: &mut BinaryStream) {
        let Ok(status_value) = data.read_u8() else {
            self.fail(
                LogOnStatus::ConnectionFailed,
                "Failed to parse response from server",
            );
            return;
        };
        let Some(status) = LogOnStatus::from_u8(status_value) else {
            self.fail(
                LogOnStatus::ConnectionFailed,
                "Failed to parse response from server",
            );
            return;
        };

        if status == LogOnStatus::LoginChallengeIssued {
            self.on_challenge_from_stream(data);
            return;
        }

        if status != LogOnStatus::LoggedOn {
            // The rejection optionally names a description; the empty
            // fallbacks are the reference's own
            // (`loginapp_login_request_protocol.cpp:176-207`).
            let mut server_message = data.read_string().unwrap_or_default();
            if server_message.is_empty() {
                server_message = if status == LogOnStatus::LoginCustomDefinedError {
                    "Unspecified error".to_string()
                } else {
                    "Unelaborated error".to_string()
                };
            }
            self.fail(status, &server_message);
            return;
        }

        // `readReplyRecordFromStream`
        // (`loginapp_login_request_protocol.cpp:293-355`). The encrypted
        // form needs the client-side filter (BW-06-03); this machine reads
        // the cleartext form.
        if data.remaining() < LoginReplyRecord::stream_size() {
            self.fail(
                LogOnStatus::ConnectionFailed,
                "Insufficient data received from server",
            );
            return;
        }
        let mut record = LoginReplyRecord::new(NONE, 0);
        if !record.read_from_stream(data) {
            self.fail(
                LogOnStatus::ConnectionFailed,
                "Failed to parse response from server",
            );
            return;
        }
        let server_message = if data.remaining() > 0 {
            data.read_string().unwrap_or_default()
        } else {
            String::new()
        };
        if data.remaining() > 0 {
            // The reference checks `data.error()` after the reads
            // (`loginapp_login_request_protocol.cpp:336-348`); leftover
            // bytes the walk did not expect play that part here.
            self.fail(
                LogOnStatus::ConnectionFailed,
                "Failed to parse response from server",
            );
            return;
        }

        // `LoginHandler::onLoginAppLoginSuccess`
        // (`login_handler.cpp:446-491`): switch to the BaseApp leg.
        {
            let mut state = self.state.borrow_mut();
            state.reply_record = record;
            state.server_msg = server_message;
            state.base_app_addr = record.server_addr();
            state.num_attempts = 0;
            state.stage = Stage::BaseApp;
        }
        self.send_next_request();
    }

    /// `handleChallengeFromStream`
    /// (`loginapp_login_request_protocol.cpp:248-283`) +
    /// `LoginHandler::onLoginAppLoginChallengeIssued`
    /// (`login_handler.cpp:339-391`).
    fn on_challenge_from_stream(self: &Rc<Self>, data: &mut BinaryStream) {
        let challenge_type = data.read_string().unwrap_or_default();

        let Some(mut challenge) = create_challenge(&challenge_type) else {
            // The unknown-type path is the reference's own: an
            // unrecognised type fails the login
            // (`loginapp_login_request_protocol.cpp:259-272`).
            self.fail(
                LogOnStatus::LoginMalformedRequest,
                "Unrecognised challenge type received from the server",
            );
            return;
        };
        challenge.read_challenge_from_stream(data);

        if self.state.borrow().challenge.is_some() {
            // `login_handler.cpp:344-351`.
            self.fail(
                LogOnStatus::ConnectionFailed,
                "Got duplicate challenges from server",
            );
            return;
        }

        // The budget resets when the challenge lands
        // (`login_handler.cpp:389`) -- before the cancels below, so a
        // spent budget cannot fire exhaustion through the cancel
        // callbacks. The retry timer and the outstanding children are
        // done: the resend carries the answer instead
        // (`login_handler.cpp:354-355`).
        self.state.borrow_mut().num_attempts = 0;
        if let Some(mut timer) = self.state.borrow_mut().retry_timer.take() {
            timer.cancel();
        }
        let drained = std::mem::take(&mut self.state.borrow_mut().children);
        for child in drained {
            self.cancel_child(&child);
        }

        // No background task manager is wired: the challenge solves in the
        // foreground, the reference's no-task-manager arm
        // (`login_handler.cpp:369-374`).
        let started = Instant::now();
        let wait = challenge.solve_wait();
        if wait > Duration::ZERO {
            std::thread::sleep(wait);
        }
        let calc_duration = started.elapsed().as_secs_f32();

        {
            let mut state = self.state.borrow_mut();
            state.challenge = Some(challenge);
            state.calc_duration = calc_duration;
            // `onLoginChallengeCompleted` (`login_handler.cpp:389`): the
            // budget resets and the resend goes out.
            state.num_attempts = 0;
        }
        self.send_next_request();
    }

    /// `BaseAppLoginRequestProtocol::onReply`
    /// (`baseapp_login_request_protocol.cpp:211-249`).
    fn on_base_app_reply(self: &Rc<Self>, data: &mut BinaryStream) {
        let Ok(session_key) = data.read_u32() else {
            self.fail(
                LogOnStatus::ConnectionFailed,
                "Failed to de-stream response from BaseApp",
            );
            return;
        };

        // The key guards are `LoginHandler::onBaseAppLoginSuccess`'s
        // (`login_handler.cpp:526-541`).
        if session_key == 0 {
            self.fail(LogOnStatus::ConnectionFailed, "Got zero session key");
            return;
        }
        let (login_key, base_app_addr) = {
            let state = self.state.borrow();
            (state.reply_record.session_key(), state.base_app_addr)
        };
        if session_key == login_key {
            self.fail(LogOnStatus::ConnectionFailed, "Got unchanged session key");
            return;
        }

        {
            let mut state = self.state.borrow_mut();
            state.reply_record = LoginReplyRecord::new(base_app_addr, session_key);
            state.session_key = session_key;
            state.status = LogOnStatus::LoggedOn;
            state.online = true;
        }
        self.finish();
        let handler = self.handler.borrow().clone();
        if let Some(handler) = handler {
            handler.on_logged_on();
        }
    }

    /// `LoginHandler::onRequestFailed` (`login_handler.cpp:285-312`): an
    /// attempt died without a reply; exhaustion fires when the budget is
    /// spent and no child remains.
    fn on_request_failed(self: &Rc<Self>, attempt_num: u32) {
        if self.state.borrow().is_done {
            return;
        }
        self.drop_child(attempt_num);

        let (spent, empty, stage, addr, max) = {
            let state = self.state.borrow();
            (
                state.num_attempts >= self.policy.num_requests,
                state.children.is_empty(),
                state.stage,
                match state.stage {
                    Stage::BaseApp => state.base_app_addr,
                    _ => state.login_app_addr,
                },
                self.policy.num_requests,
            )
        };
        if !(spent && empty) {
            return;
        }

        match stage {
            Stage::LoginApp => {
                // `LoginAppLoginRequestProtocol::onAttemptsExhausted`
                // (`loginapp_login_request_protocol.cpp:61-93`); the
                // "(connection refused)" suffix rides the ICMP notice,
                // which is not ported.
                self.fail(
                    generated::NO_LOGINAPP_RESPONSE,
                    &format!("No response from LoginApp {}", addr.c_str()),
                );
            }
            Stage::BaseApp => {
                // `BaseAppLoginRequestProtocol::onAttemptsExhausted`
                // (`baseapp_login_request_protocol.cpp:164-171`).
                self.fail(
                    generated::NO_BASEAPP_RESPONSE,
                    &format!(
                        "Exhausted available attempts ({max}) to login to BaseApp {}",
                        addr.c_str()
                    ),
                );
            }
            _ => {}
        }
    }

    /// `LoginHandler::fail` (`login_handler.cpp:322-333`).
    fn fail(&self, status: LogOnStatus, message: &str) {
        {
            let mut state = self.state.borrow_mut();
            if state.is_done {
                return;
            }
            state.status = status;
            state.server_msg = message.to_string();
        }
        self.finish();
        let handler = self.handler.borrow().clone();
        if let Some(handler) = handler {
            handler.on_log_on_failure(status, message);
        }
    }

    /// `LoginHandler::finish` (`login_handler.cpp:181-216`): cancel the
    /// retry timer, cancel the outstanding child orders, break the
    /// dispatcher so a blocking login returns.
    fn finish(&self) {
        {
            let mut state = self.state.borrow_mut();
            state.is_done = true;
            state.stage = Stage::Done;
            if let Some(mut timer) = state.retry_timer.take() {
                timer.cancel();
            }
        }
        let drained = std::mem::take(&mut self.state.borrow_mut().children);
        for child in drained {
            self.cancel_child(&child);
        }
        self.dispatcher.break_processing(true);
    }

    /// Cancel one child's Mercury orders (`LoginRequest::finish`'s
    /// `cancelRequestsFor`).
    fn cancel_child(&self, child: &ChildRequest) {
        let manager = self.state.borrow().manager.clone();
        if let Some(manager) = manager {
            let replies = Rc::clone(&child.replies) as Rc<dyn ReplyMessageHandler>;
            manager.cancel_requests_for_handler(&replies, Reason::ShuttingDown);
        }
    }

    /// Remove one child from the pool (its order already completed, so no
    /// Mercury cancellation is needed).
    fn drop_child(&self, attempt_num: u32) {
        self.state
            .borrow_mut()
            .children
            .retain(|child| child.attempt_num != attempt_num);
    }
}

/// The retry timer's handler: `LoginHandler::handleTimeout` re-arms
/// `sendNextRequest` (`login_handler.cpp:644-647`). The machine is held
/// weakly: a pending timer cannot pin the connection alive.
struct RetryPump {
    conn: RefCell<Weak<ServerConnection>>,
}

impl TimerHandler<u64> for RetryPump {
    fn handle_timeout(&self, _handle: TimerHandle<u64>, _user: usize) {
        if let Some(conn) = self.conn.borrow().upgrade() {
            conn.send_next_request();
        }
    }
}

/// One child request's reply handler: `LoginRequest`'s
/// `ShutdownSafeReplyMessageHandler` half
/// (`login_request.cpp:466-495`).
struct AttemptReplies {
    conn: Weak<ServerConnection>,
    attempt_num: u32,
}

impl ReplyMessageHandler for AttemptReplies {
    fn handle_message(
        &self,
        _source: &Address,
        _header: &UnpackedMessageHeader,
        data: &mut BinaryStream,
        _arg: usize,
    ) {
        if let Some(conn) = self.conn.upgrade() {
            conn.on_reply_message(self.attempt_num, data);
        }
    }

    fn handle_exception(&self, exception: &NubException, _arg: usize) {
        if let Some(conn) = self.conn.upgrade() {
            conn.on_request_failed(self.attempt_num);
        }
        let _ = exception;
    }
}

/// The off-channel dispatch sink over the machine's table -- the client
/// twin of the server face's `LoginInterfaceDispatch`: strip the flags
/// word and, when the bundle carried a request, the first-request footer,
/// then walk the table.
struct ClientInterfaceDispatch {
    table: Rc<InterfaceTable>,
}

impl PacketSink for ClientInterfaceDispatch {
    fn process_packet(&self, addr: &Address, packet: &mut Packet) -> Reason {
        let first_request = if packet.has_flags(flags::HAS_REQUESTS) {
            match packet.strip_footer_u16() {
                Some(offset) if offset as usize <= packet.msg_end_offset() => Some(offset as usize),
                _ => return Reason::CorruptedPacket,
            }
        } else {
            None
        };
        let body = &mut packet.data_mut()[HEADER_SIZE..];
        dispatch_messages(&self.table, addr, body, first_request)
    }
}

/// The cipher key the params carry: sixteen printable hex chars from the
/// system entropy pool (eight random bytes, `DEFAULT_KEY_SIZE` bytes'
/// worth). The reference streams raw `RAND_bytes` output through a
/// `BW::string`; a Rust `String` needs valid UTF-8, so the port streams
/// the hex -- same length on the wire, printable bytes in the carrier.
fn generate_cipher_key() -> String {
    let mut bytes = [0u8; 8];
    if read_urandom(&mut bytes).is_err() {
        // No entropy pool: derive from the process id so the key is still
        // non-empty and per-process.
        let pid = std::process::id().to_le_bytes();
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = pid[index % pid.len()] ^ (index as u8).wrapping_mul(31);
        }
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The params' nonce: the reference seeds it from `std::rand()`
/// (`LogOnParams`' constructor); the port seeds it from the entropy pool
/// with a zero fallback.
fn generate_nonce() -> u32 {
    let mut bytes = [0u8; 4];
    if read_urandom(&mut bytes).is_err() {
        return 0;
    }
    u32::from_le_bytes(bytes)
}

/// Fill `bytes` from the entropy pool.
fn read_urandom(bytes: &mut [u8]) -> std::io::Result<()> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")?.read_exact(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log_on_status::generated;
    use std::cell::RefCell;
    use std::net::UdpSocket;
    use std::sync::{Arc, Mutex, atomic::AtomicBool};

    const LOOPBACK_IP: u32 = 0x0100_007f; // 127.0.0.1, network byte order.

    // -- the stub's view of the client's bundle --------------------------

    /// One message walked off a datagram.
    #[derive(Debug)]
    struct ParsedMessage {
        id: u8,
        /// The reply order a request carries; `None` on a plain message.
        reply_id: Option<i32>,
        body: Vec<u8>,
    }

    /// The message styles one leg sends: `Some(size)` is a fixed-length
    /// element of that size, `None` a variable-length one carrying a
    /// two-byte length field.
    fn style_of(styles: &[(u8, Option<usize>)], id: u8) -> Option<usize> {
        styles
            .iter()
            .find(|(style_id, _)| *style_id == id)
            .map(|(_, size)| *size)
            .unwrap_or_else(|| panic!("stub has no style for element id {id}"))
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
                    let len = u16::from_le_bytes(datagram[cursor..cursor + 2].try_into().unwrap())
                        as usize;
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

    /// Walk the client's off-channel bundle: `[flags u16][messages...]
    /// [footer u16]`. Plain messages sit before the first request; the
    /// requests hang off the chain the first-request footer names, each
    /// carrying `[reply id i32][next u16]` after its header and each
    /// `next` naming the following request's id byte (0 ends the chain).
    fn parse_bundle(datagram: &[u8], styles: &[(u8, Option<usize>)]) -> Vec<ParsedMessage> {
        let flags_word = u16::from_le_bytes(datagram[0..2].try_into().unwrap());
        let mut messages = Vec::new();
        if flags_word & flags::HAS_REQUESTS == 0 {
            parse_plains(&mut messages, datagram, 2, datagram.len(), styles);
            return messages;
        }
        let first_request =
            u16::from_le_bytes(datagram[datagram.len() - 2..].try_into().unwrap()) as usize;
        parse_plains(&mut messages, datagram, 2, first_request, styles);
        let mut offset = first_request;
        let end = datagram.len() - 2;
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
                    let len =
                        u16::from_le_bytes(datagram[offset + 1..offset + 3].try_into().unwrap())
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

    /// The reply frame the stub answers with: `[flags 0][0xFF id]
    /// [4-byte length][4-byte reply id][body]`, the length counting the
    /// reply id with the body.
    fn reply_frame(reply_id: i32, body: &[u8]) -> Vec<u8> {
        let mut frame = Vec::new();
        frame.extend_from_slice(&0u16.to_le_bytes());
        frame.push(mercury::interface_element::REPLY_MESSAGE_IDENTIFIER);
        frame.extend_from_slice(&((4 + body.len()) as u32).to_le_bytes());
        frame.extend_from_slice(&reply_id.to_le_bytes());
        frame.extend_from_slice(body);
        frame
    }

    // -- reply bodies ------------------------------------------------------

    fn session_key_body(key: u32) -> Vec<u8> {
        let mut body = BinaryStream::new();
        body.write_u32(key);
        body.as_bytes().to_vec()
    }

    /// The body of a challenge reply: the status byte, the type string,
    /// the challenge data.
    fn challenge_body(delay: f32) -> Vec<u8> {
        let mut body = BinaryStream::new();
        body.write_u8(LogOnStatus::LoginChallengeIssued.as_u8());
        body.write_string(crate::login_challenge::CHALLENGE_DELAY);
        body.write_f32(delay);
        body.as_bytes().to_vec()
    }

    fn unknown_challenge_body() -> Vec<u8> {
        let mut body = BinaryStream::new();
        body.write_u8(LogOnStatus::LoginChallengeIssued.as_u8());
        body.write_string("no_such_type");
        body.as_bytes().to_vec()
    }

    fn reject_body(status: LogOnStatus, message: &str) -> Vec<u8> {
        let mut body = BinaryStream::new();
        body.write_u8(status.as_u8());
        body.write_string(message);
        body.as_bytes().to_vec()
    }

    /// The success body: the status byte and the twelve-byte record
    /// naming `base_port`, with no server message.
    fn logged_on_body(base_port: u16) -> Vec<u8> {
        let mut body = BinaryStream::new();
        body.write_u8(LogOnStatus::LoggedOn.as_u8());
        LoginReplyRecord::new(Address::new(LOOPBACK_IP, htons(base_port)), 0xFEED_0001)
            .write_to_stream(&mut body);
        body.as_bytes().to_vec()
    }

    // -- the stub server ---------------------------------------------------

    /// A loopback UDP socket on an ephemeral port.
    fn bind_loopback() -> UdpSocket {
        UdpSocket::bind("127.0.0.1:0").expect("a loopback socket binds")
    }

    /// The LoginApp leg's element styles: `login` (id 0) and
    /// `challengeResponse` (id 2) are variable-length.
    fn login_app_styles() -> &'static [(u8, Option<usize>)] {
        &[(0, None), (2, None)]
    }

    /// The BaseApp leg's element styles: `baseAppLogin` (id 0) fixed 5,
    /// `enableEntities` (id 9) fixed 0, `disconnectClient` (id 11) fixed 1.
    fn base_app_styles() -> &'static [(u8, Option<usize>)] {
        &[(0, Some(5)), (9, Some(0)), (11, Some(1))]
    }

    /// Run the stub on `socket` until `end` flips: every datagram is
    /// parsed with `styles`, the messages handed to `answer`, and any
    /// bodies it returns are framed against the request's reply id and
    /// sent back. The thread is detached; the socket closes with the
    /// process.
    fn serve(
        socket: UdpSocket,
        styles: &'static [(u8, Option<usize>)],
        answer: Box<dyn FnMut(&[ParsedMessage]) -> Vec<Vec<u8>> + Send>,
        end: Arc<AtomicBool>,
    ) {
        socket
            .set_read_timeout(Some(std::time::Duration::from_millis(50)))
            .expect("a read timeout sets");
        std::thread::spawn(move || {
            let mut answer = answer;
            let mut buffer = [0u8; 2048];
            while !end.load(std::sync::atomic::Ordering::SeqCst) {
                let Ok((size, peer)) = socket.recv_from(&mut buffer) else {
                    continue;
                };
                let messages = parse_bundle(&buffer[..size], styles);
                let bodies = answer(&messages);
                let Some(reply_id) = messages.iter().rev().find_map(|m| m.reply_id) else {
                    continue;
                };
                for body in bodies {
                    socket
                        .send_to(&reply_frame(reply_id, &body), peer)
                        .expect("the stub replies");
                }
            }
        });
    }

    /// A silent stub: it reads datagrams so the client's sends do not
    /// error, but never answers.
    fn serve_silent(socket: UdpSocket, end: Arc<AtomicBool>) {
        socket
            .set_read_timeout(Some(std::time::Duration::from_millis(50)))
            .expect("a read timeout sets");
        std::thread::spawn(move || {
            let mut buffer = [0u8; 2048];
            while !end.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = socket.recv_from(&mut buffer);
            }
        });
    }

    // -- the test's ears ---------------------------------------------------

    /// `ServerConnectionHandler` that records what the machine told it.
    /// The callbacks all run inside `log_on` on the test's thread.
    #[derive(Default)]
    struct RecordingHandler {
        logged_on: std::sync::atomic::AtomicBool,
        logged_off: std::sync::atomic::AtomicBool,
        failures: RefCell<Vec<(LogOnStatus, String)>>,
    }

    impl ServerConnectionHandler for RecordingHandler {
        fn on_logged_off(&self) {
            self.logged_off
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        fn on_logged_on(&self) {
            self.logged_on
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        fn on_log_on_failure(&self, status: LogOnStatus, message: &str) {
            self.failures
                .borrow_mut()
                .push((status, message.to_string()));
        }
    }

    /// The policy the wire tests drive: two attempts, a short retry, so a
    /// silent server exhausts fast, and a generous per-request timeout so
    /// a working exchange never trips one.
    fn test_policy() -> LoginAttemptPolicy {
        LoginAttemptPolicy {
            num_requests: 2,
            timeout_interval: 2.0,
            retry_interval: 0.05,
        }
    }

    // -- pre-flight failures -------------------------------------------------

    #[test]
    fn a_host_that_does_not_resolve_fails_before_any_attempt() {
        let conn = ServerConnection::with_policy(test_policy());
        let status = conn.log_on_to(
            "256.256.256.256",
            "user",
            "pass",
            0,
            ConnectionTransport::Udp,
        );
        assert_eq!(status, LogOnStatus::DnsLookupFailed);
        assert_eq!(conn.server_msg(), "DNS lookup failed");
        assert!(conn.is_done());
        assert_eq!(conn.status(), LogOnStatus::DnsLookupFailed);
    }

    #[test]
    fn a_tcp_transport_is_refused_until_that_face_lands() {
        let conn = ServerConnection::with_policy(test_policy());
        let status = conn.log_on_to("127.0.0.1", "user", "pass", 0, ConnectionTransport::Tcp);
        assert_eq!(status, LogOnStatus::ConnectionFailed);
        assert_eq!(conn.server_msg(), "Only UDP logons are ported");
    }

    // -- the LoginApp leg ---------------------------------------------------

    #[test]
    fn silence_exhausts_the_login_app_budget() {
        let login_socket = bind_loopback();
        let login_port = login_socket.local_addr().unwrap().port();
        let end = Arc::new(AtomicBool::new(false));
        serve_silent(login_socket, Arc::clone(&end));

        let handler = Rc::new(RecordingHandler::default());
        let conn = ServerConnection::with_policy(test_policy());
        let status = conn.log_on(
            Rc::clone(&handler) as Rc<dyn ServerConnectionHandler>,
            &format!("127.0.0.1:{login_port}"),
            "user",
            "pass",
            0,
            ConnectionTransport::Udp,
        );
        assert_eq!(status, generated::NO_LOGINAPP_RESPONSE);
        assert_eq!(
            conn.server_msg(),
            format!("No response from LoginApp 127.0.0.1:{login_port}")
        );
        let failures = handler.failures.borrow();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].0, generated::NO_LOGINAPP_RESPONSE);
        assert!(!handler.logged_on.load(std::sync::atomic::Ordering::SeqCst));
        end.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn a_rejection_carries_the_server_s_description() {
        let login_socket = bind_loopback();
        let login_port = login_socket.local_addr().unwrap().port();
        let end = Arc::new(AtomicBool::new(false));
        serve(
            login_socket,
            login_app_styles(),
            Box::new(move |_| {
                vec![reject_body(
                    LogOnStatus::LoginRejectedNoSuchUser,
                    "No such user",
                )]
            }),
            Arc::clone(&end),
        );
        let handler = Rc::new(RecordingHandler::default());
        let conn = ServerConnection::with_policy(test_policy());
        let status = conn.log_on(
            Rc::clone(&handler) as Rc<dyn ServerConnectionHandler>,
            &format!("127.0.0.1:{login_port}"),
            "user",
            "pass",
            0,
            ConnectionTransport::Udp,
        );
        assert_eq!(status, LogOnStatus::LoginRejectedNoSuchUser);
        assert_eq!(conn.server_msg(), "No such user");
        let failures = handler.failures.borrow();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0], (status, "No such user".to_string()));
        end.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn an_unelaborated_rejection_falls_back_to_the_reference_strings() {
        // The empty description falls back by status: the custom-defined
        // status says "Unspecified", every other rejection "Unelaborated".
        for (status, expected) in [
            (
                LogOnStatus::LoginRejectedInvalidPassword,
                "Unelaborated error",
            ),
            (LogOnStatus::LoginCustomDefinedError, "Unspecified error"),
        ] {
            let login_socket = bind_loopback();
            let login_port = login_socket.local_addr().unwrap().port();
            let end = Arc::new(AtomicBool::new(false));
            serve(
                login_socket,
                login_app_styles(),
                Box::new(move |_| vec![reject_body(status, "")]),
                Arc::clone(&end),
            );
            let conn = ServerConnection::with_policy(test_policy());
            let got = conn.log_on(
                Rc::new(RecordingHandler::default()) as Rc<dyn ServerConnectionHandler>,
                &format!("127.0.0.1:{login_port}"),
                "user",
                "pass",
                0,
                ConnectionTransport::Udp,
            );
            assert_eq!(got, status);
            assert_eq!(conn.server_msg(), expected);
            end.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[test]
    fn an_unrecognised_challenge_type_fails_the_login() {
        let login_socket = bind_loopback();
        let login_port = login_socket.local_addr().unwrap().port();
        let end = Arc::new(AtomicBool::new(false));
        serve(
            login_socket,
            login_app_styles(),
            Box::new(move |_| vec![unknown_challenge_body()]),
            Arc::clone(&end),
        );
        let conn = ServerConnection::with_policy(test_policy());
        let status = conn.log_on(
            Rc::new(RecordingHandler::default()) as Rc<dyn ServerConnectionHandler>,
            &format!("127.0.0.1:{login_port}"),
            "user",
            "pass",
            0,
            ConnectionTransport::Udp,
        );
        assert_eq!(status, LogOnStatus::LoginMalformedRequest);
        assert_eq!(
            conn.server_msg(),
            "Unrecognised challenge type received from the server"
        );
        end.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn a_delay_challenge_resets_the_budget_and_wins() {
        let login_socket = bind_loopback();
        let base_socket = bind_loopback();
        let base_port = base_socket.local_addr().unwrap().port();
        let login_port = login_socket.local_addr().unwrap().port();

        let end = Arc::new(AtomicBool::new(false));
        let base_end = Arc::new(AtomicBool::new(false));
        let base_end_for_serve = Arc::clone(&base_end);
        // The stub answers the first login request with a delay challenge
        // only after the client has burned retries waiting -- the login
        // must survive that spent budget (the reset
        // `login_handler.cpp:389` pins). The resend carries the
        // challengeResponse ahead of the login; the stub checks the echo
        // then hands out the record.
        let challenge_served = std::sync::atomic::AtomicBool::new(false);
        serve(
            login_socket,
            login_app_styles(),
            Box::new(move |messages| {
                let has_response = messages.iter().any(|m| m.id == 2 && m.reply_id.is_none());
                if !has_response {
                    if !challenge_served.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        std::thread::sleep(std::time::Duration::from_millis(300));
                        return vec![challenge_body(0.1)];
                    }
                    // A retry racing the challenge reply; the resend is
                    // still ahead of it.
                    return vec![];
                }
                let response = messages
                    .iter()
                    .find(|m| m.id == 2 && m.reply_id.is_none())
                    .expect("the resend carries the challenge response");
                let mut echo = BinaryStream::from_slice(&response.body);
                let duration = echo.read_f32().expect("the duration reads");
                assert!(duration >= 0.1, "the solve waited the delay: {duration}");
                assert_eq!(echo.read_f32().expect("the echo reads"), 0.1);
                vec![logged_on_body(base_port)]
            }),
            Arc::clone(&end),
        );
        serve(
            base_socket,
            base_app_styles(),
            Box::new(|_| vec![session_key_body(0xBEEF_0002)]),
            base_end_for_serve,
        );

        let handler = Rc::new(RecordingHandler::default());
        let conn = ServerConnection::with_policy(LoginAttemptPolicy {
            num_requests: 3,
            timeout_interval: 2.0,
            retry_interval: 0.05,
        });
        let status = conn.log_on(
            Rc::clone(&handler) as Rc<dyn ServerConnectionHandler>,
            &format!("127.0.0.1:{login_port}"),
            "user",
            "pass",
            0,
            ConnectionTransport::Udp,
        );
        assert_eq!(status, LogOnStatus::LoggedOn);
        assert_eq!(conn.session_key(), 0xBEEF_0002);
        end.store(true, std::sync::atomic::Ordering::SeqCst);
        base_end.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    // -- the BaseApp leg ---------------------------------------------------

    /// Every BaseApp-leg test runs the whole login once: the LoginApp
    /// stub always answers with a record naming `base_port`, and the
    /// BaseApp stub answers `key`.
    fn run_full_login(
        base_socket: UdpSocket,
        base_port: u16,
        key: u32,
        end_login: Arc<AtomicBool>,
        end_base: Arc<AtomicBool>,
    ) -> (Rc<ServerConnection>, Rc<RecordingHandler>, LogOnStatus) {
        let login_socket = bind_loopback();
        let login_port = login_socket.local_addr().unwrap().port();
        serve(
            login_socket,
            login_app_styles(),
            Box::new(move |_| vec![logged_on_body(base_port)]),
            Arc::clone(&end_login),
        );
        serve(
            base_socket,
            base_app_styles(),
            Box::new(move |_| vec![session_key_body(key)]),
            end_base,
        );

        let handler = Rc::new(RecordingHandler::default());
        let conn = ServerConnection::with_policy(test_policy());
        let status = conn.log_on(
            Rc::clone(&handler) as Rc<dyn ServerConnectionHandler>,
            &format!("127.0.0.1:{login_port}"),
            "user",
            "pass",
            0,
            ConnectionTransport::Udp,
        );
        (conn, handler, status)
    }

    #[test]
    fn a_zero_session_key_fails_the_login() {
        let base_socket = bind_loopback();
        let base_port = base_socket.local_addr().unwrap().port();
        let end_login = Arc::new(AtomicBool::new(false));
        let end_base = Arc::new(AtomicBool::new(false));
        let (conn, handler, status) = run_full_login(
            base_socket,
            base_port,
            0,
            Arc::clone(&end_login),
            Arc::clone(&end_base),
        );
        assert_eq!(status, LogOnStatus::ConnectionFailed);
        assert_eq!(conn.server_msg(), "Got zero session key");
        assert!(!conn.is_online());
        let failures = handler.failures.borrow();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].0, LogOnStatus::ConnectionFailed);
        end_login.store(true, std::sync::atomic::Ordering::SeqCst);
        end_base.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn an_unchanged_session_key_fails_the_login() {
        let base_socket = bind_loopback();
        let base_port = base_socket.local_addr().unwrap().port();
        let end_login = Arc::new(AtomicBool::new(false));
        let end_base = Arc::new(AtomicBool::new(false));
        let (conn, _handler, status) = run_full_login(
            base_socket,
            base_port,
            0xFEED_0001,
            Arc::clone(&end_login),
            Arc::clone(&end_base),
        );
        assert_eq!(status, LogOnStatus::ConnectionFailed);
        assert_eq!(conn.server_msg(), "Got unchanged session key");
        end_login.store(true, std::sync::atomic::Ordering::SeqCst);
        end_base.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn base_app_silence_exhausts_with_the_reference_wording() {
        let base_socket = bind_loopback();
        let base_port = base_socket.local_addr().unwrap().port();
        let end_login = Arc::new(AtomicBool::new(false));
        let end_base = Arc::new(AtomicBool::new(false));
        serve_silent(base_socket, Arc::clone(&end_base));
        // Run only the LoginApp leg against its stub: the leg-two policy
        // exhausts while the BaseApp stub stays silent. The login stub is
        // served inside this test's own scope.
        let login_socket = bind_loopback();
        let login_port = login_socket.local_addr().unwrap().port();
        serve(
            login_socket,
            login_app_styles(),
            Box::new(move |_| vec![logged_on_body(base_port)]),
            Arc::clone(&end_login),
        );

        let handler = Rc::new(RecordingHandler::default());
        let conn = ServerConnection::with_policy(LoginAttemptPolicy {
            num_requests: 2,
            timeout_interval: 0.3,
            retry_interval: 0.05,
        });
        let status = conn.log_on(
            Rc::clone(&handler) as Rc<dyn ServerConnectionHandler>,
            &format!("127.0.0.1:{login_port}"),
            "user",
            "pass",
            0,
            ConnectionTransport::Udp,
        );
        assert_eq!(status, generated::NO_BASEAPP_RESPONSE);
        assert_eq!(
            conn.server_msg(),
            format!("Exhausted available attempts (2) to login to BaseApp 127.0.0.1:{base_port}")
        );
        assert_eq!(
            conn.reply_record().session_key(),
            0xFEED_0001,
            "the leg-one record survives the failure"
        );
        end_login.store(true, std::sync::atomic::Ordering::SeqCst);
        end_base.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    // -- the whole chain ---------------------------------------------------

    #[test]
    fn the_full_chain_wins_and_tells_the_proxy() {
        let base_socket = bind_loopback();
        let base_port = base_socket.local_addr().unwrap().port();
        let end_login = Arc::new(AtomicBool::new(false));
        let end_base = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_for_stub = Arc::clone(&seen);
        serve(
            base_socket,
            base_app_styles(),
            Box::new(move |messages| {
                seen_for_stub
                    .lock()
                    .unwrap()
                    .extend(messages.iter().map(|m| m.id));
                for message in messages.iter() {
                    if message.reply_id.is_some() {
                        return vec![session_key_body(0xBEEF_0002)];
                    }
                }
                Vec::new()
            }),
            Arc::clone(&end_base),
        );
        let (conn, handler, status) = run_full_login_helper(base_port, Arc::clone(&end_login));
        assert_eq!(status, LogOnStatus::LoggedOn);
        assert!(conn.is_online());
        assert_eq!(conn.session_key(), 0xBEEF_0002);
        assert_eq!(
            conn.reply_record().session_key(),
            0xBEEF_0002,
            "the record carries the regenerated key"
        );
        assert_eq!(conn.reply_record().server_addr().ip, LOOPBACK_IP);
        assert!(handler.logged_on.load(std::sync::atomic::Ordering::SeqCst));
        assert!(handler.failures.borrow().is_empty());

        // The proxy hears enableEntities and the disconnect.
        conn.enable_entities();
        conn.disconnect(true);
        assert!(!conn.is_online());
        assert!(handler.logged_off.load(std::sync::atomic::Ordering::SeqCst));
        let deadline = Instant::now() + std::time::Duration::from_millis(2000);
        while seen.lock().unwrap().as_slice() != [0u8, 9, 11] {
            assert!(
                Instant::now() < deadline,
                "the proxy never saw {:?}",
                seen.lock().unwrap()
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        end_login.store(true, std::sync::atomic::Ordering::SeqCst);
        end_base.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// The full-chain test's LoginApp leg: a stub answering with a record
    /// naming `base_port`, and one blocking `log_on` against it.
    fn run_full_login_helper(
        base_port: u16,
        end_login: Arc<AtomicBool>,
    ) -> (Rc<ServerConnection>, Rc<RecordingHandler>, LogOnStatus) {
        let login_socket = bind_loopback();
        let login_port = login_socket.local_addr().unwrap().port();
        serve(
            login_socket,
            login_app_styles(),
            Box::new(move |_| vec![logged_on_body(base_port)]),
            end_login,
        );
        let handler = Rc::new(RecordingHandler::default());
        let conn = ServerConnection::with_policy(test_policy());
        let status = conn.log_on(
            Rc::clone(&handler) as Rc<dyn ServerConnectionHandler>,
            &format!("127.0.0.1:{login_port}"),
            "user",
            "pass",
            0,
            ConnectionTransport::Udp,
        );
        (conn, handler, status)
    }

    #[test]
    fn a_logon_while_online_is_refused_locally() {
        let base_socket = bind_loopback();
        let base_port = base_socket.local_addr().unwrap().port();
        let end_login = Arc::new(AtomicBool::new(false));
        let end_base = Arc::new(AtomicBool::new(false));
        let (conn, _handler, status) = run_full_login(
            base_socket,
            base_port,
            0xBEEF_0002,
            Arc::clone(&end_login),
            Arc::clone(&end_base),
        );
        assert_eq!(status, LogOnStatus::LoggedOn);
        assert!(conn.is_online());

        let status = conn.log_on_to("127.0.0.1", "user", "pass", 0, ConnectionTransport::Udp);
        assert_eq!(status, LogOnStatus::AlreadyOnlineLocally);
        assert_eq!(conn.server_msg(), "Already logged on");
        end_login.store(true, std::sync::atomic::Ordering::SeqCst);
        end_base.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}
