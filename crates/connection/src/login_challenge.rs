//! `lib/connection/login_challenge.hpp` + `login_challenge_factory.cpp`,
//! the client half: read a challenge off the reply, solve it, write the
//! response the resend carries.
//!
//! The server issues `LOGIN_CHALLENGE_ISSUED` with the challenge type
//! string and the challenge data (`writeChallengeToStream`); the client
//! creates the challenge of that type (`LoginHandler::createChallenge`,
//! `login_handler.cpp:402-409`), reads the data
//! (`readChallengeFromStream`), solves it (`LoginChallengeTask::perform`)
//! and writes the response into the resend's `challengeResponse` message
//! (`writeResponseToStream`), prefixed by the calculation duration as a
//! float (`loginapp_login_request_protocol.cpp:108-118`).
//!
//! The registry mirrors `LoginChallengeFactories::registerDefaultFactories`
//! (`login_challenge_factory.cpp:275-277`): `delay`, `fail`,
//! `cuckoo_cycle`. `delay` sleeps the issued duration and echoes it back;
//! `fail` answers with an empty response, which the server always
//! rejects. The `cuckoo_cycle` proof-of-work solver is not ported yet --
//! a `cuckoo_cycle` challenge is reported as an unrecognised type (the
//! reference's unknown-type path,
//! `loginapp_login_request_protocol.cpp:259-272`), and a server that
//! wants the proof of work must wait for that face.

use std::time::Duration;

use foundation::stream::BinaryStream;

/// The challenge type name for the `delay` challenge.
pub const CHALLENGE_DELAY: &str = "delay";
/// The challenge type name for the `fail` challenge.
pub const CHALLENGE_FAIL: &str = "fail";
/// The challenge type name for the proof-of-work challenge.
pub const CHALLENGE_CUCKOO_CYCLE: &str = "cuckoo_cycle";

/// `LoginChallenge`: the challenge face the client machine drives.
pub trait LoginChallenge {
    /// `readChallengeFromStream`: take the challenge data off the reply.
    /// False when the stream runs out.
    fn read_challenge_from_stream(&mut self, stream: &mut BinaryStream) -> bool;

    /// `writeResponseToStream`: append the solution to the resend's
    /// `challengeResponse` body (after the duration float). False when the
    /// solution cannot be written.
    fn write_response_to_stream(&self, stream: &mut BinaryStream) -> bool;

    /// The wait `LoginChallengeTask::perform` spends solving: the delay
    /// challenge sleeps its issued duration; every other challenge waits
    /// nothing. The machine measures the actual wait and reports it as the
    /// calculation duration the resend carries.
    fn solve_wait(&self) -> Duration {
        Duration::ZERO
    }
}

/// `DelayLoginChallenge` (`login_challenge_factory.cpp`): the client waits
/// the issued duration, then echoes the duration back.
#[derive(Debug, Clone, PartialEq)]
pub struct DelayChallenge {
    duration: f32,
}

impl DelayChallenge {
    /// Constructor.
    pub fn new(duration: f32) -> Self {
        Self { duration }
    }

    /// `duration()`.
    pub fn duration(&self) -> f32 {
        self.duration
    }
}

impl LoginChallenge for DelayChallenge {
    fn read_challenge_from_stream(&mut self, stream: &mut BinaryStream) -> bool {
        match stream.read_f32() {
            Ok(duration) => {
                self.duration = duration;
                true
            }
            Err(_) => false,
        }
    }

    fn write_response_to_stream(&self, stream: &mut BinaryStream) -> bool {
        // The reference client sleeps here, then echoes the duration.
        stream.write_f32(self.duration);
        true
    }

    /// The delay challenge's solve is its wait
    /// (`LoginChallengeTask::perform`). A negative duration waits
    /// nothing rather than panicking.
    fn solve_wait(&self) -> Duration {
        Duration::from_secs_f32(self.duration.max(0.0))
    }
}

/// `AlwaysFailLoginChallenge` (`login_challenge_factory.cpp`): every
/// response is rejected server-side.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FailChallenge;

impl LoginChallenge for FailChallenge {
    fn read_challenge_from_stream(&mut self, _stream: &mut BinaryStream) -> bool {
        // The fail challenge carries no data.
        true
    }

    fn write_response_to_stream(&self, _stream: &mut BinaryStream) -> bool {
        // The response body is empty; the server rejects whatever arrives.
        true
    }
}

/// `LoginChallengeFactories::create`: the challenge of the given type, or
/// `None` when the type is not in the registry.
pub fn create_challenge(challenge_type: &str) -> Option<Box<dyn LoginChallenge>> {
    match challenge_type {
        CHALLENGE_DELAY => Some(Box::new(DelayChallenge::new(0.0))),
        CHALLENGE_FAIL => Some(Box::new(FailChallenge)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_delay_challenge_round_trips_through_its_wire() {
        let mut challenge = create_challenge(CHALLENGE_DELAY).expect("delay is registered");

        let mut wire = BinaryStream::new();
        wire.write_f32(1.5);
        assert!(challenge.read_challenge_from_stream(&mut wire));

        // The response echoes the duration it read, which is the fact the
        // server verifies (`DelayChallenge::read_response_from_stream`).
        let mut response = BinaryStream::new();
        assert!(challenge.write_response_to_stream(&mut response));
        assert_eq!(response.as_bytes(), &1.5f32.to_le_bytes());
    }

    #[test]
    fn a_delay_challenge_truncated_fails_the_read() {
        let mut challenge = create_challenge(CHALLENGE_DELAY).expect("delay is registered");
        let mut wire = BinaryStream::from_slice(&[0, 0]);
        assert!(!challenge.read_challenge_from_stream(&mut wire));
    }

    #[test]
    fn the_fail_challenge_reads_nothing_and_writes_an_empty_response() {
        let mut challenge = create_challenge(CHALLENGE_FAIL).expect("fail is registered");
        assert!(challenge.read_challenge_from_stream(&mut BinaryStream::new()));
        let mut response = BinaryStream::new();
        assert!(challenge.write_response_to_stream(&mut response));
        assert_eq!(response.as_bytes().len(), 0);
    }

    #[test]
    fn an_unknown_type_and_cuckoo_cycle_are_not_creatable() {
        // cuckoo_cycle stays unported until the solver face lands; the
        // login machine treats it as unrecognised.
        assert!(create_challenge(CHALLENGE_CUCKOO_CYCLE).is_none());
        assert!(create_challenge("no_such_type").is_none());
    }

    #[test]
    fn the_delay_solve_wait_is_the_issued_duration() {
        let challenge = DelayChallenge::new(0.25);
        assert_eq!(challenge.solve_wait(), Duration::from_millis(250));
        // A negative duration waits nothing rather than panicking.
        assert_eq!(DelayChallenge::new(-1.0).solve_wait(), Duration::ZERO);
    }
}
