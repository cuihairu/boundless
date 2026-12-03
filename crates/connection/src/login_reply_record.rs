//! `lib/connection/login_reply_record.hpp`: the record a successful login
//! reply carries -- the BaseApp to connect to and the login key to present.
//!
//! The record is exactly 12 bytes, streamed field by field with no length
//! prefix; both ends size-check it against `sizeof(LoginReplyRecord)`
//! (`loginapp_login_request_protocol.cpp:301-317`,
//! `database_reply_handler.cpp:112-118`). The address streams ip, port,
//! salt in that order, which is the same 8-byte body
//! `Mercury::Address::operator>>` reads, so the wire form here matches the
//! server's port of the record byte for byte.

use foundation::stream::BinaryStream;
use mercury::endpoint::Address;

/// `LoginReplyRecord`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoginReplyRecord {
    /// `serverAddr`.
    server_addr: Address,
    /// `sessionKey`.
    session_key: u32,
}

impl LoginReplyRecord {
    /// Constructor.
    pub fn new(server_addr: Address, session_key: u32) -> Self {
        Self {
            server_addr,
            session_key,
        }
    }

    /// `serverAddr`.
    pub fn server_addr(&self) -> Address {
        self.server_addr
    }

    /// `sessionKey`.
    pub fn session_key(&self) -> u32 {
        self.session_key
    }

    /// `operator>>`: `is >> serverAddr >> sessionKey`.
    pub fn read_from_stream(&mut self, stream: &mut BinaryStream) -> bool {
        let Ok(ip) = stream.read_u32() else {
            return false;
        };
        let Ok(port) = stream.read_u16() else {
            return false;
        };
        let Ok(salt) = stream.read_u16() else {
            return false;
        };
        let Ok(session_key) = stream.read_u32() else {
            return false;
        };
        self.server_addr = Address { ip, port, salt };
        self.session_key = session_key;
        true
    }

    /// `operator<<`: `os << serverAddr << sessionKey`.
    pub fn write_to_stream(&self, stream: &mut BinaryStream) {
        stream.write_u32(self.server_addr.ip);
        stream.write_u16(self.server_addr.port);
        stream.write_u16(self.server_addr.salt);
        stream.write_u32(self.session_key);
    }

    /// `streamSize`: the 12 bytes both ends size-check against.
    pub fn stream_size() -> usize {
        12
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `127.0.0.1` in network byte order.
    const LOOPBACK: u32 = 0x0100_007f;

    #[test]
    fn the_record_is_twelve_bytes_and_round_trips() {
        let record = LoginReplyRecord::new(Address::new(LOOPBACK, 21000), 0xFEED_0002);

        let mut s = BinaryStream::new();
        record.write_to_stream(&mut s);
        assert_eq!(s.as_bytes().len(), LoginReplyRecord::stream_size());

        let mut back = LoginReplyRecord::new(mercury::endpoint::NONE, 0);
        assert!(back.read_from_stream(&mut s));
        assert_eq!(back, record);
        assert_eq!(back.server_addr().ip, LOOPBACK);
        assert_eq!(back.session_key(), 0xFEED_0002);
    }

    #[test]
    fn a_truncated_record_fails_the_read() {
        let mut s = BinaryStream::new();
        LoginReplyRecord::new(Address::new(LOOPBACK, 21000), 1).write_to_stream(&mut s);
        let bytes = s.as_bytes().to_vec();

        for cut in [4, 8, 11] {
            let mut back = LoginReplyRecord::new(mercury::endpoint::NONE, 0);
            assert!(
                !back.read_from_stream(&mut BinaryStream::from_slice(&bytes[..cut])),
                "a record cut at {cut} must not read"
            );
        }
    }
}
