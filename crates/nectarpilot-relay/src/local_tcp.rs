//! Encrypted local TCP relay transport (SEC-07 remediation).
//!
//! Defaults to loopback `127.0.0.1:39123`. A non-loopback bind is refused
//! unless `allow_lan: true` is explicitly configured, and every connection
//! always performs the ChaCha20-Poly1305 AEAD handshake from [`crate::crypto`]
//! before any relay envelope is exchanged. Optional mDNS metadata is exposed
//! as a descriptor and is never generated for loopback binds.

use crate::crypto::{
    accept_encrypted, connect_encrypted, validate_psk, EncryptedFrameChannel, EncryptedFrameReader,
    EncryptedFrameWriter, TransportError,
};
use crate::protocol::{
    error_envelope, Envelope, JoinPolicy, LocalRelayHub, RelayMessage, Role, PROTOCOL_VERSION,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::{ReadHalf, WriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

/// Default loopback bind address (never `0.0.0.0`).
pub const DEFAULT_LOCAL_BIND_ADDR: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
/// Default local relay port.
pub const DEFAULT_LOCAL_RELAY_PORT: u16 = 39123;
/// Canonical default bind descriptor for documentation/tests.
pub const LOCAL_RELAY_DEFAULT_ADDR: &str = "127.0.0.1:39123";
/// mDNS service type advertised only when explicitly enabled on a LAN bind.
pub const MDNS_SERVICE_TYPE: &str = "_nectarpilot._tcp.local.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalRelayBindConfig {
    pub bind_addr: IpAddr,
    pub port: u16,
    pub allow_lan: bool,
    pub psk_or_join_code: String,
    pub policy: JoinPolicy,
    pub max_members: usize,
    pub mdns_enabled: bool,
}

impl Default for LocalRelayBindConfig {
    fn default() -> Self {
        Self {
            bind_addr: DEFAULT_LOCAL_BIND_ADDR,
            port: DEFAULT_LOCAL_RELAY_PORT,
            allow_lan: false,
            psk_or_join_code: String::new(),
            policy: JoinPolicy::Approval,
            max_members: 8,
            mdns_enabled: false,
        }
    }
}

impl LocalRelayBindConfig {
    /// Loopback bind config with the given pairing code/PSK and port 39123.
    pub fn loopback(psk_or_join_code: impl Into<String>) -> Self {
        Self {
            psk_or_join_code: psk_or_join_code.into(),
            ..Self::default()
        }
    }

    pub fn with_port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    pub fn with_allow_lan(mut self, allow_lan: bool) -> Self {
        self.allow_lan = allow_lan;
        self
    }

    pub fn with_policy(mut self, policy: JoinPolicy) -> Self {
        self.policy = policy;
        self
    }

    pub fn with_max_members(mut self, max_members: usize) -> Self {
        self.max_members = max_members;
        self
    }

    pub fn with_mdns(mut self, mdns_enabled: bool) -> Self {
        self.mdns_enabled = mdns_enabled;
        self
    }

    /// Validate the security invariants before any socket is bound.
    pub fn validate(&self) -> Result<(), TransportError> {
        if !self.bind_addr.is_loopback() && !self.allow_lan {
            return Err(TransportError::BindRefused(format!(
                "non-loopback bind {} requires explicit allow_lan: true",
                self.bind_addr
            )));
        }
        if self.max_members == 0 {
            return Err(TransportError::BindRefused(
                "max_members must be at least 1".to_owned(),
            ));
        }
        validate_psk(&self.psk_or_join_code)?;
        Ok(())
    }

    /// mDNS is only ever eligible for an explicitly allowed LAN bind.
    pub fn allows_mdns(&self) -> bool {
        self.mdns_enabled && !self.bind_addr.is_loopback() && self.allow_lan
    }
}

/// Service metadata descriptor for optional mDNS discovery. The crate exposes
/// the descriptor; callers that want to publish it can hand it to a Bonjour /
/// mDNS backend. It is never created for loopback binds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MdnsAnnouncement {
    pub service_type: String,
    pub instance_name: String,
    pub port: u16,
    pub protocol_version: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnState {
    Pending,
    Member,
}

#[derive(Debug, Clone)]
enum Outbound {
    Envelope(Envelope),
    Close,
}

struct ConnEntry {
    conn_id: u64,
    out: mpsc::UnboundedSender<Outbound>,
    state: ConnState,
}

struct ServerShared {
    config: LocalRelayBindConfig,
    hub: Arc<Mutex<LocalRelayHub>>,
    connections: Mutex<HashMap<String, ConnEntry>>,
    next_conn_id: AtomicU64,
    mdns: Option<MdnsAnnouncement>,
}

impl ServerShared {
    fn reap_connections(&self) {
        let identities: Vec<String> = {
            let connections = lock_connections(&self.connections);
            connections.keys().cloned().collect()
        };
        if identities.is_empty() {
            return;
        }

        let (relay_name, views) = {
            let hub = lock_hub(&self.hub);
            let relay_name = hub.name().to_owned();
            let mut views = HashMap::with_capacity(identities.len());
            for identity in &identities {
                let member = hub.member(identity).cloned();
                let pending = hub
                    .pending()
                    .iter()
                    .any(|request| &request.identity == identity);
                views.insert(identity.clone(), (hub.is_banned(identity), member, pending));
            }
            (relay_name, views)
        };

        let mut connections = lock_connections(&self.connections);
        for identity in identities {
            let Some(state) = connections.get(&identity).map(|entry| entry.state) else {
                continue;
            };
            let Some((banned, member, pending)) = views.get(&identity).cloned() else {
                continue;
            };

            if banned {
                if let Some(entry) = connections.remove(&identity) {
                    let _ = entry.out.send(Outbound::Envelope(error_envelope(
                        &identity,
                        "banned",
                        "identity is banned from this relay",
                    )));
                    let _ = entry.out.send(Outbound::Close);
                }
                continue;
            }

            if let Some(member) = member {
                if state == ConnState::Pending {
                    if let Some(entry) = connections.get_mut(&identity) {
                        entry.state = ConnState::Member;
                        let registered = Envelope {
                            protocol_version: PROTOCOL_VERSION,
                            from: "relay".to_owned(),
                            to: Some(identity.clone()),
                            message: RelayMessage::Registered {
                                member_id: member.member_id,
                                relay_name: relay_name.clone(),
                                role: member.role,
                            },
                        };
                        let _ = entry.out.send(Outbound::Envelope(registered));
                    }
                }
                continue;
            }

            if state == ConnState::Member {
                if let Some(entry) = connections.remove(&identity) {
                    let _ = entry.out.send(Outbound::Envelope(error_envelope(
                        &identity,
                        "removed",
                        "you were removed from this relay",
                    )));
                    let _ = entry.out.send(Outbound::Close);
                }
                continue;
            }

            if state == ConnState::Pending && !pending {
                if let Some(entry) = connections.remove(&identity) {
                    let _ = entry.out.send(Outbound::Envelope(error_envelope(
                        &identity,
                        "request_denied",
                        "the relay host denied this join request",
                    )));
                    let _ = entry.out.send(Outbound::Close);
                }
            }
        }
    }

    fn cleanup_connection(&self, conn_id: u64) {
        let removed_identity = {
            let mut connections = lock_connections(&self.connections);
            let identity = connections
                .iter()
                .find(|(_, entry)| entry.conn_id == conn_id)
                .map(|(identity, _)| identity.clone());
            if let Some(identity) = &identity {
                connections.remove(identity);
            }
            identity
        };
        if let Some(identity) = removed_identity {
            let mut hub = lock_hub(&self.hub);
            if !hub.is_banned(&identity) {
                hub.kick_identity(&identity);
            }
        }
    }
}

/// Encrypted local TCP relay server.
pub struct LocalRelayServer {
    shared: Arc<ServerShared>,
    listener: TcpListener,
    local_addr: SocketAddr,
}

impl LocalRelayServer {
    /// Validate config and bind the TCP listener. Non-loopback addresses are
    /// rejected unless `allow_lan` is true; weak PSKs are always rejected.
    pub async fn bind(config: LocalRelayBindConfig) -> Result<Self, TransportError> {
        config.validate()?;
        let requested = SocketAddr::new(config.bind_addr, config.port);
        let listener = TcpListener::bind(requested).await.map_err(|error| {
            TransportError::BindRefused(format!("failed to bind {requested}: {error}"))
        })?;
        let local_addr = listener.local_addr().map_err(|error| {
            TransportError::BindRefused(format!("failed to read local address: {error}"))
        })?;

        let hub = LocalRelayHub::with_join_code(
            "nectarpilot-local",
            config.policy,
            config.max_members,
            config.psk_or_join_code.clone(),
        );
        let mdns = if config.allows_mdns() {
            Some(MdnsAnnouncement {
                service_type: MDNS_SERVICE_TYPE.to_owned(),
                instance_name: format!("NectarPilot Relay ({})", local_addr.port()),
                port: local_addr.port(),
                protocol_version: PROTOCOL_VERSION,
            })
        } else {
            None
        };

        let shared = Arc::new(ServerShared {
            config,
            hub: Arc::new(Mutex::new(hub)),
            connections: Mutex::new(HashMap::new()),
            next_conn_id: AtomicU64::new(1),
            mdns,
        });

        Ok(Self {
            shared,
            listener,
            local_addr,
        })
    }

    /// Alias for [`LocalRelayServer::bind`].
    pub async fn start(config: LocalRelayBindConfig) -> Result<Self, TransportError> {
        Self::bind(config).await
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn config(&self) -> &LocalRelayBindConfig {
        &self.shared.config
    }

    /// Shared policy hub so a host UI can approve/deny requests or ban/kick
    /// identities while the server is running.
    pub fn hub(&self) -> Arc<Mutex<LocalRelayHub>> {
        Arc::clone(&self.shared.hub)
    }

    /// Optional mDNS descriptor; always `None` for loopback binds.
    pub fn mdns_announcement(&self) -> Option<MdnsAnnouncement> {
        if self.shared.config.bind_addr.is_loopback() {
            None
        } else {
            self.shared.mdns.clone()
        }
    }

    pub async fn serve(self) -> Result<(), TransportError> {
        self.serve_with_shutdown(std::future::pending::<()>()).await
    }

    /// Alias for [`LocalRelayServer::serve`].
    pub async fn run(self) -> Result<(), TransportError> {
        self.serve().await
    }

    pub async fn serve_with_shutdown<F>(self, shutdown: F) -> Result<(), TransportError>
    where
        F: Future<Output = ()>,
    {
        let LocalRelayServer {
            shared, listener, ..
        } = self;
        tokio::pin!(shutdown);
        let mut tasks = JoinSet::new();
        let mut reaper = tokio::time::interval(Duration::from_millis(20));
        reaper.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = &mut shutdown => break,
                _ = reaper.tick() => {
                    shared.reap_connections();
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, peer)) => {
                            let shared = Arc::clone(&shared);
                            tasks.spawn(async move {
                                handle_connection(stream, peer, shared).await;
                            });
                        }
                        Err(error) => {
                            return Err(TransportError::Io(error.to_string()));
                        }
                    }
                }
                Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
            }
        }

        // Close all active connections promptly on shutdown.
        {
            let mut connections = lock_connections(&shared.connections);
            for (_, entry) in connections.drain() {
                let _ = entry.out.send(Outbound::Close);
            }
        }
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
        Ok(())
    }
}

async fn handle_connection(stream: TcpStream, _peer: SocketAddr, shared: Arc<ServerShared>) {
    let _ = stream.set_nodelay(true);
    let psk = shared.config.psk_or_join_code.clone();
    let channel = match accept_encrypted(stream, &psk).await {
        Ok(channel) => channel,
        Err(_) => return,
    };
    let (reader, writer) = channel.split();
    let conn_id = shared.next_conn_id.fetch_add(1, Ordering::SeqCst);
    let (out_tx, out_rx) = mpsc::unbounded_channel::<Outbound>();

    let mut writer_handle = tokio::spawn(run_writer(writer, out_rx));

    let reader_out = out_tx.clone();
    drop(out_tx);
    let reader_shared = Arc::clone(&shared);
    let mut reader_handle = tokio::spawn(async move {
        run_reader(reader, reader_out, conn_id, reader_shared).await;
    });

    tokio::select! {
        _ = &mut reader_handle => {
            shared.cleanup_connection(conn_id);
            // Let queued error/close frames flush before dropping the writer.
            if tokio::time::timeout(Duration::from_secs(2), &mut writer_handle).await.is_err() {
                writer_handle.abort();
            }
        }
        _ = &mut writer_handle => {
            reader_handle.abort();
            let _ = reader_handle.await;
            shared.cleanup_connection(conn_id);
        }
    }
}

async fn run_writer(
    mut writer: EncryptedFrameWriter<WriteHalf<TcpStream>>,
    mut out_rx: mpsc::UnboundedReceiver<Outbound>,
) {
    while let Some(message) = out_rx.recv().await {
        match message {
            Outbound::Envelope(envelope) => {
                let json = match serde_json::to_vec(&envelope) {
                    Ok(json) => json,
                    Err(_) => continue,
                };
                if writer.send_frame(&json).await.is_err() {
                    break;
                }
            }
            Outbound::Close => break,
        }
    }
    let _ = writer.shutdown().await;
}

async fn run_reader(
    mut reader: EncryptedFrameReader<ReadHalf<TcpStream>>,
    out_tx: mpsc::UnboundedSender<Outbound>,
    conn_id: u64,
    shared: Arc<ServerShared>,
) {
    let mut claimed_identity: Option<String> = None;

    loop {
        let frame = match reader.recv_frame().await {
            Ok(frame) => frame,
            Err(_) => break,
        };
        let envelope: Envelope = match serde_json::from_slice(&frame) {
            Ok(envelope) => envelope,
            Err(_) => {
                let _ = out_tx.send(Outbound::Envelope(error_envelope(
                    "",
                    "invalid_json",
                    "relay frame was not a valid Envelope JSON document",
                )));
                continue;
            }
        };

        match envelope.message {
            RelayMessage::Register {
                identity,
                role,
                join_code,
            } => {
                if envelope.from != identity {
                    let _ = out_tx.send(Outbound::Envelope(error_envelope(
                        &identity,
                        "identity_mismatch",
                        "register envelope sender must match identity",
                    )));
                    continue;
                }
                if let Some(claimed) = &claimed_identity {
                    if *claimed != identity {
                        let _ = out_tx.send(Outbound::Envelope(error_envelope(
                            claimed,
                            "identity_mismatch",
                            "connection is already bound to a different identity",
                        )));
                        continue;
                    }
                }
                match register_connection(&shared, conn_id, &out_tx, &identity, role, &join_code) {
                    RegistrationOutcome::Registered { reply }
                    | RegistrationOutcome::Pending { reply } => {
                        claimed_identity = Some(identity);
                        let _ = out_tx.send(Outbound::Envelope(reply));
                    }
                    RegistrationOutcome::Rejected { reply, close } => {
                        let _ = out_tx.send(Outbound::Envelope(reply));
                        if close {
                            break;
                        }
                    }
                }
            }
            _ => {
                let claimed = match &claimed_identity {
                    Some(claimed) => claimed.clone(),
                    None => {
                        let outputs = {
                            let mut hub = lock_hub(&shared.hub);
                            hub.handle(envelope)
                        };
                        dispatch_outputs(&shared, &out_tx, outputs, None);
                        continue;
                    }
                };
                if envelope.from != claimed {
                    let _ = out_tx.send(Outbound::Envelope(error_envelope(
                        &claimed,
                        "identity_mismatch",
                        "envelope sender does not match the identity bound to this connection",
                    )));
                    continue;
                }
                let banned = {
                    let hub = lock_hub(&shared.hub);
                    hub.is_banned(&claimed)
                };
                if banned {
                    let _ = out_tx.send(Outbound::Envelope(error_envelope(
                        &claimed,
                        "banned",
                        "identity is banned from this relay",
                    )));
                    break;
                }
                let outputs = {
                    let mut hub = lock_hub(&shared.hub);
                    hub.handle(envelope)
                };
                dispatch_outputs(&shared, &out_tx, outputs, Some(&claimed));
            }
        }
    }
}

enum RegistrationOutcome {
    Registered { reply: Envelope },
    Pending { reply: Envelope },
    Rejected { reply: Envelope, close: bool },
}

fn register_connection(
    shared: &Arc<ServerShared>,
    conn_id: u64,
    out: &mpsc::UnboundedSender<Outbound>,
    identity: &str,
    role: Role,
    join_code: &str,
) -> RegistrationOutcome {
    let mut hub = lock_hub(&shared.hub);
    let relay_name = hub.name().to_owned();

    if identity.trim().is_empty() || identity.len() > 64 {
        return RegistrationOutcome::Rejected {
            reply: error_envelope(
                identity,
                "invalid_identity",
                "identity must be 1..=64 characters",
            ),
            close: false,
        };
    }
    if identity.eq_ignore_ascii_case("relay") {
        return RegistrationOutcome::Rejected {
            reply: error_envelope(
                identity,
                "invalid_identity",
                "identity \"relay\" is reserved",
            ),
            close: false,
        };
    }
    if hub.is_banned(identity) {
        return RegistrationOutcome::Rejected {
            reply: error_envelope(identity, "banned", "identity is banned from this relay"),
            close: true,
        };
    }
    if !hub.join_code_matches(join_code) {
        return RegistrationOutcome::Rejected {
            reply: error_envelope(
                identity,
                "invalid_join_code",
                "join code does not match this relay",
            ),
            close: false,
        };
    }

    // Seat takeover: a new connection presenting the correct pairing code for
    // an already-seated identity replaces the old connection cleanly.
    if hub.is_member(identity) {
        if matches!(hub.policy(), JoinPolicy::TrustedOnly) && !hub.is_trusted(identity) {
            return RegistrationOutcome::Rejected {
                reply: error_envelope(
                    identity,
                    "not_trusted",
                    "this relay only admits explicitly trusted identities",
                ),
                close: false,
            };
        }
        let old_entry = {
            let mut connections = lock_connections(&shared.connections);
            let old = connections.remove(identity);
            connections.insert(
                identity.to_owned(),
                ConnEntry {
                    conn_id,
                    out: out.clone(),
                    state: ConnState::Member,
                },
            );
            old
        };
        let member = hub.seat_takeover(identity, role);
        drop(hub);
        if let Some(old) = old_entry {
            if old.conn_id != conn_id {
                let _ = old.out.send(Outbound::Envelope(error_envelope(
                    identity,
                    "seat_taken",
                    "another connection took this device's seat on the relay",
                )));
                let _ = old.out.send(Outbound::Close);
            }
        }
        return RegistrationOutcome::Registered {
            reply: Envelope {
                protocol_version: PROTOCOL_VERSION,
                from: "relay".to_owned(),
                to: Some(identity.to_owned()),
                message: RelayMessage::Registered {
                    member_id: member.member_id,
                    relay_name,
                    role: member.role,
                },
            },
        };
    }

    // Reject duplicate pending connections for the same identity so a second
    // socket cannot hijack the first socket's pending approval mapping.
    let duplicate_pending = {
        let connections = lock_connections(&shared.connections);
        matches!(
            connections.get(identity),
            Some(ConnEntry {
                conn_id: existing_id,
                state: ConnState::Pending,
                ..
            }) if *existing_id != conn_id
        )
    };
    if duplicate_pending {
        return RegistrationOutcome::Rejected {
            reply: error_envelope(
                identity,
                "already_connected",
                "identity already has a pending join request on this relay",
            ),
            close: false,
        };
    }

    let reply = hub
        .handle(register_envelope(identity, role, join_code))
        .into_iter()
        .next()
        .unwrap_or_else(|| {
            error_envelope(
                identity,
                "internal_error",
                "relay produced no response to registration",
            )
        });

    match &reply.message {
        RelayMessage::Registered { .. } => {
            let mut connections = lock_connections(&shared.connections);
            connections.insert(
                identity.to_owned(),
                ConnEntry {
                    conn_id,
                    out: out.clone(),
                    state: ConnState::Member,
                },
            );
            drop(connections);
            drop(hub);
            RegistrationOutcome::Registered { reply }
        }
        RelayMessage::PendingApproval { .. } => {
            let mut connections = lock_connections(&shared.connections);
            connections.insert(
                identity.to_owned(),
                ConnEntry {
                    conn_id,
                    out: out.clone(),
                    state: ConnState::Pending,
                },
            );
            drop(connections);
            drop(hub);
            RegistrationOutcome::Pending { reply }
        }
        RelayMessage::Error { code, .. } => {
            let close = code == "banned";
            drop(hub);
            RegistrationOutcome::Rejected { reply, close }
        }
        _ => {
            drop(hub);
            RegistrationOutcome::Registered { reply }
        }
    }
}

fn register_envelope(identity: &str, role: Role, join_code: &str) -> Envelope {
    Envelope {
        protocol_version: PROTOCOL_VERSION,
        from: identity.to_owned(),
        to: None,
        message: RelayMessage::Register {
            identity: identity.to_owned(),
            role,
            join_code: join_code.to_owned(),
        },
    }
}

fn dispatch_outputs(
    shared: &Arc<ServerShared>,
    out_tx: &mpsc::UnboundedSender<Outbound>,
    outputs: Vec<Envelope>,
    current_identity: Option<&str>,
) {
    for output in outputs {
        if output.from == "relay" {
            let _ = out_tx.send(Outbound::Envelope(output));
            continue;
        }
        let target = output.to.clone();
        let mut delivered = false;
        if let Some(target_id) = target.as_deref() {
            let connections = lock_connections(&shared.connections);
            if let Some(entry) = connections.get(target_id) {
                delivered = entry.out.send(Outbound::Envelope(output.clone())).is_ok();
            }
        }
        if !delivered {
            if let (Some(target_id), Some(current)) = (target.as_deref(), current_identity) {
                if target_id == current {
                    let _ = out_tx.send(Outbound::Envelope(output));
                }
            }
        }
    }
}

/// Encrypted local TCP relay client.
pub struct LocalRelayClient {
    channel: EncryptedFrameChannel<TcpStream>,
    peer_addr: SocketAddr,
}

impl std::fmt::Debug for LocalRelayClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalRelayClient")
            .field("peer_addr", &self.peer_addr)
            .finish()
    }
}

impl LocalRelayClient {
    /// Connect to a local relay and complete the authenticated AEAD handshake.
    pub async fn connect(addr: SocketAddr, psk_or_join_code: &str) -> Result<Self, TransportError> {
        validate_psk(psk_or_join_code)?;
        let stream = TcpStream::connect(addr)
            .await
            .map_err(|error| TransportError::Io(error.to_string()))?;
        let _ = stream.set_nodelay(true);
        let peer_addr = stream.peer_addr().unwrap_or(addr);
        let channel = connect_encrypted(stream, psk_or_join_code).await?;
        Ok(Self { channel, peer_addr })
    }

    pub fn peer_addr(&self) -> SocketAddr {
        self.peer_addr
    }

    pub async fn send(&mut self, envelope: &Envelope) -> Result<(), TransportError> {
        let json = serde_json::to_vec(envelope)
            .map_err(|error| TransportError::InvalidFrame(error.to_string()))?;
        self.channel.send_frame(&json).await
    }

    pub async fn recv(&mut self) -> Result<Envelope, TransportError> {
        let frame = self.channel.recv_frame().await?;
        serde_json::from_slice(&frame)
            .map_err(|error| TransportError::InvalidFrame(error.to_string()))
    }

    /// Send an envelope and await the next envelope from the relay.
    pub async fn send_and_recv(&mut self, envelope: &Envelope) -> Result<Envelope, TransportError> {
        self.send(envelope).await?;
        self.recv().await
    }

    /// Convenience registration helper.
    pub async fn register(
        &mut self,
        identity: &str,
        role: Role,
        join_code: &str,
    ) -> Result<Envelope, TransportError> {
        self.send_and_recv(&register_envelope(identity, role, join_code))
            .await
    }

    pub fn into_inner(self) -> EncryptedFrameChannel<TcpStream> {
        self.channel
    }
}

fn lock_hub(mutex: &Mutex<LocalRelayHub>) -> MutexGuard<'_, LocalRelayHub> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn lock_connections(
    mutex: &Mutex<HashMap<String, ConnEntry>>,
) -> MutexGuard<'_, HashMap<String, ConnEntry>> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use tokio::sync::oneshot;
    use tokio::time::timeout;

    const PSK: &str = "ABC-234";

    fn loopback_config(policy: JoinPolicy) -> LocalRelayBindConfig {
        LocalRelayBindConfig {
            port: 0,
            psk_or_join_code: PSK.to_owned(),
            policy,
            ..Default::default()
        }
    }

    struct TestServer {
        addr: SocketAddr,
        hub: Arc<Mutex<LocalRelayHub>>,
        shutdown: Option<oneshot::Sender<()>>,
        handle: Option<tokio::task::JoinHandle<()>>,
    }

    impl TestServer {
        async fn start(config: LocalRelayBindConfig) -> Self {
            let server = LocalRelayServer::bind(config).await.unwrap();
            let addr = server.local_addr();
            let hub = server.hub();
            let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
            let handle = tokio::spawn(async move {
                let _ = server
                    .serve_with_shutdown(async move {
                        let _ = shutdown_rx.await;
                    })
                    .await;
            });
            Self {
                addr,
                hub,
                shutdown: Some(shutdown_tx),
                handle: Some(handle),
            }
        }

        async fn stop(mut self) {
            if let Some(shutdown) = self.shutdown.take() {
                let _ = shutdown.send(());
            }
            if let Some(handle) = self.handle.take() {
                let _ = timeout(Duration::from_secs(2), handle).await;
            }
        }
    }

    fn envelope(from: &str, to: Option<&str>, message: RelayMessage) -> Envelope {
        Envelope {
            protocol_version: PROTOCOL_VERSION,
            from: from.to_owned(),
            to: to.map(str::to_owned),
            message,
        }
    }

    #[test]
    fn config_defaults_to_loopback_and_validates_security_invariants() {
        let default = LocalRelayBindConfig::default();
        assert!(default.bind_addr.is_loopback());
        assert_eq!(default.port, DEFAULT_LOCAL_RELAY_PORT);
        assert_eq!(default.port, 39123);
        assert!(!default.allow_lan);
        assert!(!default.mdns_enabled);
        assert!(!default.allows_mdns());
        assert!(matches!(
            default.validate(),
            Err(TransportError::WeakPsk(_))
        ));

        let lan_refused = LocalRelayBindConfig {
            bind_addr: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: 0,
            psk_or_join_code: PSK.to_owned(),
            ..Default::default()
        };
        assert!(matches!(
            lan_refused.validate(),
            Err(TransportError::BindRefused(_))
        ));

        let lan_allowed = LocalRelayBindConfig {
            allow_lan: true,
            mdns_enabled: true,
            ..lan_refused
        };
        assert!(lan_allowed.validate().is_ok());
        assert!(lan_allowed.allows_mdns());

        let weak = LocalRelayBindConfig::loopback("ab-1").with_port(0);
        assert!(matches!(weak.validate(), Err(TransportError::WeakPsk(_))));

        let loopback_mdns = LocalRelayBindConfig::loopback(PSK)
            .with_port(0)
            .with_mdns(true);
        assert!(!loopback_mdns.allows_mdns());
    }

    #[tokio::test]
    async fn non_loopback_bind_is_refused_without_allow_lan() {
        let config = LocalRelayBindConfig {
            bind_addr: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: 0,
            psk_or_join_code: PSK.to_owned(),
            ..Default::default()
        };
        let result = LocalRelayServer::bind(config).await;
        assert!(matches!(result, Err(TransportError::BindRefused(_))));
    }

    #[tokio::test]
    async fn loopback_mdns_announcement_is_never_exposed() {
        let config = loopback_config(JoinPolicy::Open).with_mdns(true);
        let server = LocalRelayServer::bind(config).await.unwrap();
        assert!(server.mdns_announcement().is_none());
        let addr = server.local_addr();
        assert!(addr.ip().is_loopback());
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let handle = tokio::spawn(async move {
            let _ = server
                .serve_with_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await;
        });
        let _ = shutdown_tx.send(());
        let _ = timeout(Duration::from_secs(2), handle).await;
    }

    #[tokio::test]
    async fn wrong_pairing_code_is_rejected_before_any_relay_traffic() {
        let server = TestServer::start(loopback_config(JoinPolicy::Open)).await;
        let result = timeout(
            Duration::from_secs(2),
            LocalRelayClient::connect(server.addr, "WRONG-999"),
        )
        .await
        .expect("client connect timed out");
        assert_eq!(result.unwrap_err(), TransportError::AuthenticationFailed);
        server.stop().await;
    }

    #[tokio::test]
    async fn encrypted_end_to_end_register_approve_redirect_and_commands() {
        let server = TestServer::start(loopback_config(JoinPolicy::Approval)).await;

        let mut main_client = LocalRelayClient::connect(server.addr, PSK).await.unwrap();
        let reply = main_client
            .register("main", Role::Main, "abc234")
            .await
            .unwrap();
        let request_id = match reply.message {
            RelayMessage::PendingApproval { request_id } => request_id,
            other => panic!("unexpected register reply: {other:?}"),
        };
        let approved = {
            let mut hub = server.hub.lock().unwrap();
            hub.approve(&request_id).unwrap()
        };
        assert!(matches!(
            approved[0].message,
            RelayMessage::Registered { .. }
        ));
        let registered = timeout(Duration::from_secs(2), main_client.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            registered.message,
            RelayMessage::Registered { .. }
        ));

        let mut alt_client = LocalRelayClient::connect(server.addr, PSK).await.unwrap();
        let reply = alt_client.register("alt1", Role::Alt, PSK).await.unwrap();
        let request_id = match reply.message {
            RelayMessage::PendingApproval { request_id } => request_id,
            other => panic!("unexpected register reply: {other:?}"),
        };
        {
            let mut hub = server.hub.lock().unwrap();
            hub.approve(&request_id).unwrap();
        }
        let alt_registered = timeout(Duration::from_secs(2), alt_client.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            alt_registered.message,
            RelayMessage::Registered { .. }
        ));
        assert_eq!(server.hub.lock().unwrap().member_count(), 2);

        // Broadcast redirect reaches the other encrypted peer.
        main_client
            .send(&envelope(
                "main",
                None,
                RelayMessage::FieldRedirect {
                    field: "clover".to_owned(),
                    reason: "booster".to_owned(),
                },
            ))
            .await
            .unwrap();
        let redirect = timeout(Duration::from_secs(2), alt_client.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(redirect.from, "main");
        assert!(matches!(
            redirect.message,
            RelayMessage::FieldRedirect { ref field, .. } if field == "clover"
        ));

        // Allowlisted targeted command is delivered.
        main_client
            .send(&envelope(
                "main",
                Some("alt1"),
                RelayMessage::Command {
                    action: "pause".to_owned(),
                },
            ))
            .await
            .unwrap();
        let command = timeout(Duration::from_secs(2), alt_client.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            command.message,
            RelayMessage::Command {
                action: "pause".to_owned()
            }
        );

        // Bad command is rejected with a typed error.
        let error = main_client
            .send_and_recv(&envelope(
                "main",
                None,
                RelayMessage::Command {
                    action: "shell".to_owned(),
                },
            ))
            .await
            .unwrap();
        assert!(matches!(
            error.message,
            RelayMessage::Error { ref code, .. } if code == "invalid_action"
        ));

        // Disconnect cleanup frees the member seat.
        drop(alt_client);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            if server.hub.lock().unwrap().member_count() == 1 {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "seat was not cleaned up"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        server.stop().await;
    }

    #[tokio::test]
    async fn seat_takeover_disconnects_duplicate_identity() {
        let server = TestServer::start(loopback_config(JoinPolicy::Open)).await;

        let mut first = LocalRelayClient::connect(server.addr, PSK).await.unwrap();
        let registered = first.register("alt1", Role::Alt, PSK).await.unwrap();
        assert!(matches!(
            registered.message,
            RelayMessage::Registered { .. }
        ));

        let mut second = LocalRelayClient::connect(server.addr, PSK).await.unwrap();
        let registered = second.register("alt1", Role::Search, PSK).await.unwrap();
        assert!(matches!(
            registered.message,
            RelayMessage::Registered { ref role, .. } if *role == Role::Search
        ));
        assert_eq!(server.hub.lock().unwrap().member_count(), 1);

        // Old connection receives a seat_taken error and is disconnected.
        let mut saw_seat_taken = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while let Ok(Ok(message)) = tokio::time::timeout_at(deadline, first.recv()).await {
            if matches!(
                message.message,
                RelayMessage::Error { ref code, .. } if code == "seat_taken"
            ) {
                saw_seat_taken = true;
            }
        }
        assert!(saw_seat_taken);

        // New connection still owns the seat for normal routing.
        let mut third = LocalRelayClient::connect(server.addr, PSK).await.unwrap();
        let registered = third.register("main", Role::Main, PSK).await.unwrap();
        assert!(matches!(
            registered.message,
            RelayMessage::Registered { .. }
        ));
        third
            .send(&envelope(
                "main",
                Some("alt1"),
                RelayMessage::Command {
                    action: "status".to_owned(),
                },
            ))
            .await
            .unwrap();
        let delivered = timeout(Duration::from_secs(2), second.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            delivered.message,
            RelayMessage::Command { ref action } if action == "status"
        ));

        server.stop().await;
    }

    #[tokio::test]
    async fn banned_identity_is_disconnected() {
        let server = TestServer::start(loopback_config(JoinPolicy::Open)).await;
        let mut client = LocalRelayClient::connect(server.addr, PSK).await.unwrap();
        let registered = client.register("alt1", Role::Alt, PSK).await.unwrap();
        assert!(matches!(
            registered.message,
            RelayMessage::Registered { .. }
        ));

        {
            let mut hub = server.hub.lock().unwrap();
            hub.ban_identity("alt1");
        }

        let mut saw_banned = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while let Ok(Ok(message)) = tokio::time::timeout_at(deadline, client.recv()).await {
            if matches!(
                message.message,
                RelayMessage::Error { ref code, .. } if code == "banned"
            ) {
                saw_banned = true;
            }
        }
        assert!(saw_banned);
        {
            let hub = server.hub.lock().unwrap();
            assert!(hub.is_banned("alt1"));
            assert_eq!(hub.member_count(), 0);
        }

        server.stop().await;
    }
}
