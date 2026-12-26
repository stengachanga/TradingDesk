//! Shared quote hub and cross-window link bus (V2-4, C3, NFR-PERF-1/2).
//!
//! One backend process owns the broker stream. Every window (main and
//! `desk-win-*`, desktop or browser preview) is a thin subscriber of this hub:
//! opening a window adds a subscriber, never an upstream broker subscription.
//! Each subscriber has a bounded queue; when it overflows, intermediate quote
//! frames are coalesced into the newest one and counted as dropped, while
//! reliable events (orders, errors, link changes) are never dropped.
//!
//! The link bus keeps the current instrument of the colour channels (`blue`,
//! `green`, `amber`) for all windows. Updates carry the origin window and a
//! monotonically increasing revision so a window ignores its own echo and stale
//! updates, which prevents feedback loops between windows.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use desk_core::{ApiError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Default per-subscriber queue capacity (bounded channels, NFR-PERF-2).
pub const DEFAULT_SUBSCRIBER_CAPACITY: usize = 32;
/// Quote frames are coalesced into 50–100 ms frames (NFR-PERF-2).
pub const COALESCE_FRAME_MS: u64 = 75;
pub const LINK_CHANNELS: [&str; 3] = ["blue", "green", "amber"];
const MAX_WINDOW_ID: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubEvent {
    pub seq: u64,
    /// `quotes` or a reliable kind (`orders`, `error`, `links`).
    pub kind: String,
    pub payload: Value,
}

impl HubEvent {
    pub fn is_quote(&self) -> bool {
        self.kind == "quotes"
    }
}

#[derive(Debug, Default)]
struct SubscriberQueue {
    window_id: String,
    capacity: usize,
    queue: VecDeque<HubEvent>,
    delivered: u64,
    dropped_quotes: u64,
    coalesced: u64,
}

impl SubscriberQueue {
    fn push(&mut self, event: HubEvent) {
        if event.is_quote() {
            // Keep only the newest quote frame per run of quote frames.
            if let Some(last) = self.queue.back_mut() {
                if last.is_quote() {
                    *last = event;
                    self.coalesced += 1;
                    return;
                }
            }
        }
        if self.queue.len() >= self.capacity {
            // Drop the oldest quote frame first; reliable events are kept even
            // if that means exceeding the capacity temporarily.
            if let Some(pos) = self.queue.iter().position(HubEvent::is_quote) {
                self.queue.remove(pos);
                self.dropped_quotes += 1;
            } else if event.is_quote() {
                self.dropped_quotes += 1;
                return;
            }
        }
        self.queue.push_back(event);
    }
}

#[derive(Debug, Default)]
struct HubInner {
    subscribers: BTreeMap<u64, SubscriberQueue>,
    upstream_streams: u64,
    upstream_subscriptions: BTreeMap<String, u64>,
    published: u64,
    peak_subscribers: u64,
}

/// Fan-out hub shared by all windows.
#[derive(Debug, Default)]
pub struct QuoteHub {
    inner: Mutex<HubInner>,
    ready: Condvar,
    next_seq: AtomicU64,
    next_id: AtomicU64,
}

impl QuoteHub {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HubInner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The process opened its single upstream broker stream.
    pub fn mark_upstream_stream_started(&self) {
        self.lock().upstream_streams = 1;
    }

    /// Record that the upstream stream subscribes to an instrument once.
    pub fn register_upstream_subscription(&self, key: &str) {
        let mut inner = self.lock();
        inner
            .upstream_subscriptions
            .entry(key.to_string())
            .or_insert(1);
    }

    pub fn subscribe(&self, window_id: &str) -> u64 {
        self.subscribe_with_capacity(window_id, DEFAULT_SUBSCRIBER_CAPACITY)
    }

    pub fn subscribe_with_capacity(&self, window_id: &str, capacity: usize) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        let mut inner = self.lock();
        inner.subscribers.insert(
            id,
            SubscriberQueue {
                window_id: window_id.chars().take(MAX_WINDOW_ID).collect(),
                capacity: capacity.max(1),
                ..Default::default()
            },
        );
        let count = inner.subscribers.len() as u64;
        inner.peak_subscribers = inner.peak_subscribers.max(count);
        id
    }

    pub fn unsubscribe(&self, id: u64) -> bool {
        self.lock().subscribers.remove(&id).is_some()
    }

    /// Publish to every subscriber. Quote frames coalesce; reliable events don't.
    pub fn publish(&self, kind: &str, payload: Value) -> u64 {
        let seq = self.next_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let event = HubEvent {
            seq,
            kind: kind.to_string(),
            payload,
        };
        let mut inner = self.lock();
        inner.published += 1;
        for sub in inner.subscribers.values_mut() {
            sub.push(event.clone());
        }
        drop(inner);
        self.ready.notify_all();
        seq
    }

    pub fn publish_quotes(&self, payload: Value) -> u64 {
        self.publish("quotes", payload)
    }

    /// Drain everything queued for a subscriber.
    pub fn drain(&self, id: u64) -> Vec<HubEvent> {
        let mut inner = self.lock();
        match inner.subscribers.get_mut(&id) {
            Some(sub) => {
                let events: Vec<HubEvent> = sub.queue.drain(..).collect();
                sub.delivered += events.len() as u64;
                events
            }
            None => Vec::new(),
        }
    }

    /// Wait until the subscriber has events or the timeout elapses.
    pub fn wait(&self, id: u64, timeout: Duration) -> Vec<HubEvent> {
        let deadline = Instant::now() + timeout;
        let mut inner = self.lock();
        loop {
            match inner.subscribers.get(&id) {
                Some(sub) if !sub.queue.is_empty() => break,
                None => return Vec::new(),
                _ => {}
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (guard, _) = self
                .ready
                .wait_timeout(inner, deadline - now)
                .unwrap_or_else(|p| p.into_inner());
            inner = guard;
        }
        drop(inner);
        self.drain(id)
    }

    pub fn stats(&self) -> Value {
        let inner = self.lock();
        let subscribers: Vec<Value> = inner
            .subscribers
            .iter()
            .map(|(id, s)| {
                json!({
                    "subscriberId": id,
                    "windowId": s.window_id,
                    "queued": s.queue.len(),
                    "capacity": s.capacity,
                    "delivered": s.delivered,
                    "droppedQuotes": s.dropped_quotes,
                    "coalesced": s.coalesced,
                })
            })
            .collect();
        let mut windows: Vec<&str> = inner
            .subscribers
            .values()
            .map(|s| s.window_id.as_str())
            .collect();
        windows.sort_unstable();
        windows.dedup();
        json!({
            "upstreamStreams": inner.upstream_streams,
            "upstreamSubscriptions": inner.upstream_subscriptions.len(),
            "subscribers": inner.subscribers.len(),
            "windows": windows,
            "peakSubscribers": inner.peak_subscribers,
            "published": inner.published,
            "coalesceFrameMs": COALESCE_FRAME_MS,
            "subscriberCapacity": DEFAULT_SUBSCRIBER_CAPACITY,
            "details": subscribers,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelLink {
    pub instrument: Value,
    pub revision: u64,
    pub origin: String,
}

#[derive(Debug, Default)]
struct LinkInner {
    revision: u64,
    channels: BTreeMap<String, ChannelLink>,
}

/// Current instrument per colour channel, shared by all windows.
#[derive(Debug, Default)]
pub struct LinkBus {
    inner: Mutex<LinkInner>,
}

fn valid_window_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_WINDOW_ID
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

fn valid_instrument(value: &Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    let text = |key: &str, max: usize| {
        obj.get(key)
            .and_then(Value::as_str)
            .map(|s| !s.is_empty() && s.len() <= max)
            .unwrap_or(false)
    };
    text("ticker", 64)
        && text("venue", 32)
        && obj
            .get("name")
            .and_then(Value::as_str)
            .map(|s| s.len() <= 256)
            .unwrap_or(true)
}

impl LinkBus {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, LinkInner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn snapshot(&self) -> Value {
        let inner = self.lock();
        json!({
            "revision": inner.revision,
            "channels": inner.channels,
        })
    }

    /// Apply `{ channel, instrument, origin }`. Returns the new snapshot.
    pub fn update(&self, body: &str) -> Result<Value, ApiError> {
        let value: Value = serde_json::from_str(body).map_err(|_| {
            ApiError::new(ErrorCode::InvalidArgument, "Тело запроса не является JSON.")
        })?;
        let channel = value.get("channel").and_then(Value::as_str).unwrap_or("");
        if !LINK_CHANNELS.contains(&channel) {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "channel должен быть blue, green или amber.",
            )
            .with_detail("field", "channel"));
        }
        let origin = value.get("origin").and_then(Value::as_str).unwrap_or("");
        if !valid_window_id(origin) {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "origin должен быть идентификатором окна.",
            )
            .with_detail("field", "origin"));
        }
        let instrument = value.get("instrument").cloned().unwrap_or(Value::Null);
        if !valid_instrument(&instrument) {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "instrument должен содержать ticker, venue и name.",
            )
            .with_detail("field", "instrument"));
        }
        let instrument = json!({
            "ticker": instrument["ticker"],
            "venue": instrument["venue"],
            "name": instrument.get("name").cloned().unwrap_or(json!("")),
        });
        let mut inner = self.lock();
        let unchanged = inner
            .channels
            .get(channel)
            .map(|c| c.instrument == instrument)
            .unwrap_or(false);
        if !unchanged {
            inner.revision += 1;
            let revision = inner.revision;
            inner.channels.insert(
                channel.to_string(),
                ChannelLink {
                    instrument,
                    revision,
                    origin: origin.to_string(),
                },
            );
        }
        drop(inner);
        Ok(self.snapshot())
    }
}

/// Shared multi-window state of the backend process.
#[derive(Debug, Default)]
pub struct WindowHub {
    pub quotes: QuoteHub,
    pub links: LinkBus,
}

impl WindowHub {
    pub fn new() -> Self {
        Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(n: u64) -> Value {
        json!({ "n": n })
    }

    #[test]
    fn subscribers_do_not_add_upstream_streams() {
        let hub = QuoteHub::new();
        hub.mark_upstream_stream_started();
        hub.register_upstream_subscription("SBER@MOEX");
        hub.register_upstream_subscription("SBER@MOEX");
        let a = hub.subscribe("main");
        let stats = hub.stats();
        assert_eq!(stats["subscribers"], 1);
        hub.subscribe("desk-win-1");
        hub.subscribe("desk-win-2");
        let stats = hub.stats();
        assert_eq!(stats["subscribers"], 3);
        assert_eq!(stats["upstreamStreams"], 1);
        assert_eq!(stats["upstreamSubscriptions"], 1);
        hub.publish_quotes(quote(1));
        for id in [a] {
            assert_eq!(hub.drain(id).len(), 1);
        }
        assert!(hub.unsubscribe(a));
        assert_eq!(hub.stats()["subscribers"], 2);
        assert_eq!(hub.stats()["upstreamStreams"], 1);
    }

    #[test]
    fn quote_frames_coalesce_to_latest() {
        let hub = QuoteHub::new();
        let a = hub.subscribe("main");
        hub.publish_quotes(quote(1));
        hub.publish_quotes(quote(2));
        hub.publish_quotes(quote(3));
        let events = hub.drain(a);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].payload["n"], 3);
    }

    #[test]
    fn bounded_queue_drops_quotes_but_not_reliable_events() {
        let hub = QuoteHub::new();
        let a = hub.subscribe_with_capacity("slow", 3);
        for n in 0..5 {
            hub.publish("orders", json!({ "n": n }));
            hub.publish_quotes(quote(n));
        }
        hub.publish("error", json!({ "message": "x" }));
        let events = hub.drain(a);
        let reliable: Vec<u64> = events
            .iter()
            .filter(|e| !e.is_quote())
            .map(|e| e.seq)
            .collect();
        assert_eq!(
            reliable.len(),
            6,
            "orders and error events are never dropped"
        );
        assert!(events.len() <= 3 + 6);
        let stats = hub.stats();
        assert!(stats["details"][0]["droppedQuotes"].as_u64().unwrap() > 0);
    }

    #[test]
    fn reliable_only_queue_may_exceed_capacity() {
        let hub = QuoteHub::new();
        let a = hub.subscribe_with_capacity("slow", 2);
        for n in 0..5 {
            hub.publish("orders", json!({ "n": n }));
        }
        assert_eq!(hub.drain(a).len(), 5);
    }

    #[test]
    fn wait_returns_after_publish() {
        let hub = std::sync::Arc::new(QuoteHub::new());
        let a = hub.subscribe("main");
        let h2 = hub.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            h2.publish_quotes(quote(9));
        });
        let events = hub.wait(a, Duration::from_secs(2));
        t.join().unwrap();
        assert_eq!(events.len(), 1);
        assert!(hub.wait(a, Duration::from_millis(10)).is_empty());
    }

    #[test]
    fn link_bus_tracks_channels_and_revisions() {
        let bus = LinkBus::new();
        let sber = json!({ "ticker": "SBER", "venue": "MOEX", "name": "Sberbank" });
        let gazp = json!({ "ticker": "GAZP", "venue": "MOEX", "name": "Gazprom" });
        let snap = bus
            .update(&json!({ "channel": "blue", "instrument": sber, "origin": "main" }).to_string())
            .unwrap();
        assert_eq!(snap["revision"], 1);
        assert_eq!(snap["channels"]["blue"]["origin"], "main");
        // Same instrument again: no new revision (no echo storm).
        let snap = bus
            .update(
                &json!({ "channel": "blue", "instrument": sber, "origin": "desk-win-1" })
                    .to_string(),
            )
            .unwrap();
        assert_eq!(snap["revision"], 1);
        let snap = bus
            .update(
                &json!({ "channel": "blue", "instrument": gazp, "origin": "desk-win-1" })
                    .to_string(),
            )
            .unwrap();
        assert_eq!(snap["revision"], 2);
        assert_eq!(snap["channels"]["blue"]["instrument"]["ticker"], "GAZP");
    }

    #[test]
    fn link_bus_rejects_bad_input() {
        let bus = LinkBus::new();
        let sber = json!({ "ticker": "SBER", "venue": "MOEX", "name": "Sberbank" });
        for body in [
            "nope".to_string(),
            json!({ "channel": "none", "instrument": sber, "origin": "main" }).to_string(),
            json!({ "channel": "red", "instrument": sber, "origin": "main" }).to_string(),
            json!({ "channel": "blue", "instrument": sber, "origin": "" }).to_string(),
            json!({ "channel": "blue", "instrument": { "ticker": "SBER" }, "origin": "main" })
                .to_string(),
        ] {
            let err = bus.update(&body).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidArgument);
        }
        assert_eq!(bus.snapshot()["revision"], 0);
    }
}
