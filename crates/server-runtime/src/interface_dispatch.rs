//! The off-channel dispatch sink every served interface mounts: an
//! off-channel datagram arrives with every footer still on, so this sink
//! strips the flags word and -- when the bundle carried a request -- the
//! first-request footer itself, with the same bounds check the channel
//! side applies (`udp_channel.rs:1104-1112`, `3392-3408`).
//!
//! The on-channel path strips its footers channel-side and hands the walk
//! the first-request offset it stashed, so one sink serves every
//! interface's table: `loginapp_interface` and `dbapp_interface` mount the
//! same one.

use std::rc::Rc;

use mercury::bundle_dispatch::dispatch_messages;
use mercury::endpoint::Address;
use mercury::interface_table::InterfaceTable;
use mercury::misc::Reason;
use mercury::packet::{HEADER_SIZE, Packet, flags};
use mercury::packet_receiver::PacketSink;

/// The dispatch sink over a served table.
pub struct OffChannelDispatch {
    /// The table the walk delivers on.
    pub table: Rc<InterfaceTable>,
}

impl PacketSink for OffChannelDispatch {
    fn process_packet(&self, addr: &Address, packet: &mut Packet) -> Reason {
        let first_request = if packet.has_flags(flags::HAS_REQUESTS) {
            match packet.strip_footer_u16() {
                // The footer value counts from the flags word; the walk
                // translates it against the body slice itself.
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
