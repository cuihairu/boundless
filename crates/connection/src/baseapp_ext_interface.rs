//! `lib/connection/baseapp_ext_interface.hpp`: the elements the client sends
//! to the BaseApp proxy, in declaration order -- which is the id order the
//! reference `InterfaceMinder::add` hands out (`interface_minder.cpp:37`,
//! `id = elements_.size()`).
//!
//! The fixed-length sizes follow the declaration macros
//! (`interface_macros.hpp:221-225`, `MERCURY_STRUCT_MESSAGE` uses
//! `FIXED_LENGTH_MESSAGE` with `sizeof(NAMEArgs)`), with
//! `VOLATILE_POSITIONS_ARE_ABSOLUTE` at the tree default of 0
//! (`msgtypes.hpp:26`), so the avatar updates take the relative-position
//! forms. `Position3D` and `YawPitchRoll` are three floats each and the
//! proxy structs are `#pragma pack(1)`:
//!
//! | id | element | style | size |
//! |----|---------|-------|------|
//! | 0  | `baseAppLogin`            | fixed | 5  (SessionKey u32 + u8) |
//! | 1  | `authenticate`            | fixed | 4  (SessionKey) |
//! | 2  | `avatarUpdateImplicit`    | fixed | 25 (pos 12 + dir 12 + u8) |
//! | 3  | `avatarUpdateExplicit`    | fixed | 30 (EntityID 4 + pos 12 + dir 12 + u8 + u8) |
//! | 4  | `avatarUpdateWardImplicit`| fixed | 28 (EntityID 4 + pos 12 + dir 12) |
//! | 5  | `avatarUpdateWardExplicit`| fixed | 37 (EntityID 4 + SpaceID 4 + EntityID 4 + pos 12 + dir 12 + u8) |
//! | 6  | `ackPhysicsCorrection`    | fixed | 0  |
//! | 7  | `ackWardPhysicsCorrection`| fixed | 4  (EntityID) |
//! | 8  | `requestEntityUpdate`     | variable 2 | |
//! | 9  | `enableEntities`          | fixed | 0  |
//! | 10 | `restoreClientAck`        | fixed | 4  (int) |
//! | 11 | `disconnectClient`        | fixed | 1  (u8 reason) |
//! | 12 | `cellEntityMethod`        | variable 2 | method range |
//! | 13 | `baseEntityMethod`        | variable 2 | method range |
//!
//! The two method-range elements are declared here as plain variable-length
//! elements; the `MERCURY_METHOD_RANGE_MSG` half -- registering the exposed
//! range after the element (`interface_macros.hpp:253-258`) -- belongs to
//! the entity-method faces, which arrive with the client's entity traffic.
//! The login stack itself sends only ids 0, 9 and 11.

use mercury::interface_element::{FIXED_LENGTH_MESSAGE, InterfaceElement, VARIABLE_LENGTH_MESSAGE};

/// `BaseAppInterface` ids.
pub const BASE_APP_LOGIN_ELEMENT_ID: u8 = 0;
/// `enableEntities`.
pub const ENABLE_ENTITIES_ELEMENT_ID: u8 = 9;
/// `disconnectClient`.
pub const DISCONNECT_CLIENT_ELEMENT_ID: u8 = 11;

/// The element at `id` in declaration order, `None` past the interface.
pub fn element(id: u8) -> Option<InterfaceElement> {
    let (name, style, size) = match id {
        0 => ("baseAppLogin", FIXED_LENGTH_MESSAGE, 5),
        1 => ("authenticate", FIXED_LENGTH_MESSAGE, 4),
        2 => ("avatarUpdateImplicit", FIXED_LENGTH_MESSAGE, 25),
        3 => ("avatarUpdateExplicit", FIXED_LENGTH_MESSAGE, 30),
        4 => ("avatarUpdateWardImplicit", FIXED_LENGTH_MESSAGE, 28),
        5 => ("avatarUpdateWardExplicit", FIXED_LENGTH_MESSAGE, 37),
        6 => ("ackPhysicsCorrection", FIXED_LENGTH_MESSAGE, 0),
        7 => ("ackWardPhysicsCorrection", FIXED_LENGTH_MESSAGE, 4),
        8 => ("requestEntityUpdate", VARIABLE_LENGTH_MESSAGE, 2),
        9 => ("enableEntities", FIXED_LENGTH_MESSAGE, 0),
        10 => ("restoreClientAck", FIXED_LENGTH_MESSAGE, 4),
        11 => ("disconnectClient", FIXED_LENGTH_MESSAGE, 1),
        12 => ("cellEntityMethod", VARIABLE_LENGTH_MESSAGE, 2),
        13 => ("baseEntityMethod", VARIABLE_LENGTH_MESSAGE, 2),
        _ => return None,
    };
    Some(InterfaceElement::new(name, id, style, size, None))
}

/// `BaseAppExtInterface::baseAppLogin`: the login leg's request element --
/// `BW_BEGIN_STRUCT_MSG_EX( BaseApp, baseAppLogin )` over `SessionKey key`
/// and `uint8 numAttempts` (`baseapp_ext_interface.hpp`).
pub fn base_app_login_element() -> InterfaceElement {
    element(BASE_APP_LOGIN_ELEMENT_ID).expect("baseAppLogin is declared")
}

/// `MF_EMPTY_BLOCKABLE_PROXY_MSG( enableEntities )`: the "we are ready for
/// entity updates" notice (`server_connection.cpp:521-531`).
pub fn enable_entities_element() -> InterfaceElement {
    element(ENABLE_ENTITIES_ELEMENT_ID).expect("enableEntities is declared")
}

/// `MF_BEGIN_UNBLOCKABLE_PROXY_MSG( disconnectClient )` over `uint8 reason`.
pub fn disconnect_client_element() -> InterfaceElement {
    element(DISCONNECT_CLIENT_ELEMENT_ID).expect("disconnectClient is declared")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interface_declares_ids_zero_to_thirteen_in_order() {
        for id in 0..=13u8 {
            assert_eq!(element(id).expect("declared").id(), id);
        }
        assert!(element(14).is_none(), "no element past the interface");
    }

    #[test]
    fn the_login_leg_elements_carry_the_reference_styles() {
        let login = base_app_login_element();
        assert_eq!(login.name(), "baseAppLogin");
        assert_eq!(login.length_style(), FIXED_LENGTH_MESSAGE);
        assert_eq!(login.length_param(), 5);
        assert_eq!(login.header_size(), 1, "fixed messages carry only the id");

        let enable = enable_entities_element();
        assert_eq!(
            (enable.name(), enable.length_param()),
            ("enableEntities", 0)
        );

        let disconnect = disconnect_client_element();
        assert_eq!(
            (disconnect.name(), disconnect.length_param()),
            ("disconnectClient", 1)
        );
    }

    #[test]
    fn the_avatar_updates_take_the_relative_position_sizes() {
        // VOLATILE_POSITIONS_ARE_ABSOLUTE is 0, so the implicit form is
        // Position3D + YawPitchRoll + refNum.
        assert_eq!(element(2).unwrap().length_param(), 12 + 12 + 1);
        assert_eq!(element(3).unwrap().length_param(), 4 + 12 + 12 + 1 + 1);
        assert_eq!(element(4).unwrap().length_param(), 4 + 12 + 12);
        assert_eq!(element(5).unwrap().length_param(), 4 + 4 + 4 + 12 + 12 + 1);
        assert_eq!(element(8).unwrap().length_style(), VARIABLE_LENGTH_MESSAGE);
    }
}
