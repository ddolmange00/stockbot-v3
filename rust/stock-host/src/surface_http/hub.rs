//! `/ws/v1` fan-out (`plan/UI.md` §14, `IMP-60` §6).
//!
//! Each client owns a bounded queue of [`CLIENT_QUEUE`] messages. The producer
//! — the importer thread — only ever calls `try_send`: it never waits for a
//! client. A client whose queue is full is a slow consumer; it alone is
//! removed and told to close (its socket is dropped even mid-write), and every
//! other client keeps receiving. `seq` rises by one per broadcast under the
//! same lock that registers clients, so a `hello{seq}` is followed by exactly
//! the broadcasts after `seq`; a client that sees a gap refetches every GET.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{Notify, mpsc};

/// Per-client outbound queue bound (§14).
pub const CLIENT_QUEUE: usize = 64;

/// Invalidation topics, in `hello` order (§14, then §15 — the two candidate
/// views are separate topics — then DAT-22's market context, then §16's
/// runner models, then §17's stage-4 models, then §21's atlas, then DESK-1018 C5's macro panel,
/// then the market direction).
pub const TOPICS: [&str; 31] = [
    "safety",
    "index_strip",
    "symbols",
    "briefing",
    "sector_flow",
    "calendar",
    "event_radar",
    "automation",
    "candidates_top5",
    "candidates_full",
    "session_reports",
    "market_context",
    "runtime_auto_kr",
    "runtime_auto_us",
    "runtime_account_kr",
    "runtime_account_us",
    "runtime_system",
    "discover_kr",
    "discover_us",
    "screener",
    "atlas_map_kr",
    "atlas_map_us",
    "atlas_knowledge",
    "atlas_library",
    "atlas_sectors",
    "atlas_graph_kr",
    "atlas_graph_us",
    "atlas_intraday_kr",
    "atlas_intraday_us",
    "macro_panel",
    "market_direction",
];

struct Client {
    id: u64,
    sender: mpsc::Sender<Arc<str>>,
    kill: Arc<Notify>,
}

#[derive(Default)]
struct Inner {
    next_id: u64,
    seq: u64,
    clients: Vec<Client>,
    sent: u64,
    dropped: u64,
    closed: bool,
}

/// The fan-out hub.
#[derive(Default)]
pub struct Hub {
    inner: Mutex<Inner>,
}

/// One registered client.
pub struct Subscription {
    /// Hub-assigned id.
    pub id: u64,
    /// The `seq` its `hello` carries: every later broadcast reaches its queue.
    pub seq: u64,
    /// Its bounded queue.
    pub receiver: mpsc::Receiver<Arc<str>>,
    /// Signalled when the hub drops it (slow consumer) or closes.
    pub kill: Arc<Notify>,
}

/// What one broadcast did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broadcast {
    /// The broadcast's `seq`.
    pub seq: u64,
    /// Clients whose queue accepted it.
    pub delivered: usize,
    /// Clients dropped because their queue was full.
    pub dropped: usize,
}

/// `ws{clients, sent, dropped}` of the health model, plus the last `seq`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HubStats {
    /// Registered clients.
    pub clients: usize,
    /// Invalidations handed to client queues since start.
    pub sent: u64,
    /// Clients dropped as slow consumers since start.
    pub dropped: u64,
    /// Last broadcast `seq`.
    pub seq: u64,
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A poisoned lock only means a holder panicked; the client list is
        // still a valid list.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers a client. `None` once the hub is closed.
    pub fn subscribe(&self) -> Option<Subscription> {
        let mut inner = self.lock();
        if inner.closed {
            return None;
        }
        let (sender, receiver) = mpsc::channel(CLIENT_QUEUE);
        let kill = Arc::new(Notify::new());
        inner.next_id += 1;
        let id = inner.next_id;
        inner.clients.push(Client {
            id,
            sender,
            kill: Arc::clone(&kill),
        });
        Some(Subscription {
            id,
            seq: inner.seq,
            receiver,
            kill,
        })
    }

    /// Removes a client (idempotent).
    pub fn unsubscribe(&self, id: u64) {
        self.lock().clients.retain(|client| client.id != id);
    }

    /// Queues `{"type":"invalidate",…}` to every client without waiting;
    /// a full queue drops that client only.
    pub fn broadcast(&self, topic: &str, snapshot_id: &str) -> Broadcast {
        let mut inner = self.lock();
        inner.seq += 1;
        let seq = inner.seq;
        let message: Arc<str> = serde_json::json!({
            "type": "invalidate",
            "topic": topic,
            "snapshot_id": snapshot_id,
            "seq": seq,
        })
        .to_string()
        .into();
        let (mut delivered, mut dropped) = (0, 0);
        inner.clients.retain(
            |client| match client.sender.try_send(Arc::clone(&message)) {
                Ok(()) => {
                    delivered += 1;
                    true
                }
                Err(TrySendError::Full(_)) => {
                    client.kill.notify_one();
                    dropped += 1;
                    false
                }
                Err(TrySendError::Closed(_)) => false,
            },
        );
        inner.dropped += dropped as u64;
        inner.sent += delivered as u64;
        Broadcast {
            seq,
            delivered,
            dropped,
        }
    }

    /// Queues `message` to one client without waiting (the live view,
    /// `super::live`); a full queue drops that client as [`Hub::broadcast`]
    /// does. Returns whether it was queued. No `seq`: a live message is not an
    /// invalidation and its loss is repaired by the next one, not a refetch.
    pub fn send_to(&self, id: u64, message: Arc<str>) -> bool {
        let mut inner = self.lock();
        let Some(index) = inner.clients.iter().position(|client| client.id == id) else {
            return false;
        };
        match inner.clients[index].sender.try_send(message) {
            Ok(()) => {
                inner.sent += 1;
                true
            }
            Err(TrySendError::Full(_)) => {
                let client = inner.clients.remove(index);
                client.kill.notify_one();
                inner.dropped += 1;
                false
            }
            Err(TrySendError::Closed(_)) => {
                inner.clients.remove(index);
                false
            }
        }
    }

    /// Current counters.
    pub fn stats(&self) -> HubStats {
        let inner = self.lock();
        HubStats {
            clients: inner.clients.len(),
            sent: inner.sent,
            dropped: inner.dropped,
            seq: inner.seq,
        }
    }

    /// Refuses new clients and tells every connected one to close.
    pub fn close(&self) {
        let mut inner = self.lock();
        inner.closed = true;
        for client in inner.clients.drain(..) {
            client.kill.notify_one();
        }
    }

    /// The `hello` a client receives first.
    pub fn hello(seq: u64) -> String {
        serde_json::json!({"type": "hello", "seq": seq, "topics": TOPICS}).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_queue_drops_only_that_client_and_never_blocks() {
        let hub = Hub::default();
        let slow = hub.subscribe().unwrap();
        let mut fast = hub.subscribe().unwrap();
        for n in 1..=CLIENT_QUEUE as u64 {
            let report = hub.broadcast("safety", "id");
            assert_eq!(report.seq, n);
            assert_eq!(report.dropped, 0);
            // the fast client drains its queue
            assert!(fast.receiver.try_recv().is_ok());
        }
        // the 65th message does not fit the slow client's queue
        let report = hub.broadcast("safety", "id");
        assert_eq!(report.dropped, 1);
        assert_eq!(report.delivered, 1);
        assert_eq!(hub.stats().clients, 1);
        assert_eq!(hub.stats().dropped, 1);
        assert!(fast.receiver.try_recv().is_ok());
        // the dropped client was told to close
        let mut notified = std::pin::pin!(slow.kill.notified());
        assert!(
            futures_poll_ready(notified.as_mut()),
            "slow client must be signalled"
        );
    }

    fn futures_poll_ready<F: std::future::Future>(future: std::pin::Pin<&mut F>) -> bool {
        let waker = std::task::Waker::noop();
        let mut context = std::task::Context::from_waker(waker);
        future.poll(&mut context).is_ready()
    }

    #[test]
    fn hello_seq_precedes_every_later_broadcast() {
        let hub = Hub::default();
        hub.broadcast("safety", "a");
        let mut client = hub.subscribe().unwrap();
        assert_eq!(client.seq, 1);
        hub.broadcast("index_strip", "b");
        let message = client.receiver.try_recv().unwrap();
        let value: serde_json::Value = serde_json::from_str(&message).unwrap();
        assert_eq!(value["seq"], 2);
        assert_eq!(value["topic"], "index_strip");
        assert_eq!(value["snapshot_id"], "b");
        assert_eq!(value["type"], "invalidate");
        hub.close();
        assert!(hub.subscribe().is_none());
    }
}
