//! Jellyfin's discovery: servers answer a broadcast on UDP 7359 with where they are.
use serde_json::{Value, json};
use std::collections::HashSet;
use std::net::{Ipv4Addr, UdpSocket};
use std::time::{Duration, Instant};

const PORT: u16 = 7359;
const QUESTION: &[u8] = b"who is JellyfinServer?";
const LISTEN: Duration = Duration::from_secs(2);

/// Each as `{"id","name","address"}`, after listening for them. A TV is on one network, which the broadcast reaches.
pub fn find_servers() -> Vec<Value> {
    let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else {
        return Vec::new();
    };
    if socket.set_broadcast(true).is_err()
        || socket
            .send_to(QUESTION, (Ipv4Addr::BROADCAST, PORT))
            .is_err()
    {
        return Vec::new();
    }
    let deadline = Instant::now() + LISTEN;
    let (mut found, mut seen) = (Vec::new(), HashSet::new());
    let mut buffer = [0u8; 4096];
    while let Some(left) = deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
    {
        if socket.set_read_timeout(Some(left)).is_err() {
            break;
        }
        let Ok((size, _)) = socket.recv_from(&mut buffer) else {
            break;
        };
        let Ok(answer) = serde_json::from_slice::<Value>(&buffer[..size]) else {
            continue;
        };
        let (Some(address), Some(name)) = (answer["Address"].as_str(), answer["Name"].as_str())
        else {
            continue;
        };
        let id = answer["Id"].as_str().unwrap_or(address);
        if seen.insert(id.to_string()) {
            found.push(json!({ "id": id, "name": name, "address": address }));
        }
    }
    found
}
