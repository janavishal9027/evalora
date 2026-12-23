//! Relays WebRTC signalling between a candidate and the people watching. Media
//! flows directly between browsers and never through the server.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    Candidate,
    Observer(u64),
}

#[derive(Default)]
struct Room {
    candidate: Option<(u64, UnboundedSender<Value>)>,
    observers: HashMap<u64, UnboundedSender<Value>>,
}

#[derive(Default)]
struct Inner {
    rooms: HashMap<Uuid, Room>,
    next_id: u64,
}

#[derive(Default)]
pub struct Rooms(Mutex<Inner>);

impl Rooms {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Joins as the candidate. A reconnecting candidate replaces the old connection.
    pub fn join_candidate(&self, session: Uuid) -> (u64, UnboundedReceiver<Value>) {
        let (sender, receiver) = unbounded_channel();
        let mut inner = self.inner();
        inner.next_id += 1;
        let id = inner.next_id;
        let room = inner.rooms.entry(session).or_default();
        for (observer, channel) in &room.observers {
            // A closed channel belongs to someone who is leaving anyway.
            let _ = sender.send(json!({ "type": "observer_joined", "peer": observer }));
            let _ = channel.send(json!({ "type": "candidate_online" }));
        }
        room.candidate = Some((id, sender));
        (id, receiver)
    }

    pub fn join_observer(&self, session: Uuid) -> (u64, UnboundedReceiver<Value>) {
        let (sender, receiver) = unbounded_channel();
        let mut inner = self.inner();
        inner.next_id += 1;
        let id = inner.next_id;
        let room = inner.rooms.entry(session).or_default();
        if let Some((_, candidate)) = &room.candidate {
            let _ = sender.send(json!({ "type": "candidate_online" }));
            let _ = candidate.send(json!({ "type": "observer_joined", "peer": id }));
        }
        room.observers.insert(id, sender);
        (id, receiver)
    }

    pub fn leave(&self, session: Uuid, id: u64) {
        let mut inner = self.inner();
        let Some(room) = inner.rooms.get_mut(&session) else { return };
        if room.candidate.as_ref().is_some_and(|(candidate, _)| *candidate == id) {
            room.candidate = None;
            for channel in room.observers.values() {
                let _ = channel.send(json!({ "type": "candidate_offline" }));
            }
        } else if room.observers.remove(&id).is_some()
            && let Some((_, candidate)) = &room.candidate
        {
            let _ = candidate.send(json!({ "type": "observer_left", "peer": id }));
        }
        if room.candidate.is_none() && room.observers.is_empty() {
            inner.rooms.remove(&session);
        }
    }

    /// Passes an offer, answer or ICE candidate on. Observers can only reach the
    /// candidate, never each other.
    pub fn relay(&self, session: Uuid, from: Peer, to: Option<u64>, data: Value) {
        let inner = self.inner();
        let Some(room) = inner.rooms.get(&session) else { return };
        match from {
            Peer::Observer(id) => {
                if let Some((_, candidate)) = &room.candidate {
                    let _ = candidate.send(json!({ "type": "signal", "peer": id, "data": data }));
                }
            }
            Peer::Candidate => {
                if let Some(observer) = to.and_then(|id| room.observers.get(&id)) {
                    let _ = observer.send(json!({ "type": "signal", "data": data }));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relays_between_the_candidate_and_one_observer() {
        let (rooms, session) = (Rooms::default(), Uuid::now_v7());
        let (candidate, mut to_candidate) = rooms.join_candidate(session);
        let (observer, mut to_observer) = rooms.join_observer(session);
        let (other, mut to_other) = rooms.join_observer(session);
        assert_eq!(to_candidate.try_recv().unwrap()["peer"], observer);
        assert_eq!(to_candidate.try_recv().unwrap()["peer"], other);
        assert_eq!(to_observer.try_recv().unwrap()["type"], "candidate_online");
        rooms.relay(session, Peer::Candidate, Some(observer), json!("offer"));
        rooms.relay(session, Peer::Observer(observer), None, json!("answer"));
        assert_eq!(to_observer.try_recv().unwrap()["data"], "offer");
        assert_eq!(to_candidate.try_recv().unwrap()["data"], "answer");
        assert_eq!(to_other.try_recv().unwrap()["type"], "candidate_online");
        assert!(to_other.try_recv().is_err(), "signals are not broadcast");

        rooms.leave(session, candidate);
        assert_eq!(to_other.try_recv().unwrap()["type"], "candidate_offline");
        rooms.leave(session, observer);
        rooms.leave(session, other);
        assert!(rooms.inner().rooms.is_empty());
    }
}
