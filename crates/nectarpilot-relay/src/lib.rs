//! NectarPilot relay protocol, policy engine, and three transport modes.
//!
//! * [`LocalRelayHub`] — shared in-memory policy and coordination engine
//!   (preserved M0 surface plus Wave 2 coordination messages/helpers).
//! * [`InternalRelay`] — zero-network single-user in-process bus.
//! * [`LocalRelayServer`] / [`LocalRelayClient`] — loopback-by-default TCP
//!   transport with mandatory ChaCha20-Poly1305 AEAD framing (HKDF-SHA256 keys,
//!   authenticated nonce handshake, anti-replay sequence numbers).
//! * [`SelfHostedRelayServer`] / [`SelfHostedRelayClient`] — embeddable
//!   Axum HTTP/WebSocket relay (REST endpoints plus `/ws/relay`) with no vendor
//!   cloud dependency.
//!
//! All network listeners default to loopback `127.0.0.1`; non-loopback binds
//! are refused unless `allow_lan: true` is set explicitly.

pub mod crypto;
pub mod internal;
pub mod local_tcp;
pub mod protocol;
pub mod self_hosted;

pub use crypto::{
    accept_encrypted, client_handshake, connect_encrypted, constant_time_eq, server_handshake,
    validate_psk, EncryptedFrameChannel, EncryptedFrameReader, EncryptedFrameWriter, SessionKeys,
    TransportError, AEAD_TAG_LEN, CONFIRM_TAG_LEN, FRAME_VERSION, HANDSHAKE_NONCE_LEN, KEY_DOMAIN,
    MAX_FRAME_SIZE, MAX_WIRE_FRAME_SIZE, MIN_PSK_ALPHANUMERIC, WIRE_HEADER_LEN,
};
pub use internal::InternalRelay;
pub use local_tcp::{
    LocalRelayBindConfig, LocalRelayClient, LocalRelayServer, MdnsAnnouncement,
    DEFAULT_LOCAL_BIND_ADDR, DEFAULT_LOCAL_RELAY_PORT, LOCAL_RELAY_DEFAULT_ADDR, MDNS_SERVICE_TYPE,
};
pub use protocol::*;
pub use self_hosted::{
    generate_host_token, validate_ws_url, BanMemberRequest, JoinRequest, RelayBanResponse,
    RelayDeleteResponse, RelayJoinResponse, RelayMeResponse, RelayRegenerateCodeResponse,
    RelayRequestsResponse, RelayResolveResponse, ResolveJoinRequest, SelfHostedAdminClient,
    SelfHostedRelayClient, SelfHostedRelayConfig, SelfHostedRelayServer, UpdateRelayRequest,
    DEFAULT_SELF_HOSTED_BIND_ADDR, DEFAULT_SELF_HOSTED_PORT, WS_RELAY_PATH,
};
