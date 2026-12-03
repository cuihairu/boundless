//! `lib/connection/client_server_protocol_version.hpp`: the four-byte wire
//! tag the login request opens with.

/// The current version's fields, `client_server_protocol_version.hpp:51-54`.
pub const CLIENT_SERVER_PROTOCOL_VERSION_MAJOR: u8 = 2;
pub const CLIENT_SERVER_PROTOCOL_VERSION_MINOR: u8 = 9;
pub const CLIENT_SERVER_PROTOCOL_VERSION_PATCH: u8 = 0;
pub const CLIENT_SERVER_PROTOCOL_VERSION_SUBPATCH: u8 = 0;

use foundation::stream::BinaryStream;

/// `ClientServerProtocolVersion`.
///
/// The version is four bytes streamed in the order subpatch, patch, minor,
/// major -- the reverse of the natural display order (`writeToStream`,
/// `client_server_protocol_version.hpp:136-139`). The reference accepts a
/// client version only when it is exactly equal to the server's own
/// (`supports`), so the version is really a wire tag, not a range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientServerProtocolVersion {
    /// `major_`.
    pub major: u8,
    /// `minor_`.
    pub minor: u8,
    /// `patch_`.
    pub patch: u8,
    /// `subpatch_`.
    pub subpatch: u8,
}

impl ClientServerProtocolVersion {
    /// Constructor.
    pub fn new(major: u8, minor: u8, patch: u8, subpatch: u8) -> Self {
        Self {
            major,
            minor,
            patch,
            subpatch,
        }
    }

    /// The version this client speaks.
    pub fn current() -> Self {
        Self::new(
            CLIENT_SERVER_PROTOCOL_VERSION_MAJOR,
            CLIENT_SERVER_PROTOCOL_VERSION_MINOR,
            CLIENT_SERVER_PROTOCOL_VERSION_PATCH,
            CLIENT_SERVER_PROTOCOL_VERSION_SUBPATCH,
        )
    }

    /// `streamSize`: major, minor, patch, subpatch are all `uint8`.
    pub fn stream_size() -> usize {
        4
    }

    /// `readFromStream`: `stream >> subpatch_ >> patch_ >> minor_ >> major_`.
    /// Returns false when the stream runs out.
    pub fn read_from_stream(&mut self, stream: &mut BinaryStream) -> bool {
        let (Ok(subpatch), Ok(patch), Ok(minor), Ok(major)) = (
            stream.read_u8(),
            stream.read_u8(),
            stream.read_u8(),
            stream.read_u8(),
        ) else {
            return false;
        };
        self.subpatch = subpatch;
        self.patch = patch;
        self.minor = minor;
        self.major = major;
        true
    }

    /// `writeToStream`: `stream << subpatch_ << patch_ << minor_ << major_`.
    pub fn write_to_stream(&self, stream: &mut BinaryStream) {
        stream.write_u8(self.subpatch);
        stream.write_u8(self.patch);
        stream.write_u8(self.minor);
        stream.write_u8(self.major);
    }

    /// `supports`: true only when the given version is exactly this version.
    pub fn supports(&self, other: &ClientServerProtocolVersion) -> bool {
        self.major == other.major
            && self.minor == other.minor
            && self.patch == other.patch
            && self.subpatch == other.subpatch
    }

    /// `c_str`: `"major.minor.patch"`, or `"major.minor.patch (subpatch)"`
    /// when the subpatch is non-zero.
    pub fn c_str(&self) -> String {
        if self.subpatch == 0 {
            format!("{}.{}.{}", self.major, self.minor, self.patch)
        } else {
            format!(
                "{}.{}.{} ({})",
                self.major, self.minor, self.patch, self.subpatch
            )
        }
    }
}

impl Default for ClientServerProtocolVersion {
    /// Empty constructor: all fields zero.
    fn default() -> Self {
        Self::new(0, 0, 0, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_version_roundtrips_in_wire_order() {
        let v = ClientServerProtocolVersion::current();
        let mut s = BinaryStream::new();
        v.write_to_stream(&mut s);
        // Wire order is subpatch, patch, minor, major.
        assert_eq!(s.as_bytes(), &[0, 0, 9, 2]);

        let mut back = ClientServerProtocolVersion::default();
        assert!(back.read_from_stream(&mut s));
        assert_eq!(back, v);
    }

    #[test]
    fn c_str_drops_zero_subpatch() {
        assert_eq!(ClientServerProtocolVersion::current().c_str(), "2.9.0");
        assert_eq!(
            ClientServerProtocolVersion::new(2, 2, 255, 5).c_str(),
            "2.2.255 (5)"
        );
    }

    #[test]
    fn supports_is_exact_equality() {
        let cur = ClientServerProtocolVersion::current();
        assert!(cur.supports(&cur));
        assert!(!cur.supports(&ClientServerProtocolVersion::new(2, 9, 0, 1)));
        assert!(!cur.supports(&ClientServerProtocolVersion::new(0, 0, 0, 0)));
    }

    #[test]
    fn a_truncated_version_fails_the_read() {
        let mut s = BinaryStream::from_slice(&[0, 0]);
        let mut back = ClientServerProtocolVersion::default();
        assert!(!back.read_from_stream(&mut s));
    }
}
