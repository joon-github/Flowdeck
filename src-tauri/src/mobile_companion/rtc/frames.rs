//! DataChannel framing: splitting large frames, request ids seen in this run, and the event log
//! a reconnecting phone resumes from.

use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};

const PART_THRESHOLD: usize = 15_000;
// JSON escaping can double quotes and backslashes, so a part's data stays well under 16 KiB.
const PART_DATA: usize = 7_000;
const MAX_PARTIALS: usize = 4;
pub const PHONE_FRAME_LIMIT: usize = 48 * 1024 * 1024;
const REMEMBERED_REQUESTS: usize = 512;
const EVENT_LOG: usize = 256;

pub fn split(frame: String) -> Vec<String> {
    if frame.len() <= PART_THRESHOLD {
        return vec![frame];
    }
    let mut pieces = Vec::new();
    let mut rest = frame.as_str();
    while !rest.is_empty() {
        let mut end = rest.len().min(PART_DATA);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        pieces.push(&rest[..end]);
        rest = &rest[end..];
    }
    let id = super::protocol::random_id();
    let of = pieces.len();
    pieces
        .into_iter()
        .enumerate()
        .map(|(n, data)| json!({"t": "part", "id": id, "n": n, "of": of, "data": data}).to_string())
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub struct Overflow;

struct Partial {
    of: usize,
    next: usize,
    text: String,
}

pub struct Reassembler {
    limit: usize,
    partials: HashMap<String, Partial>,
}

impl Reassembler {
    pub fn new(limit: usize) -> Self {
        Self { limit, partials: HashMap::new() }
    }

    /// Returns the complete frame text once its last part arrives.
    pub fn push(&mut self, text: String) -> Result<Option<String>, Overflow> {
        if text.len() > 64 * 1024 {
            return Err(Overflow);
        }
        let frame: Value = serde_json::from_str(&text).map_err(|_| Overflow)?;
        if frame["t"] != "part" {
            return Ok(Some(text));
        }
        let (Some(id), Some(n), Some(of), Some(data)) = (
            frame["id"].as_str().filter(|id| id.len() <= 64),
            frame["n"].as_u64().map(|n| n as usize),
            frame["of"].as_u64().map(|of| of as usize),
            frame["data"].as_str(),
        ) else {
            return Err(Overflow);
        };
        if !(2..=100_000).contains(&of) {
            return Err(Overflow);
        }
        if n == 0 {
            if self.partials.contains_key(id) || self.partials.len() >= MAX_PARTIALS {
                return Err(Overflow);
            }
            self.partials.insert(id.to_owned(), Partial { of, next: 0, text: String::new() });
        }
        let total: usize = self.partials.values().map(|partial| partial.text.len()).sum();
        let partial = self.partials.get_mut(id).ok_or(Overflow)?;
        if partial.of != of || partial.next != n || total + data.len() > self.limit {
            return Err(Overflow);
        }
        partial.text.push_str(data);
        partial.next += 1;
        if partial.next < of {
            return Ok(None);
        }
        Ok(self.partials.remove(id).map(|partial| partial.text))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Seen {
    New,
    Pending,
    Done(String),
}

/// Changing requests by id for this run, so a repeated id is never applied twice.
#[derive(Default)]
pub struct Requests {
    order: VecDeque<String>,
    results: HashMap<String, Option<String>>,
}

impl Requests {
    pub fn begin(&mut self, id: &str) -> Seen {
        match self.results.get(id) {
            Some(Some(response)) => return Seen::Done(response.clone()),
            Some(None) => return Seen::Pending,
            None => {}
        }
        if self.order.len() >= REMEMBERED_REQUESTS
            && let Some(oldest) = self.order.pop_front()
        {
            self.results.remove(&oldest);
        }
        self.order.push_back(id.to_owned());
        self.results.insert(id.to_owned(), None);
        Seen::New
    }

    pub fn finish(&mut self, id: &str, response: String) {
        if let Some(slot) = self.results.get_mut(id) {
            *slot = Some(response);
        }
    }
}

pub struct Events {
    run: String,
    seq: u64,
    log: VecDeque<(u64, String)>,
}

impl Events {
    pub fn new(run: String) -> Self {
        Self { run, seq: 0, log: VecDeque::new() }
    }

    pub fn run(&self) -> &str {
        &self.run
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn push(&mut self, kind: &str, data: Option<Value>) -> String {
        self.seq += 1;
        let mut event = json!({"t": "event", "run": self.run, "seq": self.seq, "kind": kind});
        if let Some(data) = data {
            event["data"] = data;
        }
        let frame = event.to_string();
        if self.log.len() >= EVENT_LOG {
            self.log.pop_front();
        }
        self.log.push_back((self.seq, frame.clone()));
        frame
    }

    /// The events after `seq` in this run, or `None` when the phone must reload everything.
    pub fn since(&self, run: Option<&str>, seq: u64) -> Option<Vec<String>> {
        if run != Some(self.run.as_str()) || seq > self.seq {
            return None;
        }
        if seq == self.seq {
            return Some(Vec::new());
        }
        let first = self.log.front()?.0;
        if seq + 1 < first {
            return None;
        }
        Some(self.log.iter().filter(|(event, _)| *event > seq).map(|(_, frame)| frame.clone()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_reassembles_large_frames_with_multibyte_text() {
        let body = "가\"\\".repeat(20_000);
        let frame = json!({"t": "res", "id": "1", "status": 200, "body": body}).to_string();
        let parts = split(frame.clone());
        assert!(parts.len() > 1);
        assert!(parts.iter().all(|part| part.len() < 16 * 1024));
        let mut reassembler = Reassembler::new(PHONE_FRAME_LIMIT);
        let mut done = None;
        for part in parts {
            done = reassembler.push(part).unwrap();
        }
        assert_eq!(done, Some(frame));
        assert_eq!(split("{}".into()), vec!["{}".to_owned()]);
    }

    #[test]
    fn rejects_out_of_order_oversized_and_too_many_partial_frames() {
        let part = |id: &str, n: usize, of: usize, data: &str| json!({"t": "part", "id": id, "n": n, "of": of, "data": data}).to_string();
        let mut reassembler = Reassembler::new(10);
        assert_eq!(reassembler.push(part("a", 1, 2, "x")), Err(Overflow));
        let mut reassembler = Reassembler::new(10);
        reassembler.push(part("a", 0, 2, "12345")).unwrap();
        assert_eq!(reassembler.push(part("a", 1, 2, "123456")), Err(Overflow));
        let mut reassembler = Reassembler::new(PHONE_FRAME_LIMIT);
        for id in ["a", "b", "c", "d"] {
            reassembler.push(part(id, 0, 2, "x")).unwrap();
        }
        assert_eq!(reassembler.push(part("e", 0, 2, "x")), Err(Overflow));
        assert_eq!(Reassembler::new(10).push("not json".into()), Err(Overflow));
    }

    #[test]
    fn remembers_changing_requests_by_id() {
        let mut requests = Requests::default();
        assert_eq!(requests.begin("a"), Seen::New);
        assert_eq!(requests.begin("a"), Seen::Pending);
        requests.finish("a", "done".into());
        assert_eq!(requests.begin("a"), Seen::Done("done".into()));
        for index in 0..REMEMBERED_REQUESTS {
            requests.begin(&index.to_string());
        }
        assert_eq!(requests.begin("a"), Seen::New);
    }

    #[test]
    fn resumes_events_only_within_the_same_run_and_log() {
        let mut events = Events::new("run".into());
        events.push("chat", None);
        events.push("permissions", Some(json!({"terminal": true})));
        assert_eq!(events.since(Some("run"), 1).unwrap().len(), 1);
        assert_eq!(events.since(Some("run"), 2).unwrap().len(), 0);
        assert!(events.since(Some("other"), 1).is_none());
        assert!(events.since(None, 0).is_none());
        assert!(events.since(Some("run"), 3).is_none());
        for _ in 0..EVENT_LOG {
            events.push("chat", None);
        }
        assert!(events.since(Some("run"), 1).is_none());
        assert_eq!(events.since(Some("run"), events.seq() - 3).unwrap().len(), 3);
    }
}
