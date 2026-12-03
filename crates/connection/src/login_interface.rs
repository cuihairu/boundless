//! `lib/connection/login_interface.hpp`: the three `LoginInterface`
//! messages the LoginApp serves on its external socket, as the client
//! addresses them.
//!
//! The ids follow the declaration order (`interface_minder.cpp:26-40`,
//! `id = elements_.size()`): login 0, probe 1, challengeResponse 2. The
//! `2` in `MERCURY_VARIABLE_MESSAGE( login, 2 )` is the width of the
//! length field, not an id. The client only *sends* `login` and
//! `challengeResponse`, so the elements here carry no handler -- they are
//! the addressing half of the interface, sized exactly as the server
//! serves them.

use mercury::interface_element::{FIXED_LENGTH_MESSAGE, InterfaceElement, VARIABLE_LENGTH_MESSAGE};

/// `LoginInterface::login` -- `MERCURY_VARIABLE_MESSAGE( login, 2 )`, the
/// login chain itself. The body is the `ClientServerProtocolVersion`
/// followed by the `LogOnParams` (possibly encoder-wrapped).
pub fn login_element() -> InterfaceElement {
    InterfaceElement::new("login", 0, VARIABLE_LENGTH_MESSAGE, 2, None)
}

/// `LoginInterface::probe` -- `MERCURY_EMPTY_MESSAGE( probe )`, the
/// discovery probe.
pub fn probe_element() -> InterfaceElement {
    InterfaceElement::new("probe", 1, FIXED_LENGTH_MESSAGE, 0, None)
}

/// `LoginInterface::challengeResponse` --
/// `MERCURY_VARIABLE_MESSAGE( challengeResponse, 2 )`, the client's answer
/// to an issued challenge. The body is the calculation duration followed
/// by the challenge's response blob.
pub fn challenge_response_element() -> InterfaceElement {
    InterfaceElement::new("challengeResponse", 2, VARIABLE_LENGTH_MESSAGE, 2, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ids_follow_the_declaration_order() {
        assert_eq!(login_element().id(), 0);
        assert_eq!(probe_element().id(), 1);
        assert_eq!(challenge_response_element().id(), 2);
    }

    #[test]
    fn the_header_sizes_match_the_server_serving() {
        // A variable message with a two-byte length field: the one id byte
        // plus the two length bytes. An empty fixed message: the id byte
        // alone.
        assert_eq!(login_element().header_size(), 3);
        assert_eq!(probe_element().header_size(), 1);
        assert_eq!(challenge_response_element().header_size(), 3);
    }
}
