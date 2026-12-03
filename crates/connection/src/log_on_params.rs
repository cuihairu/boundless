//! `lib/connection/log_on_params.hpp` / `log_on_params.cpp`: the parameters
//! the client sends at login, forwarded loginapp -> dbapp -> baseapp.
//!
//! The wire order is `flags`, username, password, encryptionKey, the digest
//! when `flags & HAS_DIGEST`, then the nonce
//! (`log_on_params.cpp:78-86`). Strings use the packed-int length prefix of
//! `BW::string`; the digest is a raw 16 bytes. The reference keeps the
//! digest as a cleared (zeroed) field, so default `HAS_ALL` params stream a
//! zeroed digest: `HAS_ALL` *is* `HAS_DIGEST`.

use foundation::stream::BinaryStream;

/// `LogOnParams::HAS_DIGEST`.
pub const LOG_ON_PARAMS_HAS_DIGEST: u8 = 0x1;
/// `LogOnParams::HAS_ALL`.
pub const LOG_ON_PARAMS_HAS_ALL: u8 = 0x1;
/// The `PASS_THRU` sentinel: "use the stored flags".
pub const LOG_ON_PARAMS_PASS_THRU: u8 = 0xff;

/// `LogOnParams`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogOnParams {
    /// `flags_`.
    flags: u8,
    /// `username_`.
    username: String,
    /// `password_`.
    password: String,
    /// `encryptionKey_`: the client's symmetric session key
    /// (`pBlockCipher_->key()`, `server_connection.cpp:360-361`). The
    /// loginapp refuses empty keys unless it allows unencrypted logins.
    encryption_key: String,
    /// `digest_`, cleared to zero by the constructors.
    digest: [u8; 16],
    /// `nonce_`.
    nonce: u32,
}

impl LogOnParams {
    /// Default constructor: `flags_ = HAS_ALL`, `digest_.clear()`. The
    /// reference seeds the nonce from `std::rand()`; the port keeps a
    /// deterministic zero and lets the caller set it, so a wire sample is
    /// reproducible.
    pub fn new() -> Self {
        Self {
            flags: LOG_ON_PARAMS_HAS_ALL,
            username: String::new(),
            password: String::new(),
            encryption_key: String::new(),
            digest: [0; 16],
            nonce: 0,
        }
    }

    /// Constructor with credentials.
    pub fn with_credentials(username: &str, password: &str, encryption_key: &str) -> Self {
        Self {
            flags: LOG_ON_PARAMS_HAS_ALL,
            username: username.to_string(),
            password: password.to_string(),
            encryption_key: encryption_key.to_string(),
            digest: [0; 16],
            nonce: 0,
        }
    }

    /// `flags()`.
    pub fn flags(&self) -> u8 {
        self.flags
    }

    /// `username()`.
    pub fn username(&self) -> &str {
        &self.username
    }

    /// `password()`.
    pub fn password(&self) -> &str {
        &self.password
    }

    /// `encryptionKey()`.
    pub fn encryption_key(&self) -> &str {
        &self.encryption_key
    }

    /// `digest()`.
    pub fn digest(&self) -> &[u8; 16] {
        &self.digest
    }

    /// `nonce()`.
    pub fn nonce(&self) -> u32 {
        self.nonce
    }

    /// Set the `nonce_`.
    pub fn set_nonce(&mut self, nonce: u32) {
        self.nonce = nonce;
    }

    /// Set the `digest_`. The reference setter does not touch `flags_`; the
    /// caller decides via the streaming flags whether it goes on the wire.
    pub fn set_digest(&mut self, digest: [u8; 16]) {
        self.digest = digest;
    }

    /// `readFromStreamInternal`: read the fields back, returning false when
    /// the stream runs out. When the wire flags lack `HAS_DIGEST` the stored
    /// digest is untouched.
    pub fn read_from_stream(&mut self, stream: &mut BinaryStream) -> bool {
        let Ok(flags) = stream.read_u8() else {
            return false;
        };
        let Ok(username) = stream.read_string() else {
            return false;
        };
        let Ok(password) = stream.read_string() else {
            return false;
        };
        let Ok(encryption_key) = stream.read_string() else {
            return false;
        };
        self.flags = flags;
        self.username = username;
        self.password = password;
        self.encryption_key = encryption_key;
        if flags & LOG_ON_PARAMS_HAS_DIGEST != 0 {
            let Ok(bytes) = stream.read_blob_raw(16) else {
                return false;
            };
            self.digest.copy_from_slice(&bytes);
        }
        let Ok(nonce) = stream.read_u32() else {
            return false;
        };
        self.nonce = nonce;
        true
    }

    /// `addToStreamInternal`: write the fields back. `PASS_THRU` means "use
    /// the stored flags"; any other value streams that subset of fields, as
    /// the reference's flags argument does. (The reference overload that
    /// takes a `StreamEncoder` wraps this plaintext in the encoder's
    /// encryption; the RSA credential encoder is a later face.)
    pub fn add_to_stream(&self, stream: &mut BinaryStream, flags: u8) {
        let flags = if flags == LOG_ON_PARAMS_PASS_THRU {
            self.flags
        } else {
            flags
        };
        stream.write_u8(flags);
        let _ = stream.write_string(&self.username);
        let _ = stream.write_string(&self.password);
        let _ = stream.write_string(&self.encryption_key);
        if flags & LOG_ON_PARAMS_HAS_DIGEST != 0 {
            stream.write_blob_raw(&self.digest);
        }
        stream.write_u32(self.nonce);
    }

    /// `operator==`: the reference compares the security-relevant fields.
    pub fn same_security(&self, other: &LogOnParams) -> bool {
        self.username == other.username
            && self.password == other.password
            && self.encryption_key == other.encryption_key
            && self.nonce == other.nonce
    }
}

impl Default for LogOnParams {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_all_streams_a_zeroed_digest_and_the_nonce() {
        let mut params = LogOnParams::with_credentials("alice", "s3cret", "key");
        params.set_digest([0xAB; 16]);
        params.set_nonce(7);

        let mut s = BinaryStream::new();
        params.add_to_stream(&mut s, LOG_ON_PARAMS_PASS_THRU);

        let mut back = LogOnParams::new();
        assert!(back.read_from_stream(&mut s));
        assert_eq!(back, params);
        assert_eq!(back.digest(), &[0xAB; 16]);
        assert_eq!(back.nonce(), 7);
    }

    #[test]
    fn streaming_without_has_digest_leaves_the_digest_off_the_wire() {
        let params = LogOnParams::with_credentials("alice", "s3cret", "key");

        let mut s = BinaryStream::new();
        params.add_to_stream(&mut s, 0);

        let mut back = LogOnParams::new();
        assert!(back.read_from_stream(&mut s));
        assert_eq!(back.flags() & LOG_ON_PARAMS_HAS_DIGEST, 0);
        assert_eq!(back.digest(), &[0; 16], "the stored digest stays cleared");
    }

    #[test]
    fn a_truncated_stream_fails_the_read() {
        let mut s = BinaryStream::new();
        LogOnParams::with_credentials("alice", "s3cret", "key")
            .add_to_stream(&mut s, LOG_ON_PARAMS_PASS_THRU);
        let bytes = s.as_bytes().to_vec();

        for cut in [1, 4, bytes.len() - 1] {
            let mut back = LogOnParams::new();
            assert!(
                !back.read_from_stream(&mut BinaryStream::from_slice(&bytes[..cut])),
                "a stream cut at {cut} must not read"
            );
        }
    }

    #[test]
    fn same_security_ignores_the_digest() {
        let mut a = LogOnParams::with_credentials("alice", "s3cret", "key");
        let mut b = LogOnParams::with_credentials("alice", "s3cret", "key");
        a.set_nonce(9);
        b.set_nonce(9);
        a.set_digest([1; 16]);
        assert!(a.same_security(&b));

        let mut c = LogOnParams::with_credentials("alice", "wrong", "key");
        c.set_nonce(9);
        assert!(!a.same_security(&c));
    }
}
