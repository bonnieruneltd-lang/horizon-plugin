//! The per-connection outbound queue (I2b).
//!
//! One writer per connection: the connection task owns the socket, so outbound
//! packets are handed to it instead of being written from anywhere else. Two
//! bounds, both explicit:
//!
//! - [`OutboundQueue`] is a `VecDeque<(id, body)>` with a hard depth
//!   ([`OutboundQueue::DEFAULT_DEPTH`]). The play loop drains it on its own
//!   select loop; a push past the depth is refused, never grown. The session
//!   turns that refusal into a play `Disconnect` naming the overflow.
//! - [`OutboundSender`] is a bounded `tokio::sync::mpsc` handle so a future
//!   region adapter can `try_send` a packet without blocking, without a lock and
//!   without ever awaiting. A full channel returns [`OutboundError::Full`]; the
//!   adapter's contract is documented on [`OutboundSender::send`].
//!
//! Enqueue-then-drain is what makes I2b streaming rather than a one-shot write:
//! the bootstrap packets and every later world update travel the same path.
//! Control packets (keep-alive, disconnect) are written directly by the
//! connection task and are deliberately **not** queued: a full data queue must
//! not be able to silence the liveness check.
//!
//! No packet id is decoded or hard-coded here; the id is carried opaquely and
//! originates in `horizon_ui::proto`.

use crate::net::frame::MAX_FRAME_LEN;
use crate::net::state::ClientboundId;
use horizon_core::wire::VarInt;
use std::collections::VecDeque;
use thiserror::Error;
use tokio::sync::mpsc;

/// One clientbound play packet waiting for the socket: the packet id and the
/// body after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outbound {
    /// Packet id (read from the UI table by the caller).
    pub id: i32,
    /// Payload bytes after the id, without the frame length prefix.
    pub body: Vec<u8>,
}

impl Outbound {
    /// Builds a packet from a typed clientbound id.
    pub fn new(id: ClientboundId, body: Vec<u8>) -> Self {
        Self { id: id.0, body }
    }

    /// `VarInt(id) || body`, the payload a frame wraps.
    pub fn encode(&self) -> Vec<u8> {
        let id = VarInt::new(self.id);
        let mut out = Vec::with_capacity(id.encoded_len() + self.body.len());
        id.write_to(&mut out);
        out.extend_from_slice(&self.body);
        out
    }
}

/// Why a packet was refused. None of these is reachable from client bytes: they
/// are server-side backpressure (and one protocol limit), and none is ignored by
/// the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum OutboundError {
    #[error("outbound queue is full ({depth} packets); refusing packet {id:#04x}")]
    Full { id: i32, depth: usize },
    #[error("outbound packet {id:#04x} is {len} bytes, above the {max}-byte frame cap")]
    TooLarge { id: i32, len: usize, max: usize },
    #[error("the connection's outbound receiver is gone")]
    Closed,
}

/// A bounded FIFO of packets for one connection.
#[derive(Debug)]
pub struct OutboundQueue {
    depth: usize,
    packets: VecDeque<Outbound>,
}

impl OutboundQueue {
    /// Default depth: enough for a burst of chunk updates, small enough that a
    /// stalled client is noticed instead of buffered.
    pub const DEFAULT_DEPTH: usize = 256;

    /// A queue that refuses the `(depth + 1)`th packet. `depth` 0 refuses
    /// everything, which is how the overflow path is tested.
    pub fn with_capacity(depth: usize) -> Self {
        Self {
            depth,
            packets: VecDeque::new(),
        }
    }

    /// A queue at [`Self::DEFAULT_DEPTH`].
    pub fn new() -> Self {
        Self::with_capacity(Self::DEFAULT_DEPTH)
    }

    /// Configured depth.
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// Queued packets.
    pub fn len(&self) -> usize {
        self.packets.len()
    }

    /// True when nothing is queued.
    pub fn is_empty(&self) -> bool {
        self.packets.is_empty()
    }

    /// Queues a packet, refusing it when the queue is full or the frame it would
    /// become is over the protocol's 21-bit frame cap.
    pub fn push(&mut self, packet: Outbound) -> Result<(), OutboundError> {
        let total = VarInt::new(packet.id).encoded_len() + packet.body.len();
        if total > MAX_FRAME_LEN {
            return Err(OutboundError::TooLarge {
                id: packet.id,
                len: total,
                max: MAX_FRAME_LEN,
            });
        }
        if self.packets.len() >= self.depth {
            return Err(OutboundError::Full {
                id: packet.id,
                depth: self.depth,
            });
        }
        self.packets.push_back(packet);
        Ok(())
    }

    /// Takes the oldest packet.
    pub fn pop(&mut self) -> Option<Outbound> {
        self.packets.pop_front()
    }
}

impl Default for OutboundQueue {
    fn default() -> Self {
        Self::new()
    }
}

/// The sending half of a per-connection ingress channel.
///
/// A region adapter (I3+) holds one of these per player and calls [`Self::send`]
/// from wherever it produced a packet. It never blocks the region task and never
/// holds a lock: the connection task owns the socket and the queue.
#[derive(Debug, Clone)]
pub struct OutboundSender {
    tx: mpsc::Sender<Outbound>,
    depth: usize,
}

impl OutboundSender {
    /// Hands one packet to the connection task.
    ///
    /// Non-blocking. [`OutboundError::Full`] means the connection is not keeping
    /// up: the caller must drop the packet **and** end the session (close the
    /// connection) rather than retry into a growing buffer —
    /// [`OutboundQueue::push`] on the receiving side enforces the same rule.
    pub fn send(&self, packet: Outbound) -> Result<(), OutboundError> {
        match self.tx.try_send(packet) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(packet)) => Err(OutboundError::Full {
                id: packet.id,
                depth: self.depth,
            }),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(OutboundError::Closed),
        }
    }

    /// True once the connection task has dropped its receiver.
    pub fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }
}

/// A bounded ingress channel and its sending half.
///
/// The channel bound is the connection task's memory bound for packets produced
/// elsewhere; `depth` is deliberately the same order as
/// [`OutboundQueue::DEFAULT_DEPTH`] so a slow socket surfaces as backpressure at
/// the producer instead of a buffer that grows without limit.
pub fn outbound_channel(depth: usize) -> (OutboundSender, mpsc::Receiver<Outbound>) {
    let (tx, rx) = mpsc::channel(depth.max(1));
    (OutboundSender { tx, depth }, rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(id: ClientboundId, len: usize) -> Outbound {
        Outbound::new(id, vec![0u8; len])
    }

    #[test]
    fn the_queue_refuses_at_its_depth_and_never_grows() {
        let mut queue = OutboundQueue::with_capacity(2);
        assert_eq!(queue.depth(), 2);
        assert!(queue.push(packet(ClientboundId(0x24), 8)).is_ok());
        assert!(queue.push(packet(ClientboundId(0x24), 8)).is_ok());
        assert_eq!(queue.len(), 2);

        assert_eq!(
            queue.push(packet(ClientboundId(0x24), 8)),
            Err(OutboundError::Full { id: 0x24, depth: 2 }),
            "a full queue refuses the packet instead of growing"
        );
        assert_eq!(queue.len(), 2, "the refused packet was not stored");

        // FIFO: the drain writes the oldest packet first.
        assert_eq!(queue.pop().map(|packet| packet.id), Some(0x24));
        assert_eq!(queue.pop().map(|packet| packet.id), Some(0x24));
        assert_eq!(queue.pop(), None);

        // Depth 0 refuses everything, which is the overflow path the play loop
        // reports as a disconnect.
        let mut none = OutboundQueue::with_capacity(0);
        assert!(matches!(
            none.push(packet(ClientboundId(0x28), 1)),
            Err(OutboundError::Full { depth: 0, .. })
        ));
        assert!(none.is_empty());
    }

    #[test]
    fn a_packet_that_would_exceed_the_frame_cap_is_refused_before_the_queue() {
        let mut queue = OutboundQueue::new();
        assert_eq!(
            queue.push(packet(ClientboundId(0x24), MAX_FRAME_LEN)),
            Err(OutboundError::TooLarge {
                id: 0x24,
                len: MAX_FRAME_LEN + 1,
                max: MAX_FRAME_LEN
            })
        );
        assert!(queue.is_empty());
    }

    #[test]
    fn the_payload_is_the_ui_id_then_the_body() {
        let packet = Outbound::new(
            ClientboundId(horizon_ui::clientbound::CHUNK_DATA),
            vec![1, 2],
        );
        assert_eq!(packet.encode(), vec![0x24, 1, 2]);
    }

    #[test]
    fn the_ingress_channel_is_bounded_and_reports_a_full_channel() {
        let (sender, mut receiver) = outbound_channel(1);
        assert!(sender
            .send(Outbound::new(ClientboundId(0x4E), vec![0, 0]))
            .is_ok());
        assert_eq!(
            sender.send(Outbound::new(ClientboundId(0x4E), Vec::new())),
            Err(OutboundError::Full { id: 0x4E, depth: 1 })
        );
        assert!(receiver.try_recv().is_ok(), "the first packet arrived");
        drop(receiver);
        assert!(sender.is_closed());
        assert_eq!(
            sender.send(Outbound::new(ClientboundId(0x4E), Vec::new())),
            Err(OutboundError::Closed)
        );
    }
}
