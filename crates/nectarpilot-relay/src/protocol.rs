//! Relay wire protocol, policy engine, and in-memory hub.
//!
//! All public items that existed in the M0 scaffold remain available and
//! backwards-compatible. Wave 2 adds typed coordination messages, hub
//! lifecycle helpers, random join-code generation, and serializable status
//! snapshots for the IPC/UI layers.

use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

pub const PROTOCOL_VERSION: u8 = 1;

/// Alphabet used for six-character join codes (no ambiguous `I`, `O`, `0`, `1`).
pub const JOIN_CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// Commands that a connected peer may ask another peer to run. Everything else
/// is rejected by the relay before any UI or macro logic sees it.
pub const ALLOWED_COMMANDS: &[&str] = &[
    "start", "pause", "resume", "stop", "status", "harvest", "profile",
];

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RelayError {
    #[error("unknown pending request: {0}")]
    UnknownRequest(String),
    #[error("relay is full")]
    Full,
    #[error("identity is banned")]
    Banned,
    #[error("pending request belongs to a banned identity")]
    BannedIdentity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RelayMode {
    #[default]
    Internal,
    Local,
    SelfHosted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinPolicy {
    Open,
    Approval,
    TrustedOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Main,
    Search,
    Fuzzy,
    Passive,
    Tad,
    Alt,
    Rotator,
    Catcher,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub protocol_version: u8,
    pub from: String,
    pub to: Option<String>,
    pub message: RelayMessage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayMessage {
    Register {
        identity: String,
        role: Role,
        join_code: String,
    },
    Registered {
        member_id: String,
        relay_name: String,
        role: Role,
    },
    PendingApproval {
        request_id: String,
    },
    SetRole {
        role: Role,
    },
    Heartbeat {
        field: Option<String>,
    },
    FieldRedirect {
        field: String,
        reason: String,
    },
    Command {
        action: String,
    },
    Ack {
        request_id: String,
    },
    Error {
        code: String,
        message: String,
    },
    // ---- Wave 2 typed coordination messages (non-breaking additions) ----
    SetRoleAck {
        role: Role,
        ok: bool,
    },
    Status {
        identity: String,
        user_label: String,
        role: Role,
        status: String,
        field: Option<String>,
        join_link: Option<String>,
    },
    Subscribe {
        topics: Vec<String>,
    },
    AltAction {
        slot: u8,
        field: String,
        use_default: bool,
    },
    Mondo {
        identity: String,
        instance: String,
    },
    TadSync {
        main_identity: String,
        boosted_field: Option<String>,
        glitter_active: bool,
    },
    VicDetect {
        identities: Vec<String>,
        field: String,
    },
    SearchedServer {
        instance: String,
        found_vic: bool,
        night: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub member_id: String,
    pub identity: String,
    pub role: Role,
    pub last_field: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingRequest {
    pub request_id: String,
    pub identity: String,
    pub role: Role,
}

/// Serializable status DTO exposed to the IPC/UI layers and relay servers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayStatusSnapshot {
    pub name: String,
    pub policy: JoinPolicy,
    pub join_code: String,
    pub max_members: usize,
    pub member_count: usize,
    pub members: Vec<Member>,
    pub pending: Vec<PendingRequest>,
    pub trusted_identities: Vec<String>,
    pub banned_identities: Vec<String>,
}

/// Normalize a user-entered join code: strip all non-alphanumeric characters
/// and uppercase the remainder (for example `"abc-def"` -> `"ABCDEF"`).
pub fn normalize_join_code(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Format a six-character normalized join code as `XXX-XXX`.
pub fn format_join_code(raw: &str) -> String {
    let normalized = normalize_join_code(raw);
    if normalized.len() == 6 {
        format!("{}-{}", &normalized[..3], &normalized[3..])
    } else {
        normalized
    }
}

/// Current UTC timestamp in RFC 3339 form (for audit/status metadata).
pub fn utc_now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Random UUID v4 string for request/session correlation identifiers.
pub fn new_correlation_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Build an error envelope from the relay to `to`.
pub fn error_envelope(to: &str, code: &str, message: &str) -> Envelope {
    Envelope {
        protocol_version: PROTOCOL_VERSION,
        from: "relay".to_owned(),
        to: Some(to.to_owned()),
        message: RelayMessage::Error {
            code: code.to_owned(),
            message: message.to_owned(),
        },
    }
}

/// In-memory local relay hub used by tests, IPC demos, and all three transport
/// modes.
#[derive(Debug, Clone)]
pub struct LocalRelayHub {
    name: String,
    policy: JoinPolicy,
    join_code: String,
    max_members: usize,
    members: BTreeMap<String, Member>,
    pending: Vec<PendingRequest>,
    trusted: BTreeSet<String>,
    banned: BTreeSet<String>,
    subscriptions: BTreeMap<String, BTreeSet<String>>,
    next_member: u32,
    next_request: u32,
    rng_state: u64,
    secure_rng: bool,
}

impl LocalRelayHub {
    /// Deterministic constructor preserved for M0 tests and demos.
    pub fn new(name: impl Into<String>, policy: JoinPolicy, max_members: usize, seed: u64) -> Self {
        let mut rng_state = if seed == 0 {
            0x9e37_79b9_7f4a_7c15
        } else {
            seed
        };
        let join_code = generate_join_code(&mut rng_state);
        Self {
            name: name.into(),
            policy,
            join_code,
            max_members: max_members.max(1),
            members: BTreeMap::new(),
            pending: Vec::new(),
            trusted: BTreeSet::new(),
            banned: BTreeSet::new(),
            subscriptions: BTreeMap::new(),
            next_member: 0,
            next_request: 0,
            rng_state,
            secure_rng: false,
        }
    }

    /// Production constructor using OS randomness for the initial join code
    /// (and every subsequent rotation).
    pub fn with_random_code(
        name: impl Into<String>,
        policy: JoinPolicy,
        max_members: usize,
    ) -> Self {
        Self {
            name: name.into(),
            policy,
            join_code: generate_random_join_code(),
            max_members: max_members.max(1),
            members: BTreeMap::new(),
            pending: Vec::new(),
            trusted: BTreeSet::new(),
            banned: BTreeSet::new(),
            subscriptions: BTreeMap::new(),
            next_member: 0,
            next_request: 0,
            rng_state: 0,
            secure_rng: true,
        }
    }

    /// Construct a hub whose join code is fixed to a caller-provided pairing
    /// code (used by the encrypted local TCP mode where one PSK doubles as the
    /// pairing/join code). Code rotation remains OS-random.
    pub fn with_join_code(
        name: impl Into<String>,
        policy: JoinPolicy,
        max_members: usize,
        join_code: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            policy,
            join_code: join_code.into(),
            max_members: max_members.max(1),
            members: BTreeMap::new(),
            pending: Vec::new(),
            trusted: BTreeSet::new(),
            banned: BTreeSet::new(),
            subscriptions: BTreeMap::new(),
            next_member: 0,
            next_request: 0,
            rng_state: 0,
            secure_rng: true,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn set_name(&mut self, name: impl Into<String>) {
        self.name = name.into();
    }

    pub fn policy(&self) -> JoinPolicy {
        self.policy
    }

    pub fn set_policy(&mut self, policy: JoinPolicy) {
        self.policy = policy;
    }

    pub fn join_code(&self) -> &str {
        &self.join_code
    }

    /// True when `candidate` matches the relay join code after normalization.
    pub fn join_code_matches(&self, candidate: &str) -> bool {
        !self.join_code.is_empty()
            && normalize_join_code(&self.join_code) == normalize_join_code(candidate)
    }

    pub fn max_members(&self) -> usize {
        self.max_members
    }

    pub fn set_max_members(&mut self, max_members: usize) {
        self.max_members = max_members.max(1);
    }

    pub fn members(&self) -> Vec<&Member> {
        self.members.values().collect()
    }

    pub fn member_count(&self) -> usize {
        self.members.len()
    }

    pub fn pending(&self) -> &[PendingRequest] {
        &self.pending
    }

    pub fn is_member(&self, identity: &str) -> bool {
        self.members.contains_key(identity)
    }

    pub fn is_banned(&self, identity: &str) -> bool {
        self.banned.contains(identity)
    }

    pub fn is_trusted(&self, identity: &str) -> bool {
        self.trusted.contains(identity)
    }

    pub fn member(&self, identity: &str) -> Option<&Member> {
        self.members.get(identity)
    }

    pub fn trust_identity(&mut self, identity: impl Into<String>) {
        self.trusted.insert(identity.into());
    }

    pub fn untrust_identity(&mut self, identity: &str) {
        self.trusted.remove(identity);
    }

    pub fn trusted_identities(&self) -> Vec<String> {
        self.trusted.iter().cloned().collect()
    }

    pub fn ban_identity(&mut self, identity: &str) {
        self.banned.insert(identity.to_owned());
        self.trusted.remove(identity);
        self.members.remove(identity);
        self.pending.retain(|request| request.identity != identity);
        self.subscriptions.remove(identity);
    }

    pub fn unban_identity(&mut self, identity: &str) {
        self.banned.remove(identity);
    }

    pub fn banned_identities(&self) -> Vec<String> {
        self.banned.iter().cloned().collect()
    }

    /// Remove a member (and any pending request/subscriptions) without banning
    /// the identity. Returns true when anything was removed.
    pub fn kick_identity(&mut self, identity: &str) -> bool {
        let removed_member = self.members.remove(identity).is_some();
        let pending_before = self.pending.len();
        self.pending.retain(|request| request.identity != identity);
        let removed_subscriptions = self.subscriptions.remove(identity).is_some();
        removed_member || self.pending.len() != pending_before || removed_subscriptions
    }

    /// Re-roll the join code (useful when rotating a shared code).
    pub fn rotate_join_code(&mut self) -> String {
        self.join_code = if self.secure_rng {
            generate_random_join_code()
        } else {
            generate_join_code(&mut self.rng_state)
        };
        self.join_code.clone()
    }

    /// Alias used by the HTTP REST API.
    pub fn regenerate_join_code(&mut self) -> String {
        self.rotate_join_code()
    }

    /// Snapshot suitable for IPC/UI status responses.
    pub fn status_snapshot(&self) -> RelayStatusSnapshot {
        RelayStatusSnapshot {
            name: self.name.clone(),
            policy: self.policy,
            join_code: self.join_code.clone(),
            max_members: self.max_members,
            member_count: self.members.len(),
            members: self.members.values().cloned().collect(),
            pending: self.pending.clone(),
            trusted_identities: self.trusted.iter().cloned().collect(),
            banned_identities: self.banned.iter().cloned().collect(),
        }
    }

    /// Process one client envelope and return zero or more replies/broadcasts.
    pub fn handle(&mut self, envelope: Envelope) -> Vec<Envelope> {
        if envelope.protocol_version != PROTOCOL_VERSION {
            return vec![error_envelope(
                &envelope.from,
                "unsupported_version",
                &format!(
                    "protocol version {} is not supported (want {PROTOCOL_VERSION})",
                    envelope.protocol_version
                ),
            )];
        }

        match envelope.message {
            RelayMessage::Register {
                identity,
                role,
                join_code,
            } => self.handle_register(&envelope.from, &identity, role, &join_code),
            message => {
                let Some(member) = self.members.get(&envelope.from).cloned() else {
                    return vec![error_envelope(
                        &envelope.from,
                        "not_registered",
                        "register before sending relay messages",
                    )];
                };

                match message {
                    RelayMessage::SetRole { role } => {
                        if let Some(stored) = self.members.get_mut(&member.identity) {
                            stored.role = role;
                        }
                        vec![Envelope {
                            protocol_version: PROTOCOL_VERSION,
                            from: "relay".to_owned(),
                            to: Some(member.identity),
                            message: RelayMessage::SetRoleAck { role, ok: true },
                        }]
                    }
                    RelayMessage::Heartbeat { field } => {
                        if let Some(field) = &field {
                            if !valid_name(field) {
                                return vec![error_envelope(
                                    &member.identity,
                                    "invalid_field",
                                    "field must be 1..=64 chars of letters, digits, '_', '-' or space",
                                )];
                            }
                        }
                        if let Some(stored) = self.members.get_mut(&member.identity) {
                            if field.is_some() {
                                stored.last_field = field;
                            }
                        }
                        vec![Envelope {
                            protocol_version: PROTOCOL_VERSION,
                            from: "relay".to_owned(),
                            to: Some(member.identity),
                            message: RelayMessage::Ack {
                                request_id: "heartbeat".to_owned(),
                            },
                        }]
                    }
                    RelayMessage::FieldRedirect { field, reason } => {
                        if !valid_name(&field) {
                            return vec![error_envelope(
                                &member.identity,
                                "invalid_field",
                                "redirect field must be 1..=64 chars of letters, digits, '_', '-' or space",
                            )];
                        }
                        if reason.trim().is_empty() || reason.len() > 120 {
                            return vec![error_envelope(
                                &member.identity,
                                "invalid_reason",
                                "redirect reason must be 1..=120 characters",
                            )];
                        }
                        self.route(
                            &member,
                            envelope.to.as_deref(),
                            RelayMessage::FieldRedirect { field, reason },
                        )
                    }
                    RelayMessage::Command { action } => {
                        if !ALLOWED_COMMANDS.contains(&action.as_str()) {
                            return vec![error_envelope(
                                &member.identity,
                                "invalid_action",
                                &format!(
                                    "command {action:?} is not allowlisted (allowed: {})",
                                    ALLOWED_COMMANDS.join(", ")
                                ),
                            )];
                        }
                        self.route(
                            &member,
                            envelope.to.as_deref(),
                            RelayMessage::Command { action },
                        )
                    }
                    RelayMessage::Status {
                        identity,
                        user_label,
                        role,
                        status,
                        field,
                        join_link,
                    } => {
                        if identity != member.identity {
                            return vec![error_envelope(
                                &member.identity,
                                "identity_mismatch",
                                "status identity must match the registered identity",
                            )];
                        }
                        if user_label.len() > 64 || user_label.chars().any(|c| c.is_control()) {
                            return vec![error_envelope(
                                &member.identity,
                                "invalid_user_label",
                                "user label must be at most 64 printable characters",
                            )];
                        }
                        if status.trim().is_empty()
                            || status.len() > 128
                            || status.chars().any(|c| c.is_control())
                        {
                            return vec![error_envelope(
                                &member.identity,
                                "invalid_status",
                                "status must be 1..=128 printable characters",
                            )];
                        }
                        if let Some(field) = &field {
                            if !valid_name(field) {
                                return vec![error_envelope(
                                    &member.identity,
                                    "invalid_field",
                                    "status field must be 1..=64 chars of letters, digits, '_', '-' or space",
                                )];
                            }
                        }
                        if let Some(link) = &join_link {
                            if link.is_empty()
                                || link.len() > 512
                                || link.chars().any(|c| c.is_control())
                            {
                                return vec![error_envelope(
                                    &member.identity,
                                    "invalid_join_link",
                                    "join link must be 1..=512 printable characters",
                                )];
                            }
                        }
                        if let Some(stored) = self.members.get_mut(&member.identity) {
                            stored.role = role;
                            if field.is_some() {
                                stored.last_field = field.clone();
                            }
                        }
                        self.route(
                            &member,
                            envelope.to.as_deref(),
                            RelayMessage::Status {
                                identity,
                                user_label,
                                role,
                                status,
                                field,
                                join_link,
                            },
                        )
                    }
                    RelayMessage::Subscribe { topics } => {
                        if topics.len() > 32 || topics.iter().any(|topic| !valid_name(topic)) {
                            return vec![error_envelope(
                                &member.identity,
                                "invalid_topics",
                                "topics must be at most 32 names of 1..=64 chars of letters, digits, '_', '-' or space",
                            )];
                        }
                        let entry = self
                            .subscriptions
                            .entry(member.identity.clone())
                            .or_default();
                        entry.clear();
                        entry.extend(topics);
                        vec![Envelope {
                            protocol_version: PROTOCOL_VERSION,
                            from: "relay".to_owned(),
                            to: Some(member.identity),
                            message: RelayMessage::Ack {
                                request_id: "subscribe".to_owned(),
                            },
                        }]
                    }
                    RelayMessage::AltAction {
                        slot,
                        field,
                        use_default,
                    } => {
                        if !valid_name(&field) {
                            return vec![error_envelope(
                                &member.identity,
                                "invalid_field",
                                "alt action field must be 1..=64 chars of letters, digits, '_', '-' or space",
                            )];
                        }
                        self.route(
                            &member,
                            envelope.to.as_deref(),
                            RelayMessage::AltAction {
                                slot,
                                field,
                                use_default,
                            },
                        )
                    }
                    RelayMessage::Mondo { identity, instance } => {
                        if !valid_identity_value(&identity) {
                            return vec![error_envelope(
                                &member.identity,
                                "invalid_identity",
                                "identity must be 1..=64 printable characters",
                            )];
                        }
                        if !valid_identity_value(&instance) {
                            return vec![error_envelope(
                                &member.identity,
                                "invalid_instance",
                                "instance must be 1..=64 printable characters",
                            )];
                        }
                        self.route(
                            &member,
                            envelope.to.as_deref(),
                            RelayMessage::Mondo { identity, instance },
                        )
                    }
                    RelayMessage::TadSync {
                        main_identity,
                        boosted_field,
                        glitter_active,
                    } => {
                        if !valid_identity_value(&main_identity) {
                            return vec![error_envelope(
                                &member.identity,
                                "invalid_identity",
                                "main identity must be 1..=64 printable characters",
                            )];
                        }
                        if let Some(field) = &boosted_field {
                            if !valid_name(field) {
                                return vec![error_envelope(
                                    &member.identity,
                                    "invalid_field",
                                    "boosted field must be 1..=64 chars of letters, digits, '_', '-' or space",
                                )];
                            }
                        }
                        self.route(
                            &member,
                            envelope.to.as_deref(),
                            RelayMessage::TadSync {
                                main_identity,
                                boosted_field,
                                glitter_active,
                            },
                        )
                    }
                    RelayMessage::VicDetect { identities, field } => {
                        if identities.len() > 32
                            || identities
                                .iter()
                                .any(|identity| !valid_identity_value(identity))
                        {
                            return vec![error_envelope(
                                &member.identity,
                                "invalid_identities",
                                "identities must be at most 32 names of 1..=64 printable characters",
                            )];
                        }
                        if !valid_name(&field) {
                            return vec![error_envelope(
                                &member.identity,
                                "invalid_field",
                                "vic detect field must be 1..=64 chars of letters, digits, '_', '-' or space",
                            )];
                        }
                        self.route(
                            &member,
                            envelope.to.as_deref(),
                            RelayMessage::VicDetect { identities, field },
                        )
                    }
                    RelayMessage::SearchedServer {
                        instance,
                        found_vic,
                        night,
                    } => {
                        if !valid_identity_value(&instance) {
                            return vec![error_envelope(
                                &member.identity,
                                "invalid_instance",
                                "instance must be 1..=64 printable characters",
                            )];
                        }
                        self.route(
                            &member,
                            envelope.to.as_deref(),
                            RelayMessage::SearchedServer {
                                instance,
                                found_vic,
                                night,
                            },
                        )
                    }
                    RelayMessage::Registered { .. }
                    | RelayMessage::PendingApproval { .. }
                    | RelayMessage::Ack { .. }
                    | RelayMessage::Error { .. }
                    | RelayMessage::SetRoleAck { .. } => vec![error_envelope(
                        &member.identity,
                        "unsupported_message",
                        "this message type is server-to-client only",
                    )],
                    RelayMessage::Register { .. } => unreachable!("handled above"),
                }
            }
        }
    }

    /// Approve a pending join request, returning the registration envelope and
    /// a small audit log of member identities for the caller/demo.
    pub fn approve(&mut self, request_id: &str) -> Result<Vec<Envelope>, RelayError> {
        let Some(position) = self
            .pending
            .iter()
            .position(|request| request.request_id == request_id)
        else {
            return Err(RelayError::UnknownRequest(request_id.to_owned()));
        };
        let request = self.pending[position].clone();
        if self.banned.contains(&request.identity) {
            return Err(RelayError::BannedIdentity);
        }
        if self.members.len() >= self.max_members {
            return Err(RelayError::Full);
        }
        self.pending.remove(position);
        let member = self.insert_member(&request.identity, request.role);
        Ok(vec![Envelope {
            protocol_version: PROTOCOL_VERSION,
            from: "relay".to_owned(),
            to: Some(member.identity.clone()),
            message: RelayMessage::Registered {
                member_id: member.member_id,
                relay_name: self.name.clone(),
                role: member.role,
            },
        }])
    }

    /// Approve a pending request and add its identity to the trusted set.
    pub fn trust_pending(&mut self, request_id: &str) -> Result<Vec<Envelope>, RelayError> {
        let Some(identity) = self
            .pending
            .iter()
            .find(|request| request.request_id == request_id)
            .map(|request| request.identity.clone())
        else {
            return Err(RelayError::UnknownRequest(request_id.to_owned()));
        };
        if self.banned.contains(&identity) {
            return Err(RelayError::BannedIdentity);
        }
        let replies = self.approve(request_id)?;
        self.trusted.insert(identity);
        Ok(replies)
    }

    /// Deny a pending join request. The pending entry is removed.
    pub fn deny(&mut self, request_id: &str) -> Result<Vec<Envelope>, RelayError> {
        let Some(position) = self
            .pending
            .iter()
            .position(|request| request.request_id == request_id)
        else {
            return Err(RelayError::UnknownRequest(request_id.to_owned()));
        };
        let request = self.pending.remove(position);
        Ok(vec![error_envelope(
            &request.identity,
            "request_denied",
            "the relay host denied this join request",
        )])
    }

    /// Replace (or insert) a member seat during a transport-level seat
    /// takeover. Not part of the public M0 surface; transports use this after
    /// verifying the joining connection presented the correct join code.
    pub(crate) fn seat_takeover(&mut self, identity: &str, role: Role) -> Member {
        self.pending.retain(|request| request.identity != identity);
        self.insert_member(identity, role)
    }

    fn handle_register(
        &mut self,
        from: &str,
        identity: &str,
        role: Role,
        join_code: &str,
    ) -> Vec<Envelope> {
        if identity.trim().is_empty() || identity.len() > 64 {
            return vec![error_envelope(
                from,
                "invalid_identity",
                "identity must be 1..=64 characters",
            )];
        }
        if identity.eq_ignore_ascii_case("relay") {
            return vec![error_envelope(
                from,
                "invalid_identity",
                "identity \"relay\" is reserved",
            )];
        }
        if self.banned.contains(identity) {
            return vec![error_envelope(
                identity,
                "banned",
                "identity is banned from this relay",
            )];
        }
        if self.members.contains_key(identity) {
            return vec![error_envelope(
                identity,
                "already_connected",
                "identity is already connected to this relay",
            )];
        }
        if self.members.len() >= self.max_members {
            return vec![error_envelope(
                identity,
                "relay_full",
                "relay has reached max_members",
            )];
        }
        if !self.join_code_matches(join_code) {
            return vec![error_envelope(
                identity,
                "invalid_join_code",
                "join code does not match this relay",
            )];
        }

        match self.policy {
            JoinPolicy::Open => {
                let member = self.insert_member(identity, role);
                vec![Envelope {
                    protocol_version: PROTOCOL_VERSION,
                    from: "relay".to_owned(),
                    to: Some(member.identity.clone()),
                    message: RelayMessage::Registered {
                        member_id: member.member_id,
                        relay_name: self.name.clone(),
                        role: member.role,
                    },
                }]
            }
            JoinPolicy::Approval => {
                if let Some(existing) = self.pending.iter().find(|r| r.identity == identity) {
                    return vec![Envelope {
                        protocol_version: PROTOCOL_VERSION,
                        from: "relay".to_owned(),
                        to: Some(identity.to_owned()),
                        message: RelayMessage::PendingApproval {
                            request_id: existing.request_id.clone(),
                        },
                    }];
                }
                self.next_request += 1;
                let request_id = format!("req-{}", self.next_request);
                self.pending.push(PendingRequest {
                    request_id: request_id.clone(),
                    identity: identity.to_owned(),
                    role,
                });
                vec![Envelope {
                    protocol_version: PROTOCOL_VERSION,
                    from: "relay".to_owned(),
                    to: Some(identity.to_owned()),
                    message: RelayMessage::PendingApproval { request_id },
                }]
            }
            JoinPolicy::TrustedOnly => {
                if !self.trusted.contains(identity) {
                    return vec![error_envelope(
                        identity,
                        "not_trusted",
                        "this relay only admits explicitly trusted identities",
                    )];
                }
                let member = self.insert_member(identity, role);
                vec![Envelope {
                    protocol_version: PROTOCOL_VERSION,
                    from: "relay".to_owned(),
                    to: Some(member.identity.clone()),
                    message: RelayMessage::Registered {
                        member_id: member.member_id,
                        relay_name: self.name.clone(),
                        role: member.role,
                    },
                }]
            }
        }
    }

    fn insert_member(&mut self, identity: &str, role: Role) -> Member {
        self.next_member += 1;
        let member = Member {
            member_id: format!("m-{}", self.next_member),
            identity: identity.to_owned(),
            role,
            last_field: None,
        };
        self.members.insert(identity.to_owned(), member.clone());
        member
    }

    fn route(&self, sender: &Member, target: Option<&str>, message: RelayMessage) -> Vec<Envelope> {
        if let Some(target) = target {
            if !self.members.contains_key(target) {
                return vec![error_envelope(
                    &sender.identity,
                    "target_not_found",
                    "target identity is not connected to this relay",
                )];
            }
            if target == sender.identity {
                return vec![error_envelope(
                    &sender.identity,
                    "invalid_target",
                    "cannot route a relay message to self",
                )];
            }
            return vec![Envelope {
                protocol_version: PROTOCOL_VERSION,
                from: sender.identity.clone(),
                to: Some(target.to_owned()),
                message,
            }];
        }

        self.members
            .values()
            .filter(|member| member.identity != sender.identity)
            .map(|member| Envelope {
                protocol_version: PROTOCOL_VERSION,
                from: sender.identity.clone(),
                to: Some(member.identity.clone()),
                message: message.clone(),
            })
            .collect()
    }
}

fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' '))
}

fn valid_identity_value(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 64 && !value.chars().any(|c| c.is_control())
}

fn generate_join_code(state: &mut u64) -> String {
    const ALPHABET: &[u8] = JOIN_CODE_ALPHABET;
    let mut chars = [b'A'; 6];
    for slot in &mut chars {
        let value = next_u64(state);
        *slot = ALPHABET[(value % ALPHABET.len() as u64) as usize];
    }
    format!(
        "{}{}{}-{}{}{}",
        chars[0] as char,
        chars[1] as char,
        chars[2] as char,
        chars[3] as char,
        chars[4] as char,
        chars[5] as char
    )
}

fn generate_random_join_code() -> String {
    const ALPHABET: &[u8] = JOIN_CODE_ALPHABET;
    let mut rng = OsRng;
    let mut bytes = [0u8; 6];
    rng.fill_bytes(&mut bytes);
    let mut chars = [b'A'; 6];
    for (slot, byte) in chars.iter_mut().zip(bytes.iter()) {
        // Alphabet length is 32 so masking the low five bits is uniform.
        *slot = ALPHABET[(*byte as usize) & (ALPHABET.len() - 1)];
    }
    format!(
        "{}{}{}-{}{}{}",
        chars[0] as char,
        chars[1] as char,
        chars[2] as char,
        chars[3] as char,
        chars[4] as char,
        chars[5] as char
    )
}

fn next_u64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    fn register(identity: &str, role: Role, join_code: &str) -> Envelope {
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

    fn message_envelope(from: &str, to: Option<&str>, message: RelayMessage) -> Envelope {
        Envelope {
            protocol_version: PROTOCOL_VERSION,
            from: from.to_owned(),
            to: to.map(str::to_owned),
            message,
        }
    }

    #[test]
    fn join_code_has_expected_shape() {
        let hub = LocalRelayHub::new("demo", JoinPolicy::Approval, 4, 42);
        let code = hub.join_code();
        assert_eq!(code.len(), 7);
        assert_eq!(code.as_bytes()[3], b'-');
        for c in code.chars().filter(|c| *c != '-') {
            assert!(c.is_ascii_uppercase() || c.is_ascii_digit());
        }
    }

    #[test]
    fn approval_flow_registers_after_host_approval() {
        let mut hub = LocalRelayHub::new("demo", JoinPolicy::Approval, 4, 42);
        let code = hub.join_code().to_owned();

        let replies = hub.handle(register("main", Role::Main, &code));
        assert!(matches!(
            replies[0].message,
            RelayMessage::PendingApproval { .. }
        ));
        assert!(hub.members().is_empty());
        assert_eq!(hub.pending().len(), 1);
        let request_id = hub.pending()[0].request_id.clone();

        let approved = hub.approve(&request_id).unwrap();
        assert!(matches!(
            approved[0].message,
            RelayMessage::Registered { .. }
        ));
        assert_eq!(hub.members().len(), 1);

        let replies = hub.handle(register("alt1", Role::Search, &code));
        let denied = match &replies[0].message {
            RelayMessage::PendingApproval { request_id } => hub.deny(request_id).unwrap(),
            other => panic!("unexpected reply: {other:?}"),
        };
        assert!(matches!(denied[0].message, RelayMessage::Error { .. }));
        assert!(hub.deny("missing").is_err());
    }

    #[test]
    fn open_relay_broadcasts_redirects_and_allowlisted_commands() {
        let mut hub = LocalRelayHub::new("open-demo", JoinPolicy::Open, 4, 7);
        let code = hub.join_code().to_owned();
        assert!(matches!(
            hub.handle(register("main", Role::Main, &code))[0].message,
            RelayMessage::Registered { .. }
        ));
        assert!(matches!(
            hub.handle(register("alt1", Role::Search, &code))[0].message,
            RelayMessage::Registered { .. }
        ));

        let redirect = Envelope {
            protocol_version: PROTOCOL_VERSION,
            from: "main".to_owned(),
            to: None,
            message: RelayMessage::FieldRedirect {
                field: "clover".to_owned(),
                reason: "booster".to_owned(),
            },
        };
        let broadcasts = hub.handle(redirect);
        assert_eq!(broadcasts.len(), 1);
        assert_eq!(broadcasts[0].to.as_deref(), Some("alt1"));
        assert!(matches!(
            broadcasts[0].message,
            RelayMessage::FieldRedirect { .. }
        ));

        let bad_command = Envelope {
            protocol_version: PROTOCOL_VERSION,
            from: "main".to_owned(),
            to: None,
            message: RelayMessage::Command {
                action: "shell".to_owned(),
            },
        };
        let rejected = hub.handle(bad_command);
        assert!(matches!(rejected[0].message, RelayMessage::Error { .. }));

        let good_command = Envelope {
            protocol_version: PROTOCOL_VERSION,
            from: "main".to_owned(),
            to: Some("alt1".to_owned()),
            message: RelayMessage::Command {
                action: "pause".to_owned(),
            },
        };
        let delivered = hub.handle(good_command);
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].to.as_deref(), Some("alt1"));
    }

    #[test]
    fn trusted_only_and_ban_and_capacity() {
        let mut hub = LocalRelayHub::new("trusted", JoinPolicy::TrustedOnly, 1, 99);
        let code = hub.join_code().to_owned();

        let bad_code = hub.handle(register("trusted", Role::Main, "AAA-AAA"));
        assert!(matches!(
            bad_code[0].message,
            RelayMessage::Error { ref code, .. } if code == "invalid_join_code"
        ));
        let untrusted = hub.handle(register("trusted", Role::Main, &code));
        assert!(matches!(
            untrusted[0].message,
            RelayMessage::Error { ref code, .. } if code == "not_trusted"
        ));

        hub.trust_identity("trusted");
        let ok = hub.handle(register("trusted", Role::Main, &code));
        assert!(matches!(ok[0].message, RelayMessage::Registered { .. }));

        hub.ban_identity("trusted");
        assert!(hub.members().is_empty());
        let banned = hub.handle(register("trusted", Role::Main, &code));
        assert!(matches!(
            banned[0].message,
            RelayMessage::Error { ref code, .. } if code == "banned"
        ));

        hub.set_policy(JoinPolicy::Open);
        let _ = hub.handle(register("a", Role::Alt, &code));
        let full = hub.handle(register("b", Role::Alt, &code));
        assert!(matches!(
            full[0].message,
            RelayMessage::Error { ref code, .. } if code == "relay_full"
        ));
    }

    #[test]
    fn rejects_old_protocol_and_unregistered_sender() {
        let mut hub = LocalRelayHub::new("demo", JoinPolicy::Open, 2, 1);
        let mut envelope = register("x", Role::Alt, hub.join_code());
        envelope.protocol_version = 0;
        let reply = hub.handle(envelope);
        assert!(matches!(
            reply[0].message,
            RelayMessage::Error { ref code, .. } if code == "unsupported_version"
        ));

        let unknown = hub.handle(Envelope {
            protocol_version: PROTOCOL_VERSION,
            from: "ghost".to_owned(),
            to: None,
            message: RelayMessage::Heartbeat { field: None },
        });
        assert!(matches!(
            unknown[0].message,
            RelayMessage::Error { ref code, .. } if code == "not_registered"
        ));
    }

    #[test]
    fn join_code_normalization_and_random_generation() {
        assert_eq!(normalize_join_code(" abc-def "), "ABCDEF");
        assert_eq!(normalize_join_code("ab_cd!ef"), "ABCDEF");
        assert_eq!(format_join_code("abcdef"), "ABC-DEF");
        assert_eq!(format_join_code("ABC-DEF"), "ABC-DEF");

        let hub = LocalRelayHub::with_random_code("random", JoinPolicy::Approval, 4);
        let code = hub.join_code();
        assert_eq!(code.len(), 7);
        assert!(code
            .chars()
            .filter(|c| *c != '-')
            .all(|c| { JOIN_CODE_ALPHABET.contains(&(c as u8)) }));
        assert!(hub.join_code_matches(&code.to_lowercase()));
        assert!(hub.join_code_matches(&normalize_join_code(code)));
        assert!(!hub.join_code_matches("ZZZ-ZZZ"));
    }

    #[test]
    fn hub_lifecycle_helpers_and_snapshot() {
        let mut hub = LocalRelayHub::new("helpers", JoinPolicy::Approval, 2, 123);
        let code = hub.join_code().to_owned();

        let replies = hub.handle(register("alt1", Role::Alt, &code));
        let request_id = match &replies[0].message {
            RelayMessage::PendingApproval { request_id } => request_id.clone(),
            other => panic!("unexpected reply: {other:?}"),
        };
        let approved = hub.trust_pending(&request_id).unwrap();
        assert!(matches!(
            approved[0].message,
            RelayMessage::Registered { .. }
        ));
        assert_eq!(hub.member_count(), 1);
        assert_eq!(hub.trusted_identities(), vec!["alt1".to_owned()]);

        hub.untrust_identity("alt1");
        assert!(hub.trusted_identities().is_empty());

        hub.ban_identity("alt1");
        assert_eq!(hub.banned_identities(), vec!["alt1".to_owned()]);
        assert_eq!(hub.member_count(), 0);
        hub.unban_identity("alt1");
        assert!(hub.banned_identities().is_empty());

        let replies = hub.handle(register("alt2", Role::Search, &code));
        let request_id = match &replies[0].message {
            RelayMessage::PendingApproval { request_id } => request_id.clone(),
            other => panic!("unexpected reply: {other:?}"),
        };
        let _ = hub.approve(&request_id).unwrap();
        assert_eq!(hub.member_count(), 1);
        assert!(hub.kick_identity("alt2"));
        assert_eq!(hub.member_count(), 0);
        assert!(!hub.kick_identity("alt2"));

        hub.trust_identity("trusted-a");
        hub.ban_identity("banned-b");
        let snapshot = hub.status_snapshot();
        assert_eq!(snapshot.name, "helpers");
        assert_eq!(snapshot.member_count, 0);
        assert_eq!(snapshot.trusted_identities, vec!["trusted-a".to_owned()]);
        assert_eq!(snapshot.banned_identities, vec!["banned-b".to_owned()]);
        let json = serde_json::to_string(&snapshot).unwrap();
        let decoded: RelayStatusSnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, snapshot);
    }

    #[test]
    fn coordination_messages_roundtrip_json() {
        let messages = vec![
            RelayMessage::SetRoleAck {
                role: Role::Alt,
                ok: true,
            },
            RelayMessage::Status {
                identity: "alt1".to_owned(),
                user_label: "Alt One".to_owned(),
                role: Role::Alt,
                status: "gathering".to_owned(),
                field: Some("clover".to_owned()),
                join_link: Some("roblox://placeId=123".to_owned()),
            },
            RelayMessage::Subscribe {
                topics: vec!["status".to_owned(), "vic_detect".to_owned()],
            },
            RelayMessage::AltAction {
                slot: 2,
                field: "cactus".to_owned(),
                use_default: true,
            },
            RelayMessage::Mondo {
                identity: "main".to_owned(),
                instance: "mondo-1".to_owned(),
            },
            RelayMessage::TadSync {
                main_identity: "main".to_owned(),
                boosted_field: Some("dandelion".to_owned()),
                glitter_active: true,
            },
            RelayMessage::VicDetect {
                identities: vec!["alt1".to_owned(), "alt2".to_owned()],
                field: "clover".to_owned(),
            },
            RelayMessage::SearchedServer {
                instance: "server-1".to_owned(),
                found_vic: true,
                night: true,
            },
        ];
        for message in messages {
            let json = serde_json::to_string(&message).unwrap();
            let decoded: RelayMessage = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, message);
        }
    }

    #[test]
    fn coordination_messages_route_through_hub() {
        let mut hub = LocalRelayHub::new("coord", JoinPolicy::Open, 4, 5);
        let code = hub.join_code().to_owned();
        let _ = hub.handle(register("main", Role::Main, &code));
        let _ = hub.handle(register("alt1", Role::Alt, &code));

        // SetRole returns the typed acknowledgement.
        let set_role = hub.handle(message_envelope(
            "alt1",
            None,
            RelayMessage::SetRole { role: Role::Search },
        ));
        assert_eq!(
            set_role[0].message,
            RelayMessage::SetRoleAck {
                role: Role::Search,
                ok: true
            }
        );
        assert_eq!(hub.member("alt1").unwrap().role, Role::Search);

        // Subscribe is a hub-local control message acknowledged with Ack.
        let subscribed = hub.handle(message_envelope(
            "alt1",
            None,
            RelayMessage::Subscribe {
                topics: vec!["field".to_owned()],
            },
        ));
        assert!(matches!(
            subscribed[0].message,
            RelayMessage::Ack { ref request_id } if request_id == "subscribe"
        ));

        let status = RelayMessage::Status {
            identity: "alt1".to_owned(),
            user_label: "Alt".to_owned(),
            role: Role::Search,
            status: "redirecting".to_owned(),
            field: Some("clover".to_owned()),
            join_link: None,
        };
        let broadcast = hub.handle(message_envelope("alt1", None, status.clone()));
        assert_eq!(broadcast.len(), 1);
        assert_eq!(broadcast[0].to.as_deref(), Some("main"));
        assert_eq!(broadcast[0].message, status);
        assert_eq!(
            hub.member("alt1").unwrap().last_field.as_deref(),
            Some("clover")
        );

        let routed = [
            RelayMessage::AltAction {
                slot: 1,
                field: "blue".to_owned(),
                use_default: false,
            },
            RelayMessage::Mondo {
                identity: "main".to_owned(),
                instance: "i-1".to_owned(),
            },
            RelayMessage::TadSync {
                main_identity: "main".to_owned(),
                boosted_field: None,
                glitter_active: false,
            },
            RelayMessage::VicDetect {
                identities: vec!["alt1".to_owned()],
                field: "cactus".to_owned(),
            },
            RelayMessage::SearchedServer {
                instance: "i-2".to_owned(),
                found_vic: false,
                night: false,
            },
        ];
        for message in routed {
            let out = hub.handle(message_envelope("main", Some("alt1"), message.clone()));
            assert_eq!(out.len(), 1);
            assert_eq!(out[0].to.as_deref(), Some("alt1"));
            assert_eq!(out[0].message, message);
        }

        // Validation failures still reject bad payloads.
        let bad_field = hub.handle(message_envelope(
            "main",
            None,
            RelayMessage::AltAction {
                slot: 0,
                field: "bad/field".to_owned(),
                use_default: false,
            },
        ));
        assert!(matches!(
            bad_field[0].message,
            RelayMessage::Error { ref code, .. } if code == "invalid_field"
        ));

        // Server-to-client typed acknowledgement cannot be sent by clients.
        let spoof = hub.handle(message_envelope(
            "main",
            None,
            RelayMessage::SetRoleAck {
                role: Role::Main,
                ok: true,
            },
        ));
        assert!(matches!(
            spoof[0].message,
            RelayMessage::Error { ref code, .. } if code == "unsupported_message"
        ));
    }
}
