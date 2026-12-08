use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use serde::Serialize;
use serde_json::{json, value::RawValue};

use crate::{
    Shared,
    crypto::{is_mac_id, random_b64u},
    limits::RateWindow,
    next_conn_id, turn,
    ws::{
        CLOSE_REPLACED, Conn, Envelope, FIRST_MESSAGE, IDLE, Inbound, Outbox, authenticate, log_mac,
    },
};

pub const MAC_LABEL: &str = "flowdeck/relay/mac/v1";
pub const MAX_PHONES_PER_MAC: usize = 16;
const TURN_PER_MINUTE: usize = 30;

struct MacSlot {
    conn: u64,
    outbox: Outbox,
}

pub struct Hub {
    macs: HashMap<String, MacSlot>,
    phones: HashMap<String, HashMap<String, Outbox>>,
    turn: RateWindow,
}

impl Hub {
    pub fn new() -> Mutex<Self> {
        Mutex::new(Self {
            macs: HashMap::new(),
            phones: HashMap::new(),
            turn: RateWindow::new(TURN_PER_MINUTE, Duration::from_secs(60)),
        })
    }

    fn broadcast(&self, mac_id: &str, t: &str) {
        for phone in self
            .phones
            .get(mac_id)
            .into_iter()
            .flat_map(HashMap::values)
        {
            phone.json(&json!({"t": t}));
        }
    }

    fn current_mac(&self, mac_id: &str, conn: u64) -> Option<&Outbox> {
        self.macs
            .get(mac_id)
            .filter(|slot| slot.conn == conn)
            .map(|slot| &slot.outbox)
    }
}

#[derive(Serialize)]
struct FromPhone<'a> {
    t: &'static str,
    peer: &'a str,
    data: &'a RawValue,
}

#[derive(Serialize)]
struct FromMac<'a> {
    t: &'static str,
    data: &'a RawValue,
}

pub async fn run(mut conn: Conn, shared: Arc<Shared>) {
    let Some(text) = conn.recv_text(FIRST_MESSAGE).await else {
        conn.reject("bad-request");
        return;
    };
    let Some(hello) = Envelope::parse(&text) else {
        conn.reject("bad-request");
        return;
    };
    match hello.t.as_str() {
        "mac-hello" => {
            let key = hello.mac.clone();
            mac(conn, shared, key.as_deref()).await;
        }
        "phone-hello" => match hello.mac.filter(|mac| is_mac_id(mac)) {
            Some(mac_id) => phone(conn, shared, mac_id).await,
            None => conn.reject("bad-request"),
        },
        _ => conn.reject("bad-request"),
    }
}

async fn mac(mut conn: Conn, shared: Arc<Shared>, key: Option<&str>) {
    let Some(mac_id) = authenticate(&mut conn, key, MAC_LABEL).await else {
        log_mac("mac", "auth-failed", "");
        return;
    };
    let id = next_conn_id();
    {
        let mut hub = shared.hub.lock().expect("hub lock");
        conn.outbox.json(&json!({
            "t": "ready",
            "macId": mac_id,
            "turn": shared.config.turn_enabled(),
        }));
        let slot = MacSlot {
            conn: id,
            outbox: conn.outbox.clone(),
        };
        if let Some(old) = hub.macs.insert(mac_id.clone(), slot) {
            old.outbox.close(CLOSE_REPLACED);
        }
        hub.broadcast(&mac_id, "mac-online");
    }
    log_mac("mac", "ready", &mac_id);

    while let Some(inbound) = conn.recv(IDLE).await {
        let Inbound::Text(text) = inbound else {
            conn.outbox.error("bad-request");
            continue;
        };
        let Some(message) = Envelope::parse(&text) else {
            conn.outbox.error("bad-request");
            continue;
        };
        match (message.t.as_str(), message.peer, message.data) {
            ("send", Some(peer), Some(data)) => {
                let hub = shared.hub.lock().expect("hub lock");
                if hub.current_mac(&mac_id, id).is_none() {
                    continue;
                }
                match hub.phones.get(&mac_id).and_then(|phones| phones.get(&peer)) {
                    Some(phone) => phone.json(&FromMac { t: "from", data }),
                    None => conn.outbox.json(&json!({"t": "peer-closed", "peer": peer})),
                }
            }
            ("turn", Some(peer), _) => {
                let allowed = shared.hub.lock().expect("hub lock").turn.hit(&mac_id);
                if !allowed {
                    conn.outbox
                        .json(&json!({"t": "error", "code": "turn-limited", "peer": peer}));
                    continue;
                }
                let servers = turn::ice_servers(&shared.config, &mac_id, SystemTime::now());
                conn.outbox
                    .json(&json!({"t": "turn", "peer": peer, "iceServers": servers}));
            }
            _ => conn.outbox.error("bad-request"),
        }
    }

    let mut hub = shared.hub.lock().expect("hub lock");
    if hub.current_mac(&mac_id, id).is_some() {
        hub.macs.remove(&mac_id);
        hub.broadcast(&mac_id, "mac-offline");
        drop(hub);
        log_mac("mac", "closed", &mac_id);
    }
}

async fn phone(mut conn: Conn, shared: Arc<Shared>, mac_id: String) {
    let peer = random_b64u(16);
    {
        let mut hub = shared.hub.lock().expect("hub lock");
        let online = hub.macs.contains_key(&mac_id);
        let phones = hub.phones.entry(mac_id.clone()).or_default();
        if phones.len() >= MAX_PHONES_PER_MAC {
            drop(hub);
            conn.reject("too-many-phones");
            log_mac("phone", "refused", &mac_id);
            return;
        }
        conn.outbox
            .json(&json!({"t": "ready", "peer": peer, "online": online}));
        phones.insert(peer.clone(), conn.outbox.clone());
    }
    log_mac("phone", "ready", &mac_id);

    while let Some(inbound) = conn.recv(IDLE).await {
        let Inbound::Text(text) = inbound else {
            conn.outbox.error("bad-request");
            continue;
        };
        let Some(message) = Envelope::parse(&text) else {
            conn.outbox.error("bad-request");
            continue;
        };
        match (message.t.as_str(), message.data) {
            ("send", Some(data)) => {
                let hub = shared.hub.lock().expect("hub lock");
                match hub.macs.get(&mac_id) {
                    Some(mac) => mac.outbox.json(&FromPhone {
                        t: "from",
                        peer: &peer,
                        data,
                    }),
                    None => conn.outbox.error("mac-offline"),
                }
            }
            _ => conn.outbox.error("bad-request"),
        }
    }

    let mut hub = shared.hub.lock().expect("hub lock");
    if let Some(phones) = hub.phones.get_mut(&mac_id) {
        phones.remove(&peer);
        if phones.is_empty() {
            hub.phones.remove(&mac_id);
        }
    }
    if let Some(mac) = hub.macs.get(&mac_id) {
        mac.outbox.json(&json!({"t": "peer-closed", "peer": peer}));
    }
    drop(hub);
    log_mac("phone", "closed", &mac_id);
}
