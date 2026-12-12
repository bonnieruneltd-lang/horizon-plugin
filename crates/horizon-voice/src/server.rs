use crate::protocol::{Packet, ProtocolError, VoiceErrorCode};
use horizon_core::config::VoiceSettings;
use std::collections::BTreeMap;
use std::net::SocketAddr;

#[derive(Debug, Clone, PartialEq)]
pub struct ClientInfo {
    pub session: u64,
    pub player_id: u64,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub group: u32,
    pub capabilities: u32,
    pub last_seen_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outbound {
    pub to: SocketAddr,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VoiceMetrics {
    pub clients: usize,
    pub routed_frames: u64,
    pub rejected_handshakes: u64,
    pub expired_sessions: u64,
}

#[derive(Debug, Default)]
struct Counters {
    routed_frames: u64,
    rejected_handshakes: u64,
    expired_sessions: u64,
}

/// Stateless-per-datagram voice router. The UDP loop lives in the standalone
/// binary; this type has no game-tick dependency.
#[derive(Debug)]
pub struct VoiceServer {
    settings: VoiceSettings,
    clients: BTreeMap<SocketAddr, ClientInfo>,
    sessions: BTreeMap<u64, SocketAddr>,
    next_session: u64,
    counters: Counters,
}

impl VoiceServer {
    pub fn new(settings: VoiceSettings) -> Self {
        Self {
            settings,
            clients: BTreeMap::new(),
            sessions: BTreeMap::new(),
            next_session: 1,
            counters: Counters::default(),
        }
    }

    pub fn settings(&self) -> &VoiceSettings {
        &self.settings
    }

    pub fn client_count(&self) -> usize {
        self.clients.len()
    }

    pub fn client(&self, addr: &SocketAddr) -> Option<&ClientInfo> {
        self.clients.get(addr)
    }

    pub fn metrics(&self) -> VoiceMetrics {
        VoiceMetrics {
            clients: self.clients.len(),
            routed_frames: self.counters.routed_frames,
            rejected_handshakes: self.counters.rejected_handshakes,
            expired_sessions: self.counters.expired_sessions,
        }
    }

    pub fn handle(&mut self, data: &[u8], from: SocketAddr, now_ms: u64) -> Vec<Outbound> {
        let packet = match Packet::decode(data, self.settings.protocol_version) {
            Ok(packet) => packet,
            Err(error) => {
                let code = match error {
                    ProtocolError::UnsupportedVersion { .. } => VoiceErrorCode::UnsupportedVersion,
                    ProtocolError::TooLarge | ProtocolError::Malformed(_) => {
                        VoiceErrorCode::Malformed
                    }
                    _ => return Vec::new(),
                };
                return vec![error_out(from, code, self.settings.protocol_version)];
            }
        };
        match packet {
            Packet::Hello {
                player_id,
                token,
                x,
                y,
                z,
                group,
                capabilities,
            } => self.handle_hello(from, player_id, token, x, y, z, group, capabilities, now_ms),
            Packet::Position {
                session,
                x,
                y,
                z,
                group,
            } => {
                if !self.authenticate(from, session, now_ms) {
                    return vec![error_out(
                        from,
                        VoiceErrorCode::NotAuthenticated,
                        self.settings.protocol_version,
                    )];
                }
                if let Some(client) = self.clients.get_mut(&from) {
                    client.x = x;
                    client.y = y;
                    client.z = z;
                    client.group = group;
                }
                Vec::new()
            }
            Packet::Voice {
                session,
                sequence,
                timestamp_ms,
                group: _,
                payload,
            } => {
                if !self.authenticate(from, session, now_ms) {
                    return vec![error_out(
                        from,
                        VoiceErrorCode::NotAuthenticated,
                        self.settings.protocol_version,
                    )];
                }
                let group = self.clients.get(&from).map_or(0, |client| client.group);
                self.route_voice(from, session, sequence, timestamp_ms, group, payload)
            }
            Packet::Ping { nonce } => {
                if !self.clients.contains_key(&from) {
                    return Vec::new();
                }
                if let Some(client) = self.clients.get_mut(&from) {
                    client.last_seen_ms = now_ms;
                }
                vec![Outbound {
                    to: from,
                    bytes: Packet::Pong { nonce }.encode(self.settings.protocol_version),
                }]
            }
            Packet::Bye { session } => {
                if self
                    .clients
                    .get(&from)
                    .is_some_and(|client| client.session == session)
                {
                    self.remove(&from);
                }
                Vec::new()
            }
            Packet::Welcome { .. } | Packet::Pong { .. } | Packet::Error { .. } => Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_hello(
        &mut self,
        from: SocketAddr,
        player_id: u64,
        token: u64,
        x: f32,
        y: f32,
        z: f32,
        group: u32,
        capabilities: u32,
        now_ms: u64,
    ) -> Vec<Outbound> {
        if !self.settings.enabled {
            self.counters.rejected_handshakes += 1;
            return vec![error_out(
                from,
                VoiceErrorCode::Disabled,
                self.settings.protocol_version,
            )];
        }
        if self.settings.handshake_token != 0 && token != self.settings.handshake_token {
            self.counters.rejected_handshakes += 1;
            return vec![error_out(
                from,
                VoiceErrorCode::Unauthorized,
                self.settings.protocol_version,
            )];
        }
        if !self.clients.contains_key(&from) && self.clients.len() >= self.settings.max_speakers {
            self.counters.rejected_handshakes += 1;
            return vec![error_out(
                from,
                VoiceErrorCode::ServerFull,
                self.settings.protocol_version,
            )];
        }
        self.remove(&from);
        let session = self.next_session;
        self.next_session += 1;
        self.clients.insert(
            from,
            ClientInfo {
                session,
                player_id,
                x,
                y,
                z,
                group,
                capabilities,
                last_seen_ms: now_ms,
            },
        );
        self.sessions.insert(session, from);
        vec![Outbound {
            to: from,
            bytes: Packet::Welcome {
                session,
                sample_rate: self.settings.sample_rate,
                frame_ms: self.settings.frame_ms,
                bitrate: self.settings.bitrate,
            }
            .encode(self.settings.protocol_version),
        }]
    }

    fn authenticate(&mut self, from: SocketAddr, session: u64, now_ms: u64) -> bool {
        match self.clients.get_mut(&from) {
            Some(client) if client.session == session => {
                client.last_seen_ms = now_ms;
                true
            }
            _ => false,
        }
    }

    fn route_voice(
        &mut self,
        from: SocketAddr,
        session: u64,
        sequence: u32,
        timestamp_ms: u32,
        group: u32,
        payload: Vec<u8>,
    ) -> Vec<Outbound> {
        let Some(sender) = self.clients.get(&from).cloned() else {
            return Vec::new();
        };
        let bytes = Packet::Voice {
            session,
            sequence,
            timestamp_ms,
            group,
            payload,
        }
        .encode(self.settings.protocol_version);
        let radius_squared = self.settings.proximity_radius * self.settings.proximity_radius;
        let mut out = Vec::new();
        for (addr, client) in &self.clients {
            if *addr == from {
                continue;
            }
            let same_group = group != 0 && client.group == group;
            let near = distance_squared(&sender, client) <= radius_squared;
            if same_group || near {
                out.push(Outbound {
                    to: *addr,
                    bytes: bytes.clone(),
                });
                self.counters.routed_frames += 1;
            }
        }
        out
    }

    fn remove(&mut self, addr: &SocketAddr) {
        if let Some(client) = self.clients.remove(addr) {
            self.sessions.remove(&client.session);
        }
    }

    pub fn expire(&mut self, now_ms: u64) -> usize {
        let timeout = self.settings.session_timeout_ms;
        let expired: Vec<SocketAddr> = self
            .clients
            .iter()
            .filter(|(_, client)| now_ms.saturating_sub(client.last_seen_ms) > timeout)
            .map(|(addr, _)| *addr)
            .collect();
        for addr in &expired {
            self.remove(addr);
        }
        self.counters.expired_sessions += expired.len() as u64;
        expired.len()
    }
}

fn distance_squared(a: &ClientInfo, b: &ClientInfo) -> f32 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    let dz = a.z - b.z;
    dx * dx + dy * dy + dz * dz
}

fn error_out(to: SocketAddr, code: VoiceErrorCode, version: u16) -> Outbound {
    Outbound {
        to,
        bytes: Packet::Error { code }.encode(version),
    }
}
