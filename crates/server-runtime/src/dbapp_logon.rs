//! The DBApp `logOn` receive side (`server/dbapp/dbapp.cpp`).
//!
//! The LoginApp forwards a login as `dbBundle << source << *pParams`
//! (`db_login.rs` carries that sending side and the reply decoder). The
//! reference receive handler parses the proxy address and the params, then
//! `DBApp::logOn` runs the synchronous gate chain before the async
//! continuation (`dbapp.cpp:2025-2115`), in order:
//!
//! 1. the params digest must match the definition-set digest
//!    (`LOGIN_REJECTED_BAD_DIGEST`, "Defs digest mismatch.");
//! 2. the app must be `RUNNING` (`LOGIN_REJECTED_SERVER_NOT_READY`,
//!    "Server not ready.");
//! 3. a billing system must be registered — "We haven't finished
//!    registering with DBAppMgr yet, or we have not finished recovering
//!    after a DBApp Alpha death" (`LOGIN_REJECTED_SERVER_NOT_READY`,
//!    "Server not ready.");
//! 4. the app itself must not have stayed overloaded past the tolerance
//!    period (`LOGIN_REJECTED_DBAPP_OVERLOAD`, "DBApp is overloaded.");
//! 5. no CellApp may be overloaded (`LOGIN_REJECTED_CELLAPP_OVERLOAD`,
//!    "At least one CellApp is overloaded.").
//!
//! What passes the gates is `LoginHandler::login` — the billing lookup and
//! the entity-load chain (`server/dbapp/login_handler.cpp`), which needs
//! subsystems outside this gate. They sit behind the [`LogOnDelegate`]
//! seam: until a billing delegate is registered the DBApp answers gate 3,
//! which is the behavior the reference itself shows before DBAppMgr
//! registration completes. A body that does not parse never reaches the
//! gates; the transport owns that face.

use foundation::stream::BinaryStream;

use crate::dbapp::DbApp;
use crate::login_request::ServerAddress;
use crate::loginapp::{LogOnParams, LogOnStatus};

/// `sendFailure` text for the digest gate (`dbapp.cpp:2035`).
pub const DEFS_DIGEST_MISMATCH: &str = "Defs digest mismatch.";
/// `sendFailure` text for the status and billing gates
/// (`dbapp.cpp:2056`, `dbapp.cpp:2071`).
pub const SERVER_NOT_READY: &str = "Server not ready.";
/// `sendFailure` text for the self-overload gate (`dbapp.cpp:2094`).
pub const DBAPP_OVERLOAD_MESSAGE: &str = "DBApp is overloaded.";
/// `sendFailure` text for the CellApp-overload gate (`dbapp.cpp:2107`).
pub const CELLAPP_OVERLOAD_MESSAGE: &str = "At least one CellApp is overloaded.";

/// The forwarded request: `data >> addrForProxy >> *pParams`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogOnRequest {
    /// `addrForProxy`: the baseapp mailbox address the login handler hands
    /// the entity over to.
    pub addr_for_proxy: ServerAddress,
    /// The logon params.
    pub params: LogOnParams,
}

/// `DBApp::logOn` (the mercury handler): `data >> addrForProxy >> *pParams`.
/// `None` when the body runs out — the stream error the reference leaves to
/// its caller.
pub fn read_logon_request(stream: &mut BinaryStream) -> Option<LogOnRequest> {
    let mut addr_for_proxy = ServerAddress::NONE;
    if !addr_for_proxy.read_from_stream(stream) {
        return None;
    }
    let mut params = LogOnParams::new();
    if !params.read_from_stream(stream) {
        return None;
    }
    Some(LogOnRequest {
        addr_for_proxy,
        params,
    })
}

/// The failure a gate produced: what `DBApp::sendFailure`
/// (`dbapp.cpp:2301-2320`) writes on the reply — the status byte then the
/// description, the exact payload [`crate::db_login::handle_db_reply`]
/// decodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogOnRejection {
    /// The `LogOnStatus` byte.
    pub status: u8,
    /// The description string.
    pub message: &'static str,
}

/// `DBApp::sendFailure` payload: the status byte then the description.
pub fn write_failure_reply(rejection: &LogOnRejection, stream: &mut BinaryStream) {
    stream.write_u8(rejection.status);
    let _ = stream.write_string(rejection.message);
}

/// The continuation the gates hand a passing request to: the reference
/// constructs the `LoginHandler` and calls `login()`
/// (`dbapp.cpp:2112-2115`). The DBApp registers its billing system only
/// once DBAppMgr registration completes — until then the gate above the
/// seam answers `SERVER_NOT_READY`.
pub trait LogOnDelegate {
    /// `LoginHandler::login`.
    fn login(&mut self, request: &LogOnRequest, src_addr: ServerAddress, reply_id: i32);
}

impl DbApp {
    /// `DBApp::logOn` (`dbapp.cpp:2048-2115`) over an already parsed
    /// [`read_logon_request`].
    ///
    /// Runs the synchronous gate chain in the reference's order and hands
    /// the request to `billing` when all pass. `Some(rejection)` means a
    /// gate failed and the caller sends the [`write_failure_reply`] payload
    /// back on the mercury reply; `None` means the request was delegated.
    /// `now` is the port's nanosecond stamp clock.
    pub fn handle_log_on<D: LogOnDelegate + ?Sized>(
        &mut self,
        request: &LogOnRequest,
        src_addr: ServerAddress,
        reply_id: i32,
        billing: Option<&mut D>,
        now: u64,
    ) -> Option<LogOnRejection> {
        // 1. `pParams->digest() != getEntityDefs().getDigest()` — a raw
        // 16-byte compare (`MD5::Digest::operator==`).
        if request.params.digest() != self.defs_digest() {
            return Some(LogOnRejection {
                status: LogOnStatus::LoginRejectedBadDigest as u8,
                message: DEFS_DIGEST_MISMATCH,
            });
        }

        // 2. `status_.status() != DBStatus::RUNNING`.
        if self.status() != crate::dbapp_logon::DbAppStatus::Running {
            return Some(LogOnRejection {
                status: LogOnStatus::LoginRejectedServerNotReady as u8,
                message: SERVER_NOT_READY,
            });
        }

        // 3. `!pBillingSystem_`.
        let Some(billing) = billing else {
            return Some(LogOnRejection {
                status: LogOnStatus::LoginRejectedServerNotReady as u8,
                message: SERVER_NOT_READY,
            });
        };

        // 4. `calculateOverloaded(curLoad_ > maxLoad())`.
        if self.load_tracking().calculate_overloaded(now) {
            return Some(LogOnRejection {
                status: LogOnStatus::LoginRejectedDbAppOverload as u8,
                message: DBAPP_OVERLOAD_MESSAGE,
            });
        }

        // 5. `hasOverloadedCellApps_`.
        if self.load_tracking().cell_apps_overloaded() {
            return Some(LogOnRejection {
                status: LogOnStatus::LoginRejectedCellAppOverload as u8,
                message: CELLAPP_OVERLOAD_MESSAGE,
            });
        }

        // The gates passed: `new LoginHandler(...); pHandler->login()`.
        billing.login(request, src_addr, reply_id);
        None
    }
}

/// `DBStatus` (`lib/db_storage/db_status.hpp`): the DBApp lifecycle state,
/// in declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum DbAppStatus {
    /// `STARTING`.
    Starting = 0,
    /// `STARTUP_CONSOLIDATING`.
    StartupConsolidating = 1,
    /// `WAITING_FOR_APPS`.
    WaitingForApps = 2,
    /// `RESTORING_STATE`.
    RestoringState = 3,
    /// `RUNNING`.
    Running = 4,
    /// `SHUTTING_DOWN`.
    ShuttingDown = 5,
    /// `SHUTDOWN_CONSOLIDATING`.
    ShutdownConsolidating = 6,
}

/// The DBApp's load tracking: `curLoad_`, `overloadStartTime_` and
/// `hasOverloadedCellApps_` (`dbapp.hpp`), with the LoginConditionsConfig
/// thresholds (`server/dbapp/login_conditions_config.cpp`: `maxLoad`
/// defaults to 1.0 at `loginConditions/dbApp/maxLoad`, and
/// `overloadTolerancePeriod` to 5.0 seconds).
#[derive(Clone, Debug, PartialEq)]
pub struct LoadTracking {
    /// `curLoad_`.
    cur_load: f32,
    /// `LoginConditionsConfig::maxLoad()`.
    max_load: f32,
    /// `LoginConditionsConfig::overloadTolerancePeriod()`, in seconds; the
    /// gate compares it on the port's nanosecond stamp clock.
    overload_tolerance_seconds: f32,
    /// `overloadStartTime_`, stamped when the load first crosses the limit.
    overload_start: Option<u64>,
    /// `hasOverloadedCellApps_`.
    has_overloaded_cell_apps: bool,
}

impl LoadTracking {
    /// The option defaults.
    pub fn new() -> Self {
        Self {
            cur_load: 0.0,
            max_load: 1.0,
            overload_tolerance_seconds: 5.0,
            overload_start: None,
            has_overloaded_cell_apps: false,
        }
    }

    /// `curLoad_`.
    pub fn cur_load(&self) -> f32 {
        self.cur_load
    }

    /// The periodic load report.
    pub fn set_cur_load(&mut self, load: f32) {
        self.cur_load = load;
    }

    /// `LoginConditionsConfig::maxLoad()`.
    pub fn set_max_load(&mut self, max_load: f32) {
        self.max_load = max_load;
    }

    /// `LoginConditionsConfig::overloadTolerancePeriod()`, in seconds.
    pub fn set_overload_tolerance_seconds(&mut self, seconds: f32) {
        self.overload_tolerance_seconds = seconds;
    }

    /// `hasOverloadedCellApps_`.
    pub fn cell_apps_overloaded(&self) -> bool {
        self.has_overloaded_cell_apps
    }

    /// The `cellAppOverloadStatus` report.
    pub fn set_cell_apps_overloaded(&mut self, overloaded: bool) {
        self.has_overloaded_cell_apps = overloaded;
    }

    /// `DBApp::calculateOverloaded` (`dbapp.cpp:2123-2146`): a load above
    /// `maxLoad` starts (or keeps) the overload clock, and the app reports
    /// overloaded once the clock passes the tolerance period. A load back
    /// under the limit stops the clock (`overloadStartTime_ = 0`).
    pub fn calculate_overloaded(&mut self, now: u64) -> bool {
        if self.cur_load <= self.max_load {
            self.overload_start = None;
            return false;
        }
        let start = *self.overload_start.get_or_insert(now);
        let tolerance = (self.overload_tolerance_seconds as f64 * 1_000_000_000.0) as u64;
        now - start >= tolerance
    }
}

impl Default for LoadTracking {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db_login::{handle_db_reply, write_logon_request};
    use entitydef::entity_map::EntityDescriptionMap;

    /// The delegate that records what the gates handed over.
    struct Recorder {
        calls: Vec<(String, ServerAddress, i32)>,
    }

    impl Recorder {
        fn new() -> Self {
            Self { calls: Vec::new() }
        }
    }

    impl LogOnDelegate for Recorder {
        fn login(&mut self, request: &LogOnRequest, src_addr: ServerAddress, reply_id: i32) {
            self.calls
                .push((request.params.username().to_owned(), src_addr, reply_id));
        }
    }

    /// A running DBApp with the empty def set registered, ready to take a
    /// logOn through the gates.
    fn running_app() -> DbApp {
        let mut app = DbApp::init_from_type_name("xml").unwrap();
        app.register_defs(&EntityDescriptionMap::new());
        app.set_status(DbAppStatus::Running);
        app
    }

    /// A request whose params carry the app's registered digest.
    fn matching_request(app: &DbApp, username: &str) -> LogOnRequest {
        let mut params = LogOnParams::with_credentials(username, "pw", "key");
        params.set_digest(*app.defs_digest());
        LogOnRequest {
            addr_for_proxy: ServerAddress::new(0x0a00_0002, 20991, 0),
            params,
        }
    }

    #[test]
    fn the_request_round_trips_address_then_params() {
        let source = ServerAddress::new(0x0100_0007, 40000, 0x1234);
        let mut params = LogOnParams::with_credentials("alice", "pw", "key");
        params.set_nonce(7);
        let mut stream = BinaryStream::new();
        write_logon_request(&source, &params, &mut stream);

        let mut read = BinaryStream::from_slice(stream.as_bytes());
        let request = read_logon_request(&mut read).unwrap();
        assert_eq!(request.addr_for_proxy, source);
        assert_eq!(request.params.username(), "alice");
        assert_eq!(request.params.nonce(), 7);
        assert!(read.at_end());
    }

    #[test]
    fn a_short_body_fails_the_parse() {
        let mut stream = BinaryStream::new();
        write_logon_request(
            &ServerAddress::new(0x0100_0007, 40000, 0x1234),
            &LogOnParams::with_credentials("alice", "pw", "key"),
            &mut stream,
        );
        let bytes = stream.as_bytes();

        // No address.
        assert!(read_logon_request(&mut BinaryStream::from_slice(&bytes[..4])).is_none());
        // The address read, the params did not.
        for cut in [8, 20, bytes.len() - 1] {
            assert!(
                read_logon_request(&mut BinaryStream::from_slice(&bytes[..cut])).is_none(),
                "cut at {cut}"
            );
        }
    }

    #[test]
    fn a_digest_mismatch_is_the_first_gate() {
        // The app is STARTING, so the not-ready gate would fire next; the
        // digest gate must fire before it, exactly as the reference orders
        // the two `logOn` overloads.
        let mut app = DbApp::init_from_type_name("xml").unwrap();
        app.register_defs(&EntityDescriptionMap::new());
        let mut delegate = Recorder::new();

        let mut params = LogOnParams::with_credentials("alice", "pw", "key");
        params.set_digest([7; 16]);
        let rejection = app.handle_log_on(
            &LogOnRequest {
                addr_for_proxy: ServerAddress::NONE,
                params,
            },
            ServerAddress::new(0x0100_0007, 40000, 0),
            9,
            Some(&mut delegate),
            0,
        );

        assert_eq!(
            rejection,
            Some(LogOnRejection {
                status: LogOnStatus::LoginRejectedBadDigest as u8,
                message: DEFS_DIGEST_MISMATCH,
            })
        );
        assert!(delegate.calls.is_empty());
    }

    #[test]
    fn a_running_app_without_billing_rejects_not_ready() {
        let mut app = running_app();
        let request = matching_request(&app, "alice");

        // No billing system registered yet: the reference answers
        // SERVER_NOT_READY ("We haven't finished registering with DBAppMgr
        // yet").
        let rejection = app.handle_log_on(
            &request,
            ServerAddress::new(0x0100_0007, 40000, 0),
            9,
            None::<&mut Recorder>,
            0,
        );

        assert_eq!(
            rejection,
            Some(LogOnRejection {
                status: LogOnStatus::LoginRejectedServerNotReady as u8,
                message: SERVER_NOT_READY,
            })
        );
    }

    #[test]
    fn a_starting_app_with_billing_rejects_not_ready() {
        let mut app = DbApp::init_from_type_name("xml").unwrap();
        app.register_defs(&EntityDescriptionMap::new());
        let mut delegate = Recorder::new();
        let request = matching_request(&app, "alice");

        let rejection = app.handle_log_on(
            &request,
            ServerAddress::new(0x0100_0007, 40000, 0),
            9,
            Some(&mut delegate),
            0,
        );

        assert_eq!(
            rejection,
            Some(LogOnRejection {
                status: LogOnStatus::LoginRejectedServerNotReady as u8,
                message: SERVER_NOT_READY,
            })
        );
        assert!(
            delegate.calls.is_empty(),
            "the status gate precedes the seam"
        );
    }

    #[test]
    fn self_overload_rejects_only_after_the_tolerance_period() {
        let mut app = running_app();
        app.load_tracking().set_cur_load(2.0);
        let mut delegate = Recorder::new();

        // Within the 5-second tolerance the overload clock has not run out:
        // the gate passes (and starts the clock).
        let request = matching_request(&app, "alice");
        assert!(
            app.handle_log_on(&request, ServerAddress::NONE, 9, Some(&mut delegate), 0)
                .is_none()
        );
        assert!(
            app.handle_log_on(
                &request,
                ServerAddress::NONE,
                9,
                Some(&mut delegate),
                4_000_000_000
            )
            .is_none()
        );

        // Past the tolerance period the gate rejects.
        assert_eq!(
            app.handle_log_on(
                &request,
                ServerAddress::NONE,
                9,
                Some(&mut delegate),
                5_000_000_000
            ),
            Some(LogOnRejection {
                status: LogOnStatus::LoginRejectedDbAppOverload as u8,
                message: DBAPP_OVERLOAD_MESSAGE,
            })
        );

        // The load back under the limit stops the clock; a later crossing
        // starts it fresh.
        app.load_tracking().set_cur_load(0.5);
        assert!(
            app.handle_log_on(
                &request,
                ServerAddress::NONE,
                9,
                Some(&mut delegate),
                6_000_000_000
            )
            .is_none()
        );
        app.load_tracking().set_cur_load(2.0);
        assert!(
            app.handle_log_on(
                &request,
                ServerAddress::NONE,
                9,
                Some(&mut delegate),
                7_000_000_000
            )
            .is_none()
        );
        assert_eq!(
            app.handle_log_on(
                &request,
                ServerAddress::NONE,
                9,
                Some(&mut delegate),
                12_000_000_000
            ),
            Some(LogOnRejection {
                status: LogOnStatus::LoginRejectedDbAppOverload as u8,
                message: DBAPP_OVERLOAD_MESSAGE,
            })
        );
        assert_eq!(delegate.calls.len(), 4, "each pass delegated");
    }

    #[test]
    fn a_cellapp_overload_rejects_and_loses_to_the_self_gate() {
        let mut app = running_app();
        let mut delegate = Recorder::new();
        let request = matching_request(&app, "alice");

        // The CellApp report alone rejects.
        app.load_tracking().set_cell_apps_overloaded(true);
        assert_eq!(
            app.handle_log_on(&request, ServerAddress::NONE, 9, Some(&mut delegate), 0),
            Some(LogOnRejection {
                status: LogOnStatus::LoginRejectedCellAppOverload as u8,
                message: CELLAPP_OVERLOAD_MESSAGE,
            })
        );

        // With the CellApp flag cleared, a high load passes within the
        // tolerance (and starts the self clock).
        app.load_tracking().set_cell_apps_overloaded(false);
        app.load_tracking().set_cur_load(9.0);
        assert!(
            app.handle_log_on(&request, ServerAddress::NONE, 9, Some(&mut delegate), 0)
                .is_none()
        );

        // Then the CellApp report arrives again: the self gate is checked
        // first, and past the tolerance it answers the DBApp overload even
        // though both are overloaded.
        app.load_tracking().set_cell_apps_overloaded(true);
        assert_eq!(
            app.handle_log_on(
                &request,
                ServerAddress::NONE,
                9,
                Some(&mut delegate),
                5_000_000_000
            ),
            Some(LogOnRejection {
                status: LogOnStatus::LoginRejectedDbAppOverload as u8,
                message: DBAPP_OVERLOAD_MESSAGE,
            })
        );
        // The only delegation was the clock-start pass; both CellApp
        // rejections and the final double-overload rejection never reached
        // the seam.
        assert_eq!(delegate.calls.len(), 1);
    }

    #[test]
    fn the_gates_pass_hand_the_request_to_the_billing_delegate() {
        let mut app = running_app();
        let mut delegate = Recorder::new();
        let request = matching_request(&app, "alice");
        let src = ServerAddress::new(0x0100_0007, 40000, 0x1234);

        assert!(
            app.handle_log_on(&request, src, 42, Some(&mut delegate), 0)
                .is_none()
        );
        assert_eq!(delegate.calls, vec![("alice".to_owned(), src, 42)]);
    }

    #[test]
    fn a_failure_reply_decodes_as_the_loginapp_decodes_it() {
        // The full wire loop: the LoginApp forwards
        // (`write_logon_request`), the DBApp parses, the digest gate
        // rejects, and the failure payload the reply carries decodes back
        // through the LoginApp's `handle_db_reply`.
        let mut app = DbApp::init_from_type_name("xml").unwrap();
        app.register_defs(&EntityDescriptionMap::new());
        let source = ServerAddress::new(0x0100_0007, 40000, 0x1234);

        let mut body = BinaryStream::new();
        write_logon_request(
            &source,
            &LogOnParams::with_credentials("alice", "pw", "key"),
            &mut body,
        );
        let mut read = BinaryStream::from_slice(body.as_bytes());
        let request = read_logon_request(&mut read).unwrap();

        let rejection = app
            .handle_log_on::<Recorder>(&request, source, 9, None, 0)
            .unwrap();
        assert_eq!(rejection.status, LogOnStatus::LoginRejectedBadDigest as u8);

        let mut reply = BinaryStream::new();
        write_failure_reply(&rejection, &mut reply);
        assert_eq!(
            handle_db_reply(&mut BinaryStream::from_slice(reply.as_bytes()), 1000),
            crate::db_login::DbReplyOutcome::Failure {
                status: LogOnStatus::LoginRejectedBadDigest as u8,
                message: Some(DEFS_DIGEST_MISMATCH.to_string()),
                erase_cache: true,
            }
        );
    }

    #[test]
    fn the_registered_digest_is_the_map_recomputed() {
        // `register_defs` recomputes the digest the way the login side's
        // `process_defs` does, so both ends of the wire compare equal
        // bytes.
        let mut app = DbApp::init_from_type_name("xml").unwrap();
        app.register_defs(&EntityDescriptionMap::new());
        let mut md5 = entitydef::digest::Md5::new();
        EntityDescriptionMap::new().add_to_md5(&mut md5);
        assert_eq!(
            app.defs_digest(),
            &entitydef::digest::Md5::unquote(&md5.quote()).unwrap()
        );
        // The empty def set hashes the empty accumulation, not zeros: a
        // zeroed params digest no longer matches a registered DBApp.
        assert_ne!(app.defs_digest(), &[0u8; 16]);
    }
}
