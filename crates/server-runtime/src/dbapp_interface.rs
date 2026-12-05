//! The DBApp's mercury interface: the `DBAppInterface` element table the
//! role serves on its own socket (`lib/db/dbapp_interface.hpp`), with the
//! two faces this port serves -- the `logOn` receive gate
//! (`dbapp_logon.rs`) and the `cellAppOverloadStatus` report.
//!
//! The ids follow the declaration order, which is how the reference
//! `InterfaceMinder` hands them out (`interface_minder.cpp:37`,
//! `id = elements_.size()`); the reference table declares every element in
//! one block, so the id each sender computes -- the LoginApp's
//! `logOn` forward is 8 (`db_login.rs`) -- is the id this table serves it
//! at. The styles and length params are the macro expansions
//! (`common_interface_macros.hpp:40-75`, `interface_macros.hpp:11-21`,
//! `221-224`): a struct message is `FIXED_LENGTH_MESSAGE` with
//! `sizeof(Args)`; `_STREAM_MSG` is `VARIABLE_LENGTH_MESSAGE` with a
//! 2-byte length; `_BIG_STREAM_MSG` the 4-byte length; `reviverPing` is
//! the reviver's variable-length ping (`reviver_subject.hpp:39-40`).
//!
//! The struct sizes are the reference `sizeof(Args)`: `Mercury::Address`
//! is ip, port, salt (8 bytes, `basictypes.hpp:271-282`); `ShutDownStage`
//! a plain enum (4, `lib/server/common.hpp:64`); `bool` 1;
//! `EntityTypeID` + `DatabaseID` 2 + 8 = 10 (`basictypes.hpp:185-191`);
//! `GameTime` a uint32 (4, `basictypes.hpp:88`). Elements whose reference
//! handlers need subsystems outside this port are declared but served
//! with no handler: an unserved id lands on the dispatch walk's
//! unhandled-id arm, the place an unserved id lands in the reference too.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use foundation::stream::BinaryStream;
use mercury::endpoint::Address;
use mercury::event_dispatcher::EventDispatcher;
use mercury::interface_element::{FIXED_LENGTH_MESSAGE, VARIABLE_LENGTH_MESSAGE};
use mercury::interface_minder::InterfaceMinder;
use mercury::interfaces::InputMessageHandler;
use mercury::network_interface::{InterfaceType, NetworkInterface};
use mercury::udp_bundle::{ReliableType, UdpBundle};
use mercury::unpacked_message_header::UnpackedMessageHeader;

use crate::dbapp::DbApp;
use crate::dbapp_logon::{LogOnDelegate, read_logon_request, write_failure_reply};
use crate::interface_dispatch::OffChannelDispatch;

/// `DBAppInterface::cellAppOverloadStatus`, counted in declaration order:
/// reviverPing 0, handleBaseAppMgrBirth 1, handleDBAppMgrBirth 2,
/// handleDBAppMgrDeath 3, handleBaseAppDeath 4, shutDown 5,
/// controlledShutDown 6, cellAppOverloadStatus 7.
pub const DB_APP_CELL_APP_OVERLOAD_STATUS_ELEMENT_ID: u8 = 7;

/// The `DBAppInterface` elements (`dbapp_interface.hpp`), in declaration
/// order -- which is the id order. The two served faces take their
/// handlers; every other element is declared unserved.
fn db_app_minder(
    cell_app_overload_status: Option<Rc<dyn InputMessageHandler>>,
    log_on: Option<Rc<dyn InputMessageHandler>>,
) -> InterfaceMinder {
    let minder = InterfaceMinder::new("DBAppInterface");
    minder.add("reviverPing", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder.add("handleBaseAppMgrBirth", FIXED_LENGTH_MESSAGE, 8, None);
    minder.add("handleDBAppMgrBirth", FIXED_LENGTH_MESSAGE, 8, None);
    minder.add("handleDBAppMgrDeath", FIXED_LENGTH_MESSAGE, 8, None);
    minder.add("handleBaseAppDeath", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder.add("shutDown", FIXED_LENGTH_MESSAGE, 0, None);
    minder.add("controlledShutDown", FIXED_LENGTH_MESSAGE, 4, None);
    minder.add(
        "cellAppOverloadStatus",
        FIXED_LENGTH_MESSAGE,
        1,
        cell_app_overload_status,
    );
    minder.add("logOn", VARIABLE_LENGTH_MESSAGE, 2, log_on);
    minder.add("authenticateAccount", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder.add("loadEntity", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder.add("writeEntity", VARIABLE_LENGTH_MESSAGE, 4, None);
    minder.add("deleteEntity", FIXED_LENGTH_MESSAGE, 10, None);
    minder.add("lookupEntity", FIXED_LENGTH_MESSAGE, 10, None);
    minder.add("lookupEntityByName", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder.add("lookupDBIDByName", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder.add("lookupEntities", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder.add("executeRawCommand", VARIABLE_LENGTH_MESSAGE, 4, None);
    minder.add("putIDs", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder.add("getIDs", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder.add("writeSpaces", VARIABLE_LENGTH_MESSAGE, 4, None);
    minder.add("writeGameTime", FIXED_LENGTH_MESSAGE, 4, None);
    minder.add("checkStatus", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder.add("secondaryDBRegistration", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder.add("updateSecondaryDBs", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder.add("getSecondaryDBDetails", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder.add("updateDBAppHash", VARIABLE_LENGTH_MESSAGE, 2, None);
    minder
}

/// `DBApp::cellAppOverloadStatus` (`dbapp.cpp:1956-1960`): the CellAppMgr
/// overload report lands on the flag the logOn gate reads.
struct OverloadStatusHandler {
    /// The role state, shared with the logOn face.
    db_app: Rc<RefCell<DbApp>>,
}

impl InputMessageHandler for OverloadStatusHandler {
    fn handle_message(
        &self,
        _source: &Address,
        _header: &mut UnpackedMessageHeader,
        data: &mut BinaryStream,
    ) {
        let Ok(overloaded) = data.read_u8() else {
            return;
        };
        self.db_app
            .borrow_mut()
            .load_tracking()
            .set_cell_apps_overloaded(overloaded != 0);
    }
}

/// `DBApp::logOn` on the wire: parse the forwarded request, run the gate
/// chain, and answer a rejection the way `DBApp::sendFailure`
/// (`dbapp.cpp:2301-2320`) does -- an off-channel bundle carrying the
/// reply id, the status byte and the description. A delegated request
/// draws no reply here; the delegate owns the request from there.
/// A body that does not parse is discarded: the reference's stream error
/// leaves the sendFailure path unreached.
struct LogOnReceiveHandler {
    /// The role state, shared with the overload face.
    db_app: Rc<RefCell<DbApp>>,
    /// `pBillingSystem_`: None until registration completes, which is the
    /// state the SERVER_NOT_READY gate answers.
    billing: Option<Rc<RefCell<dyn LogOnDelegate>>>,
    /// The role interface the failure leaves on; weak so the served table
    /// cannot pin it.
    interface: Weak<NetworkInterface>,
}

impl InputMessageHandler for LogOnReceiveHandler {
    fn handle_message(
        &self,
        source: &Address,
        header: &mut UnpackedMessageHeader,
        data: &mut BinaryStream,
    ) {
        let Some(request) = read_logon_request(data) else {
            return;
        };
        let src_addr = crate::login_request::ServerAddress {
            ip: source.ip,
            port: source.port,
            salt: 0,
        };
        let mut billing = self.billing.as_ref().map(|b| b.borrow_mut());
        let rejection = self.db_app.borrow_mut().handle_log_on(
            &request,
            src_addr,
            header.reply_id(),
            billing.as_deref_mut(),
            foundation::time::stamp_now(),
        );
        let Some(rejection) = rejection else {
            return;
        };
        let Some(interface) = self.interface.upgrade() else {
            return;
        };
        let mut payload = BinaryStream::new();
        write_failure_reply(&rejection, &mut payload);
        let mut bundle = UdpBundle::new(0);
        bundle.start_reply(header.reply_id(), ReliableType::No);
        bundle.write_bytes(payload.as_bytes());
        interface.send(source, &mut bundle, None);
    }
}

/// The DBApp's served interface: the socket the table rides.
pub struct DbAppInterface {
    /// The role's mercury interface.
    interface: Rc<NetworkInterface>,
}

impl DbAppInterface {
    /// The role interface, kept alive by the caller for the loop's
    /// lifetime.
    pub fn interface(&self) -> &Rc<NetworkInterface> {
        &self.interface
    }
}

/// Bring the interface up on the given port and serve the element table
/// onto it. `db_app` is the role state the served faces share; `billing`
/// registers the `LogOnDelegate` continuation, None until that subsystem
/// lands.
pub fn open(
    port: u16,
    address: &str,
    dispatcher: Rc<EventDispatcher>,
    db_app: Rc<RefCell<DbApp>>,
    billing: Option<Rc<RefCell<dyn LogOnDelegate>>>,
) -> Rc<DbAppInterface> {
    let (interface, _receiver) =
        NetworkInterface::new_on_dispatcher(InterfaceType::Internal, dispatcher, port, address);

    let table = Rc::new(mercury::interface_table::InterfaceTable::new());
    let overload: Rc<dyn InputMessageHandler> = Rc::new(OverloadStatusHandler {
        db_app: Rc::clone(&db_app),
    });
    let log_on: Rc<dyn InputMessageHandler> = Rc::new(LogOnReceiveHandler {
        db_app: Rc::clone(&db_app),
        billing,
        interface: Rc::downgrade(&interface),
    });
    db_app_minder(Some(overload), Some(log_on)).register_with_interface(&table);

    // The off-channel datagrams reach the table through this sink; the
    // interface keeps it until the interface itself dies.
    interface.set_packet_sink(Some(Rc::new(OffChannelDispatch {
        table: Rc::clone(&table),
    })));

    Rc::new(DbAppInterface { interface })
}

#[cfg(test)]
mod tests {
    use super::*;

    use entitydef::entity_map::EntityDescriptionMap;
    use mercury::packet::{Packet, flags};
    use mercury::packet_receiver::PacketSink;

    use crate::dbapp_logon::DbAppStatus;
    use crate::loginapp::LogOnStatus;

    const LOOPBACK: u32 = 0x0100_007f;

    /// A running DBApp with the empty def set registered and no billing
    /// delegate.
    fn running_db_app() -> Rc<RefCell<DbApp>> {
        let mut app = DbApp::init_from_type_name("xml").unwrap();
        app.register_defs(&EntityDescriptionMap::new());
        app.set_status(DbAppStatus::Running);
        Rc::new(RefCell::new(app))
    }

    /// The `logOn` request datagram: `HAS_REQUESTS`, the element id byte
    /// and two-byte length field, the request preamble (reply id,
    /// next-request link), the body, and the first-request footer.
    fn logon_request_datagram(reply_id: i32, body: &[u8]) -> Vec<u8> {
        let mut datagram = Vec::new();
        datagram.extend_from_slice(&flags::HAS_REQUESTS.to_le_bytes());
        datagram.push(crate::db_login::DB_APP_LOG_ON_ELEMENT_ID);
        datagram.extend_from_slice(&(body.len() as u16).to_le_bytes());
        datagram.extend_from_slice(&reply_id.to_le_bytes());
        datagram.extend_from_slice(&0u16.to_le_bytes()); // no next request
        datagram.extend_from_slice(body);
        datagram.extend_from_slice(&(mercury::packet::HEADER_SIZE as u16).to_le_bytes());
        datagram
    }

    /// The `logOn` body: source address then params, as the LoginApp
    /// forwards it.
    fn logon_body(digest: [u8; 16]) -> Vec<u8> {
        let mut params = crate::loginapp::LogOnParams::with_credentials("alice", "pw", "key");
        params.set_digest(digest);
        let mut body = BinaryStream::new();
        crate::db_login::write_logon_request(
            &crate::login_request::ServerAddress::new(0x0100_0007, 40000, 0x1234),
            &params,
            &mut body,
        );
        body.as_bytes().to_vec()
    }

    /// A `std` client socket bound on the loopback.
    fn client_socket() -> std::net::UdpSocket {
        let client = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind the client");
        client
            .set_read_timeout(Some(std::time::Duration::from_millis(300)))
            .expect("arm the client timeout");
        client
    }

    /// The client socket's address in Mercury terms.
    fn client_address(client: &std::net::UdpSocket) -> Address {
        let addr = client.local_addr().expect("client address");
        Address::new(
            platform::socket::inet_aton("127.0.0.1").expect("loopback parses"),
            platform::socket::htons(addr.port()),
        )
    }

    /// Try to read one datagram; `None` after the timeout.
    fn recv(client: &std::net::UdpSocket) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; 2048];
        match client.recv_from(&mut buf) {
            Ok((n, _)) => Some(buf[..n].to_vec()),
            Err(_) => None,
        }
    }

    /// The reply frame's body: `[flags 2][reply id byte][4-byte length]
    /// [4-byte reply id][body]`, the length counting the reply id with
    /// the body. Answers `(reply id, body)`.
    fn reply_frame(reply: &[u8]) -> (i32, Vec<u8>) {
        assert_eq!(
            u16::from_le_bytes(reply[0..2].try_into().unwrap()),
            0,
            "an off-channel reply carries no flags"
        );
        assert_eq!(
            reply[2],
            mercury::interface_element::REPLY_MESSAGE_IDENTIFIER,
            "the reply id byte"
        );
        let length = u32::from_le_bytes(reply[3..7].try_into().unwrap()) as usize;
        let reply_id = i32::from_le_bytes(reply[7..11].try_into().unwrap());
        (reply_id, reply[11..11 + length - 4].to_vec())
    }

    // -- the element table ---------------------------------------------

    /// The 27 elements in declaration order with the styles the macros
    /// expand to; the served faces carry their handlers.
    #[test]
    fn the_dbapp_interface_elements_match_the_reference() {
        let minder = db_app_minder(None, None);
        assert_eq!(minder.len(), 27, "the reference table's element count");

        let expected: &[(&str, i8, i32)] = &[
            ("reviverPing", VARIABLE_LENGTH_MESSAGE, 2),
            ("handleBaseAppMgrBirth", FIXED_LENGTH_MESSAGE, 8),
            ("handleDBAppMgrBirth", FIXED_LENGTH_MESSAGE, 8),
            ("handleDBAppMgrDeath", FIXED_LENGTH_MESSAGE, 8),
            ("handleBaseAppDeath", VARIABLE_LENGTH_MESSAGE, 2),
            ("shutDown", FIXED_LENGTH_MESSAGE, 0),
            ("controlledShutDown", FIXED_LENGTH_MESSAGE, 4),
            ("cellAppOverloadStatus", FIXED_LENGTH_MESSAGE, 1),
            ("logOn", VARIABLE_LENGTH_MESSAGE, 2),
            ("authenticateAccount", VARIABLE_LENGTH_MESSAGE, 2),
            ("loadEntity", VARIABLE_LENGTH_MESSAGE, 2),
            ("writeEntity", VARIABLE_LENGTH_MESSAGE, 4),
            ("deleteEntity", FIXED_LENGTH_MESSAGE, 10),
            ("lookupEntity", FIXED_LENGTH_MESSAGE, 10),
            ("lookupEntityByName", VARIABLE_LENGTH_MESSAGE, 2),
            ("lookupDBIDByName", VARIABLE_LENGTH_MESSAGE, 2),
            ("lookupEntities", VARIABLE_LENGTH_MESSAGE, 2),
            ("executeRawCommand", VARIABLE_LENGTH_MESSAGE, 4),
            ("putIDs", VARIABLE_LENGTH_MESSAGE, 2),
            ("getIDs", VARIABLE_LENGTH_MESSAGE, 2),
            ("writeSpaces", VARIABLE_LENGTH_MESSAGE, 4),
            ("writeGameTime", FIXED_LENGTH_MESSAGE, 4),
            ("checkStatus", VARIABLE_LENGTH_MESSAGE, 2),
            ("secondaryDBRegistration", VARIABLE_LENGTH_MESSAGE, 2),
            ("updateSecondaryDBs", VARIABLE_LENGTH_MESSAGE, 2),
            ("getSecondaryDBDetails", VARIABLE_LENGTH_MESSAGE, 2),
            ("updateDBAppHash", VARIABLE_LENGTH_MESSAGE, 2),
        ];
        for (id, (name, style, param)) in expected.iter().enumerate() {
            let element = minder.interface_element(id as u8);
            assert_eq!(element.name(), *name, "element {id}");
            assert_eq!(element.length_style(), *style, "{} length style", name);
            assert_eq!(element.length_param(), *param, "{} length param", name);
            assert!(element.handler().is_none(), "{} was built unserved", name);
        }
    }

    /// The served ids match the pins the senders compute: the LoginApp's
    /// forward is element 8 (`db_login.rs`), the overload report 7.
    #[test]
    fn the_served_ids_match_the_sender_pins() {
        assert_eq!(
            crate::db_login::DB_APP_LOG_ON_ELEMENT_ID,
            8,
            "the forward the LoginApp sends"
        );
        assert_eq!(DB_APP_CELL_APP_OVERLOAD_STATUS_ELEMENT_ID, 7);
        let overload: Rc<dyn InputMessageHandler> = Rc::new(OverloadStatusHandler {
            db_app: running_db_app(),
        });
        let minder = db_app_minder(Some(overload), None);
        assert!(
            minder
                .interface_element(DB_APP_CELL_APP_OVERLOAD_STATUS_ELEMENT_ID)
                .handler()
                .is_some()
        );
    }

    /// An unserved id takes the discard arm, the place an unserved id
    /// lands in the reference too.
    #[test]
    fn an_unserved_dbapp_id_takes_the_discard_arm() {
        let table = Rc::new(mercury::interface_table::InterfaceTable::new());
        db_app_minder(None, None).register_with_interface(&table);
        let sink = OffChannelDispatch {
            table: Rc::clone(&table),
        };
        let addr = Address::new(LOOPBACK, platform::socket::htons(1234));

        for (id, name) in [(1u8, "handleBaseAppMgrBirth"), (8u8, "logOn")] {
            let mut packet = Packet::new();
            packet.set_body_size(mercury::packet::HEADER_SIZE + 1);
            packet.buffer_mut()[mercury::packet::HEADER_SIZE] = id;
            assert_eq!(
                sink.process_packet(&addr, &mut packet),
                mercury::misc::Reason::NonexistentEntry,
                "{name} is unserved and discards the bundle"
            );
        }
    }

    // -- the overload report -------------------------------------------

    /// `cellAppOverloadStatus` lands on the flag the logOn gate reads
    /// (`dbapp.cpp:1959`).
    #[test]
    fn an_overload_report_sets_the_flag() {
        let db_app = running_db_app();
        let handler = OverloadStatusHandler {
            db_app: Rc::clone(&db_app),
        };
        let mut header = UnpackedMessageHeader::new(1);
        header.set_length(1);

        assert!(!db_app.borrow_mut().load_tracking().cell_apps_overloaded());
        let mut body = BinaryStream::new();
        body.write_u8(1);
        handler.handle_message(&mercury::endpoint::NONE, &mut header, &mut body);
        assert!(db_app.borrow_mut().load_tracking().cell_apps_overloaded());

        let mut body = BinaryStream::new();
        body.write_u8(0);
        handler.handle_message(&mercury::endpoint::NONE, &mut header, &mut body);
        assert!(!db_app.borrow_mut().load_tracking().cell_apps_overloaded());
    }

    // -- the logOn receive face ----------------------------------------

    /// The digest gate answers over the real datagram path: a `logOn`
    /// whose digest does not match the registered defs comes back with
    /// the reply id the request carried, the status byte and the
    /// reference text.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_digest_mismatch_answers_over_the_datagram_path() {
        let dispatcher = Rc::new(EventDispatcher::new());
        let interface = open(
            0,
            "127.0.0.1",
            Rc::clone(&dispatcher),
            running_db_app(),
            None,
        );
        let host_port = platform::socket::ntohs(interface.interface().address().port);

        let client = client_socket();
        client
            .send_to(
                &logon_request_datagram(9, &logon_body([7; 16])),
                ("127.0.0.1", host_port),
            )
            .expect("send the logOn");
        assert!(
            dispatcher.poller().process_pending_events(0.1) >= 1,
            "the logOn surfaced through the poller"
        );

        let reply = recv(&client).expect("the rejection replies");
        let (reply_id, body) = reply_frame(&reply);
        assert_eq!(reply_id, 9, "the request's reply id");
        let mut read = BinaryStream::from_slice(&body);
        assert_eq!(
            read.read_u8().ok(),
            Some(LogOnStatus::LoginRejectedBadDigest as u8)
        );
        assert_eq!(
            read.read_string().ok().as_deref(),
            Some("Defs digest mismatch.")
        );
    }

    /// A well-formed request that passes the digest gate on a running app
    /// with no billing delegate answers SERVER_NOT_READY -- the state the
    /// reference answers before DBAppMgr registration completes.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_request_without_billing_answers_not_ready_over_the_wire() {
        let db_app = running_db_app();
        let dispatcher = Rc::new(EventDispatcher::new());
        let interface = open(
            0,
            "127.0.0.1",
            Rc::clone(&dispatcher),
            Rc::clone(&db_app),
            None,
        );
        let host_port = platform::socket::ntohs(interface.interface().address().port);

        let digest = *db_app.borrow().defs_digest();
        let client = client_socket();
        client
            .send_to(
                &logon_request_datagram(11, &logon_body(digest)),
                ("127.0.0.1", host_port),
            )
            .expect("send the logOn");
        assert!(
            dispatcher.poller().process_pending_events(0.1) >= 1,
            "the logOn surfaced through the poller"
        );

        let reply = recv(&client).expect("the rejection replies");
        let (reply_id, body) = reply_frame(&reply);
        assert_eq!(reply_id, 11);
        let mut read = BinaryStream::from_slice(&body);
        assert_eq!(
            read.read_u8().ok(),
            Some(LogOnStatus::LoginRejectedServerNotReady as u8)
        );
        assert_eq!(
            read.read_string().ok().as_deref(),
            Some("Server not ready.")
        );
    }

    /// A delegated request draws no reply: the gates passed and the
    /// delegate owns the request, with the source address and the reply
    /// id handed over.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_delegated_request_draws_no_reply_and_reaches_the_delegate() {
        use crate::dbapp_logon::LogOnRequest as Req;
        use std::cell::RefCell as Cell2;

        struct Recorder {
            calls: Vec<(String, crate::login_request::ServerAddress, i32)>,
        }
        impl LogOnDelegate for Recorder {
            fn login(
                &mut self,
                request: &Req,
                src_addr: crate::login_request::ServerAddress,
                reply_id: i32,
            ) {
                self.calls
                    .push((request.params.username().to_owned(), src_addr, reply_id));
            }
        }

        let db_app = running_db_app();
        let delegate = Rc::new(Cell2::new(Recorder { calls: Vec::new() }));
        let dispatcher = Rc::new(EventDispatcher::new());
        let interface = open(
            0,
            "127.0.0.1",
            Rc::clone(&dispatcher),
            Rc::clone(&db_app),
            Some(Rc::clone(&delegate) as Rc<RefCell<dyn LogOnDelegate>>),
        );
        let host_port = platform::socket::ntohs(interface.interface().address().port);

        let digest = *db_app.borrow().defs_digest();
        let client = client_socket();
        let addr = client_address(&client);
        client
            .send_to(
                &logon_request_datagram(13, &logon_body(digest)),
                ("127.0.0.1", host_port),
            )
            .expect("send the logOn");
        assert!(
            dispatcher.poller().process_pending_events(0.1) >= 1,
            "the logOn surfaced through the poller"
        );

        assert!(
            recv(&client).is_none(),
            "a delegated request draws no reply"
        );
        assert_eq!(delegate.borrow().calls.len(), 1);
        assert_eq!(delegate.borrow().calls[0].0, "alice");
        assert_eq!(delegate.borrow().calls[0].1.ip, addr.ip);
        assert_eq!(delegate.borrow().calls[0].1.port, addr.port);
        assert_eq!(delegate.borrow().calls[0].2, 13, "the request's reply id");
    }

    /// A body that does not parse is discarded with no reply.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_short_body_is_discarded_without_a_reply() {
        let dispatcher = Rc::new(EventDispatcher::new());
        let interface = open(
            0,
            "127.0.0.1",
            Rc::clone(&dispatcher),
            running_db_app(),
            None,
        );
        let host_port = platform::socket::ntohs(interface.interface().address().port);

        let client = client_socket();
        client
            .send_to(
                &logon_request_datagram(15, &[1, 2, 3]),
                ("127.0.0.1", host_port),
            )
            .expect("send the short logOn");
        assert!(
            dispatcher.poller().process_pending_events(0.1) >= 1,
            "the logOn surfaced through the poller"
        );
        assert!(recv(&client).is_none(), "nothing to reply with");
    }
}
