//! Authenticated encryption for the local TCP relay transport (SEC-07).
//!
//! Frames are protected with ChaCha20-Poly1305 AEAD using directional keys
//! derived through HKDF-SHA256 from a pairing code / PSK and two random
//! 32-byte nonces. Every frame carries a strictly monotonic 64-bit sequence
//! number which is bound into both the AEAD nonce and the authenticated header
//! (AAD), so replayed, reordered, or tampered frames are rejected immediately.

use crate::protocol::PROTOCOL_VERSION;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::fmt;
use std::io::ErrorKind;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Maximum plaintext size for one encrypted frame (256 KiB).
pub const MAX_FRAME_SIZE: usize = 256 * 1024;
/// Poly1305 authentication tag length.
pub const AEAD_TAG_LEN: usize = 16;
/// Wire header: version (1) + sequence (8) + ciphertext length (4).
pub const WIRE_HEADER_LEN: usize = 1 + 8 + 4;
/// Maximum on-wire ciphertext length (plaintext cap + tag).
pub const MAX_WIRE_FRAME_SIZE: usize = MAX_FRAME_SIZE + AEAD_TAG_LEN;
/// HKDF domain separator required by the architecture contract.
pub const KEY_DOMAIN: &[u8] = b"nectarpilot-relay-v1";
/// Random nonce length exchanged during the handshake.
pub const HANDSHAKE_NONCE_LEN: usize = 32;
/// HMAC-SHA256 key-confirmation tag length.
pub const CONFIRM_TAG_LEN: usize = 32;
/// Frame format version byte (mirrors the relay protocol version).
pub const FRAME_VERSION: u8 = PROTOCOL_VERSION;
/// Minimum number of alphanumeric characters required in a pairing code/PSK.
pub const MIN_PSK_ALPHANUMERIC: usize = 6;

const DIR_C2S_PREFIX: [u8; 4] = [0, 0, 0, 1];
const DIR_S2C_PREFIX: [u8; 4] = [0, 0, 0, 2];
const SERVER_CONFIRM_LABEL: &[u8] = b"nectarpilot-relay-v1:server-confirm";
const CLIENT_CONFIRM_LABEL: &[u8] = b"nectarpilot-relay-v1:client-confirm";

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TransportError {
    #[error("authentication failed: invalid pairing code or PSK")]
    AuthenticationFailed,
    #[error("weak pairing code/PSK: {0}")]
    WeakPsk(String),
    #[error("refusing bind address: {0}")]
    BindRefused(String),
    #[error("handshake failed: {0}")]
    Handshake(String),
    #[error("frame exceeds maximum size ({size} > {limit} bytes)")]
    FrameTooLarge { size: usize, limit: usize },
    #[error("frame authentication failed")]
    AuthFailed,
    #[error("replayed or out-of-order frame: got sequence {got}, expected {expected}")]
    Replay { expected: u64, got: u64 },
    #[error("unexpected end of stream")]
    UnexpectedEof,
    #[error("i/o error: {0}")]
    Io(String),
    #[error("invalid frame: {0}")]
    InvalidFrame(String),
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("refusing insecure non-loopback ws:// URL: {0}")]
    InsecureUrl(String),
    #[error("connection closed")]
    Closed,
}

/// Validate that a pairing code/PSK is strong enough to resist trivial
/// guessing: at least six alphanumeric characters and no absurdly long input.
pub fn validate_psk(psk: &str) -> Result<(), TransportError> {
    let alphanumeric = psk.chars().filter(|c| c.is_ascii_alphanumeric()).count();
    if alphanumeric < MIN_PSK_ALPHANUMERIC {
        return Err(TransportError::WeakPsk(format!(
            "pairing code/PSK must contain at least {MIN_PSK_ALPHANUMERIC} alphanumeric characters"
        )));
    }
    if psk.len() > 512 {
        return Err(TransportError::WeakPsk(
            "pairing code/PSK must be at most 512 bytes".to_owned(),
        ));
    }
    Ok(())
}

/// Directional ChaCha20-Poly1305 keys derived for one connection.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionKeys {
    pub c2s_key: [u8; 32],
    pub s2c_key: [u8; 32],
}

impl fmt::Debug for SessionKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionKeys")
            .field("c2s_key", &"[REDACTED]")
            .field("s2c_key", &"[REDACTED]")
            .finish()
    }
}

impl SessionKeys {
    /// Derive directional keys from `(pairing_code_or_psk, client_nonce,
    /// server_nonce)` using HKDF-SHA256 with domain separator
    /// `b"nectarpilot-relay-v1"`.
    pub fn derive(
        pairing_code_or_psk: &[u8],
        client_nonce: &[u8; HANDSHAKE_NONCE_LEN],
        server_nonce: &[u8; HANDSHAKE_NONCE_LEN],
    ) -> Self {
        let mut salt = [0u8; HANDSHAKE_NONCE_LEN * 2];
        salt[..HANDSHAKE_NONCE_LEN].copy_from_slice(client_nonce);
        salt[HANDSHAKE_NONCE_LEN..].copy_from_slice(server_nonce);
        let hkdf = Hkdf::<Sha256>::new(Some(&salt), pairing_code_or_psk);

        let mut c2s_info = Vec::with_capacity(KEY_DOMAIN.len() + 5 + 64);
        c2s_info.extend_from_slice(KEY_DOMAIN);
        c2s_info.extend_from_slice(b":c2s:");
        c2s_info.extend_from_slice(client_nonce);
        c2s_info.extend_from_slice(server_nonce);

        let mut s2c_info = Vec::with_capacity(KEY_DOMAIN.len() + 5 + 64);
        s2c_info.extend_from_slice(KEY_DOMAIN);
        s2c_info.extend_from_slice(b":s2c:");
        s2c_info.extend_from_slice(client_nonce);
        s2c_info.extend_from_slice(server_nonce);

        let mut c2s_key = [0u8; 32];
        let mut s2c_key = [0u8; 32];
        hkdf.expand(&c2s_info, &mut c2s_key)
            .expect("32 bytes is a valid HKDF-SHA256 output length");
        hkdf.expand(&s2c_info, &mut s2c_key)
            .expect("32 bytes is a valid HKDF-SHA256 output length");

        Self { c2s_key, s2c_key }
    }

    pub fn from_pairing_code(
        pairing_code: &str,
        client_nonce: &[u8; HANDSHAKE_NONCE_LEN],
        server_nonce: &[u8; HANDSHAKE_NONCE_LEN],
    ) -> Self {
        Self::derive(pairing_code.as_bytes(), client_nonce, server_nonce)
    }

    pub fn c2s_key(&self) -> &[u8; 32] {
        &self.c2s_key
    }

    pub fn s2c_key(&self) -> &[u8; 32] {
        &self.s2c_key
    }
}

/// Constant-time byte comparison for authentication tags and tokens.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK_LEN: usize = 64;
    let mut key_block = [0u8; BLOCK_LEN];
    if key.len() > BLOCK_LEN {
        let digest = Sha256::digest(key);
        key_block[..32].copy_from_slice(&digest);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; BLOCK_LEN];
    let mut opad = [0x5cu8; BLOCK_LEN];
    for index in 0..BLOCK_LEN {
        ipad[index] ^= key_block[index];
        opad[index] ^= key_block[index];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let outer_hash = outer.finalize();

    let mut output = [0u8; 32];
    output.copy_from_slice(&outer_hash);
    output
}

fn confirmation_tag(key: &[u8; 32], role_label: &[u8], transcript: &[u8]) -> [u8; 32] {
    let mut data = Vec::with_capacity(role_label.len() + transcript.len());
    data.extend_from_slice(role_label);
    data.extend_from_slice(transcript);
    hmac_sha256(key, &data)
}

fn random_nonce() -> [u8; HANDSHAKE_NONCE_LEN] {
    let mut nonce = [0u8; HANDSHAKE_NONCE_LEN];
    let mut rng = OsRng;
    rng.fill_bytes(&mut nonce);
    nonce
}

fn handshake_transcript(
    client_nonce: &[u8; HANDSHAKE_NONCE_LEN],
    server_nonce: &[u8; HANDSHAKE_NONCE_LEN],
) -> [u8; 1 + HANDSHAKE_NONCE_LEN * 2] {
    let mut transcript = [0u8; 1 + HANDSHAKE_NONCE_LEN * 2];
    transcript[0] = PROTOCOL_VERSION;
    transcript[1..1 + HANDSHAKE_NONCE_LEN].copy_from_slice(client_nonce);
    transcript[1 + HANDSHAKE_NONCE_LEN..].copy_from_slice(server_nonce);
    transcript
}

fn map_io_error(error: std::io::Error) -> TransportError {
    if error.kind() == ErrorKind::UnexpectedEof {
        TransportError::UnexpectedEof
    } else {
        TransportError::Io(error.to_string())
    }
}

async fn read_exact_or_eof<R: AsyncRead + Unpin>(
    reader: &mut R,
    buffer: &mut [u8],
) -> Result<(), TransportError> {
    reader
        .read_exact(buffer)
        .await
        .map(|_| ())
        .map_err(map_io_error)
}

/// Server side of the authenticated nonce-exchange handshake.
///
/// Wire flow:
/// 1. client -> server: `[version:1][client_nonce:32]`
/// 2. server -> client: `[version:1][server_nonce:32][server_tag:32]`
/// 3. client -> server: `[client_tag:32]`
///
/// Both tags are HMAC-SHA256 values keyed by distinct HKDF-derived directional
/// keys, proving both sides know the pairing code without ever transmitting it.
pub async fn server_handshake<S>(
    mut stream: S,
    pairing_code: &str,
) -> Result<(S, SessionKeys), TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    validate_psk(pairing_code)?;

    let mut client_hello = [0u8; 1 + HANDSHAKE_NONCE_LEN];
    read_exact_or_eof(&mut stream, &mut client_hello).await?;
    if client_hello[0] != PROTOCOL_VERSION {
        return Err(TransportError::Handshake(format!(
            "unsupported protocol version {} (want {PROTOCOL_VERSION})",
            client_hello[0]
        )));
    }
    let mut client_nonce = [0u8; HANDSHAKE_NONCE_LEN];
    client_nonce.copy_from_slice(&client_hello[1..]);

    let server_nonce = random_nonce();
    let keys = SessionKeys::from_pairing_code(pairing_code, &client_nonce, &server_nonce);
    let transcript = handshake_transcript(&client_nonce, &server_nonce);
    let server_tag = confirmation_tag(&keys.s2c_key, SERVER_CONFIRM_LABEL, &transcript);

    let mut server_hello = [0u8; 1 + HANDSHAKE_NONCE_LEN + CONFIRM_TAG_LEN];
    server_hello[0] = PROTOCOL_VERSION;
    server_hello[1..1 + HANDSHAKE_NONCE_LEN].copy_from_slice(&server_nonce);
    server_hello[1 + HANDSHAKE_NONCE_LEN..].copy_from_slice(&server_tag);
    stream
        .write_all(&server_hello)
        .await
        .map_err(map_io_error)?;
    stream.flush().await.map_err(map_io_error)?;

    let mut client_tag = [0u8; CONFIRM_TAG_LEN];
    read_exact_or_eof(&mut stream, &mut client_tag).await?;
    let expected_client_tag = confirmation_tag(&keys.c2s_key, CLIENT_CONFIRM_LABEL, &transcript);
    if !constant_time_eq(&client_tag, &expected_client_tag) {
        return Err(TransportError::AuthenticationFailed);
    }

    Ok((stream, keys))
}

/// Client side of the authenticated nonce-exchange handshake.
pub async fn client_handshake<S>(
    mut stream: S,
    pairing_code: &str,
) -> Result<(S, SessionKeys), TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    validate_psk(pairing_code)?;

    let client_nonce = random_nonce();
    let mut client_hello = [0u8; 1 + HANDSHAKE_NONCE_LEN];
    client_hello[0] = PROTOCOL_VERSION;
    client_hello[1..].copy_from_slice(&client_nonce);
    stream
        .write_all(&client_hello)
        .await
        .map_err(map_io_error)?;
    stream.flush().await.map_err(map_io_error)?;

    let mut server_hello = [0u8; 1 + HANDSHAKE_NONCE_LEN + CONFIRM_TAG_LEN];
    read_exact_or_eof(&mut stream, &mut server_hello).await?;
    if server_hello[0] != PROTOCOL_VERSION {
        return Err(TransportError::Handshake(format!(
            "unsupported protocol version {} (want {PROTOCOL_VERSION})",
            server_hello[0]
        )));
    }
    let mut server_nonce = [0u8; HANDSHAKE_NONCE_LEN];
    server_nonce.copy_from_slice(&server_hello[1..1 + HANDSHAKE_NONCE_LEN]);
    let mut server_tag = [0u8; CONFIRM_TAG_LEN];
    server_tag.copy_from_slice(&server_hello[1 + HANDSHAKE_NONCE_LEN..]);

    let keys = SessionKeys::from_pairing_code(pairing_code, &client_nonce, &server_nonce);
    let transcript = handshake_transcript(&client_nonce, &server_nonce);
    let expected_server_tag = confirmation_tag(&keys.s2c_key, SERVER_CONFIRM_LABEL, &transcript);
    if !constant_time_eq(&server_tag, &expected_server_tag) {
        return Err(TransportError::AuthenticationFailed);
    }

    let client_tag = confirmation_tag(&keys.c2s_key, CLIENT_CONFIRM_LABEL, &transcript);
    stream.write_all(&client_tag).await.map_err(map_io_error)?;
    stream.flush().await.map_err(map_io_error)?;

    Ok((stream, keys))
}

fn make_nonce(prefix: [u8; 4], sequence: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..4].copy_from_slice(&prefix);
    nonce[4..].copy_from_slice(&sequence.to_be_bytes());
    nonce
}

fn build_header(
    sequence: u64,
    ciphertext_len: usize,
) -> Result<[u8; WIRE_HEADER_LEN], TransportError> {
    let ciphertext_len_u32 =
        u32::try_from(ciphertext_len).map_err(|_| TransportError::FrameTooLarge {
            size: ciphertext_len,
            limit: MAX_WIRE_FRAME_SIZE,
        })?;
    let mut header = [0u8; WIRE_HEADER_LEN];
    header[0] = FRAME_VERSION;
    header[1..9].copy_from_slice(&sequence.to_be_bytes());
    header[9..13].copy_from_slice(&ciphertext_len_u32.to_be_bytes());
    Ok(header)
}

async fn write_encrypted_frame<W>(
    stream: &mut W,
    key: &[u8; 32],
    direction_prefix: [u8; 4],
    sequence: &mut u64,
    plaintext: &[u8],
) -> Result<(), TransportError>
where
    W: AsyncWrite + Unpin,
{
    if plaintext.len() > MAX_FRAME_SIZE {
        return Err(TransportError::FrameTooLarge {
            size: plaintext.len(),
            limit: MAX_FRAME_SIZE,
        });
    }
    let current_sequence = *sequence;
    let next_sequence = current_sequence
        .checked_add(1)
        .ok_or_else(|| TransportError::InvalidFrame("send sequence exhausted".to_owned()))?;
    let header = build_header(current_sequence, plaintext.len() + AEAD_TAG_LEN)?;
    let nonce = make_nonce(direction_prefix, current_sequence);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &header,
            },
        )
        .map_err(|_| TransportError::AuthFailed)?;

    let mut frame = Vec::with_capacity(WIRE_HEADER_LEN + ciphertext.len());
    frame.extend_from_slice(&header);
    frame.extend_from_slice(&ciphertext);
    stream.write_all(&frame).await.map_err(map_io_error)?;
    stream.flush().await.map_err(map_io_error)?;
    *sequence = next_sequence;
    Ok(())
}

async fn read_encrypted_frame<R>(
    stream: &mut R,
    key: &[u8; 32],
    direction_prefix: [u8; 4],
    sequence: &mut u64,
) -> Result<Vec<u8>, TransportError>
where
    R: AsyncRead + Unpin,
{
    let mut header = [0u8; WIRE_HEADER_LEN];
    read_exact_or_eof(stream, &mut header).await?;
    if header[0] != FRAME_VERSION {
        return Err(TransportError::InvalidFrame(format!(
            "unsupported frame version {} (want {FRAME_VERSION})",
            header[0]
        )));
    }
    let mut sequence_bytes = [0u8; 8];
    sequence_bytes.copy_from_slice(&header[1..9]);
    let received_sequence = u64::from_be_bytes(sequence_bytes);
    let expected_sequence = *sequence;
    if received_sequence != expected_sequence {
        return Err(TransportError::Replay {
            expected: expected_sequence,
            got: received_sequence,
        });
    }
    let mut length_bytes = [0u8; 4];
    length_bytes.copy_from_slice(&header[9..13]);
    let ciphertext_len = u32::from_be_bytes(length_bytes) as usize;
    if ciphertext_len < AEAD_TAG_LEN {
        return Err(TransportError::InvalidFrame(format!(
            "encrypted frame length {ciphertext_len} is shorter than the {AEAD_TAG_LEN}-byte tag"
        )));
    }
    if ciphertext_len > MAX_WIRE_FRAME_SIZE {
        return Err(TransportError::FrameTooLarge {
            size: ciphertext_len,
            limit: MAX_WIRE_FRAME_SIZE,
        });
    }
    let next_sequence = expected_sequence
        .checked_add(1)
        .ok_or_else(|| TransportError::InvalidFrame("receive sequence exhausted".to_owned()))?;

    let mut ciphertext = vec![0u8; ciphertext_len];
    read_exact_or_eof(stream, &mut ciphertext).await?;
    let nonce = make_nonce(direction_prefix, received_sequence);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let plaintext = cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &ciphertext,
                aad: &header,
            },
        )
        .map_err(|_| TransportError::AuthFailed)?;
    *sequence = next_sequence;
    Ok(plaintext)
}

/// Length-prefixed, ChaCha20-Poly1305 encrypted frame channel.
pub struct EncryptedFrameChannel<S> {
    stream: S,
    send_key: [u8; 32],
    recv_key: [u8; 32],
    send_prefix: [u8; 4],
    recv_prefix: [u8; 4],
    send_sequence: u64,
    recv_sequence: u64,
}

impl<S> EncryptedFrameChannel<S> {
    /// Wrap a stream with directional keys. `is_server` selects which
    /// direction uses the server->client key.
    pub fn new(stream: S, keys: SessionKeys, is_server: bool) -> Self {
        let (send_key, recv_key, send_prefix, recv_prefix) = if is_server {
            (keys.s2c_key, keys.c2s_key, DIR_S2C_PREFIX, DIR_C2S_PREFIX)
        } else {
            (keys.c2s_key, keys.s2c_key, DIR_C2S_PREFIX, DIR_S2C_PREFIX)
        };
        Self {
            stream,
            send_key,
            recv_key,
            send_prefix,
            recv_prefix,
            send_sequence: 0,
            recv_sequence: 0,
        }
    }

    pub fn into_inner(self) -> S {
        self.stream
    }

    pub fn send_sequence(&self) -> u64 {
        self.send_sequence
    }

    pub fn recv_sequence(&self) -> u64 {
        self.recv_sequence
    }
}

impl<S> EncryptedFrameChannel<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    pub async fn send_frame(&mut self, plaintext: &[u8]) -> Result<(), TransportError> {
        write_encrypted_frame(
            &mut self.stream,
            &self.send_key,
            self.send_prefix,
            &mut self.send_sequence,
            plaintext,
        )
        .await
    }

    pub async fn recv_frame(&mut self) -> Result<Vec<u8>, TransportError> {
        read_encrypted_frame(
            &mut self.stream,
            &self.recv_key,
            self.recv_prefix,
            &mut self.recv_sequence,
        )
        .await
    }

    /// Split the channel into independent read and write halves so a
    /// connection can read and write concurrently.
    pub fn split(
        self,
    ) -> (
        EncryptedFrameReader<tokio::io::ReadHalf<S>>,
        EncryptedFrameWriter<tokio::io::WriteHalf<S>>,
    )
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let (reader, writer) = tokio::io::split(self.stream);
        (
            EncryptedFrameReader {
                stream: reader,
                key: self.recv_key,
                prefix: self.recv_prefix,
                sequence: self.recv_sequence,
            },
            EncryptedFrameWriter {
                stream: writer,
                key: self.send_key,
                prefix: self.send_prefix,
                sequence: self.send_sequence,
            },
        )
    }
}

/// Read half produced by [`EncryptedFrameChannel::split`].
pub struct EncryptedFrameReader<R> {
    stream: R,
    key: [u8; 32],
    prefix: [u8; 4],
    sequence: u64,
}

impl<R> EncryptedFrameReader<R> {
    pub fn into_inner(self) -> R {
        self.stream
    }

    pub fn sequence(&self) -> u64 {
        self.sequence
    }
}

impl<R> EncryptedFrameReader<R>
where
    R: AsyncRead + Unpin,
{
    pub async fn recv_frame(&mut self) -> Result<Vec<u8>, TransportError> {
        read_encrypted_frame(&mut self.stream, &self.key, self.prefix, &mut self.sequence).await
    }
}

/// Write half produced by [`EncryptedFrameChannel::split`].
pub struct EncryptedFrameWriter<W> {
    stream: W,
    key: [u8; 32],
    prefix: [u8; 4],
    sequence: u64,
}

impl<W> EncryptedFrameWriter<W> {
    pub fn into_inner(self) -> W {
        self.stream
    }

    pub fn sequence(&self) -> u64 {
        self.sequence
    }
}

impl<W> EncryptedFrameWriter<W>
where
    W: AsyncWrite + Unpin,
{
    pub async fn send_frame(&mut self, plaintext: &[u8]) -> Result<(), TransportError> {
        write_encrypted_frame(
            &mut self.stream,
            &self.key,
            self.prefix,
            &mut self.sequence,
            plaintext,
        )
        .await
    }

    pub async fn shutdown(&mut self) -> Result<(), TransportError> {
        self.stream.shutdown().await.map_err(map_io_error)
    }
}

/// Handshake and wrap a stream as the server side.
pub async fn accept_encrypted<S>(
    stream: S,
    pairing_code: &str,
) -> Result<EncryptedFrameChannel<S>, TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (stream, keys) = server_handshake(stream, pairing_code).await?;
    Ok(EncryptedFrameChannel::new(stream, keys, true))
}

/// Handshake and wrap a stream as the client side.
pub async fn connect_encrypted<S>(
    stream: S,
    pairing_code: &str,
) -> Result<EncryptedFrameChannel<S>, TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (stream, keys) = client_handshake(stream, pairing_code).await?;
    Ok(EncryptedFrameChannel::new(stream, keys, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncWriteExt};

    const PSK: &str = "ABC-DEF";

    fn test_keys() -> SessionKeys {
        SessionKeys::from_pairing_code(PSK, &[7u8; 32], &[9u8; 32])
    }

    fn build_test_frame(
        keys: &SessionKeys,
        prefix: [u8; 4],
        sequence: u64,
        plaintext: &[u8],
    ) -> Vec<u8> {
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&keys.c2s_key));
        let header = build_header(sequence, plaintext.len() + AEAD_TAG_LEN).unwrap();
        let nonce = make_nonce(prefix, sequence);
        let ciphertext = cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad: &header,
                },
            )
            .unwrap();
        let mut frame = Vec::new();
        frame.extend_from_slice(&header);
        frame.extend_from_slice(&ciphertext);
        frame
    }

    #[test]
    fn psk_validation_rejects_weak_codes() {
        assert!(matches!(validate_psk(""), Err(TransportError::WeakPsk(_))));
        assert!(matches!(
            validate_psk("abc"),
            Err(TransportError::WeakPsk(_))
        ));
        assert!(matches!(
            validate_psk("ab-cd"),
            Err(TransportError::WeakPsk(_))
        ));
        assert!(validate_psk("ABC-DEF").is_ok());
        assert!(validate_psk("secret code 1").is_ok());
    }

    #[test]
    fn hkdf_derives_distinct_directional_keys() {
        let client_nonce = [1u8; 32];
        let server_nonce = [2u8; 32];
        let first = SessionKeys::from_pairing_code(PSK, &client_nonce, &server_nonce);
        let second = SessionKeys::from_pairing_code(PSK, &client_nonce, &server_nonce);
        assert_eq!(first, second);
        assert_ne!(first.c2s_key, first.s2c_key);
        assert_eq!(first.c2s_key.len(), 32);
        assert_eq!(first.s2c_key.len(), 32);
        // Changing the pairing code or either nonce changes both keys.
        let wrong_psk = SessionKeys::from_pairing_code("ABC-DEG", &client_nonce, &server_nonce);
        assert_ne!(first.c2s_key, wrong_psk.c2s_key);
        let swapped = SessionKeys::from_pairing_code(PSK, &server_nonce, &client_nonce);
        assert_ne!(first.c2s_key, swapped.c2s_key);
        assert_ne!(first.c2s_key, swapped.s2c_key);
        assert_ne!(first.s2c_key, swapped.s2c_key);
        // Debug output never leaks key bytes.
        let debug = format!("{first:?}");
        assert!(!debug.contains("1, 1, 1"));
        assert!(debug.contains("REDACTED"));
    }

    #[tokio::test]
    async fn handshake_and_roundtrip_encrypted_frames() {
        let (client_io, server_io) = duplex(64 * 1024);
        let (server_result, client_result) = tokio::join!(
            server_handshake(server_io, PSK),
            client_handshake(client_io, PSK)
        );
        let (server_io, server_keys) = server_result.unwrap();
        let (client_io, client_keys) = client_result.unwrap();
        assert_eq!(server_keys, client_keys);

        let mut server = EncryptedFrameChannel::new(server_io, server_keys, true);
        let mut client = EncryptedFrameChannel::new(client_io, client_keys, false);

        client.send_frame(b"hello relay").await.unwrap();
        assert_eq!(server.recv_frame().await.unwrap(), b"hello relay");
        server.send_frame(b"registered").await.unwrap();
        assert_eq!(client.recv_frame().await.unwrap(), b"registered");

        // Large-ish payload and repeated frames exercise increasing sequences.
        let payload = vec![0x5au8; 32 * 1024];
        for _ in 0..3 {
            client.send_frame(&payload).await.unwrap();
            assert_eq!(server.recv_frame().await.unwrap(), payload);
        }
        assert_eq!(client.send_sequence(), 4);
        assert_eq!(server.recv_sequence(), 4);
        assert_eq!(server.send_sequence(), 1);
        assert_eq!(client.recv_sequence(), 1);
    }

    #[tokio::test]
    async fn split_channel_reads_and_writes_independently() {
        let (client_io, server_io) = duplex(64 * 1024);
        let (server_result, client_result) = tokio::join!(
            server_handshake(server_io, PSK),
            client_handshake(client_io, PSK)
        );
        let (server_io, server_keys) = server_result.unwrap();
        let (client_io, client_keys) = client_result.unwrap();

        let (mut server_reader, mut server_writer) =
            EncryptedFrameChannel::new(server_io, server_keys, true).split();
        let (mut client_reader, mut client_writer) =
            EncryptedFrameChannel::new(client_io, client_keys, false).split();

        let client_task = tokio::spawn(async move {
            client_writer.send_frame(b"ping").await.unwrap();
            assert_eq!(client_reader.recv_frame().await.unwrap(), b"pong");
            client_writer.send_frame(b"done").await.unwrap();
        });
        assert_eq!(server_reader.recv_frame().await.unwrap(), b"ping");
        server_writer.send_frame(b"pong").await.unwrap();
        assert_eq!(server_reader.recv_frame().await.unwrap(), b"done");
        client_task.await.unwrap();
    }

    #[tokio::test]
    async fn wrong_pairing_code_fails_handshake() {
        let (client_io, server_io) = duplex(64 * 1024);
        let (server_result, client_result) = tokio::join!(
            server_handshake(server_io, PSK),
            client_handshake(client_io, "ABC-DEG")
        );
        assert_eq!(
            client_result.unwrap_err(),
            TransportError::AuthenticationFailed
        );
        assert!(matches!(
            server_result,
            Err(TransportError::UnexpectedEof) | Err(TransportError::AuthenticationFailed)
        ));

        // Server-side wrong PSK is also caught by the client's tag check.
        let (client_io, server_io) = duplex(64 * 1024);
        let (server_result, client_result) = tokio::join!(
            server_handshake(server_io, "XYZ-789"),
            client_handshake(client_io, PSK)
        );
        assert_eq!(
            client_result.unwrap_err(),
            TransportError::AuthenticationFailed
        );
        assert!(matches!(
            server_result,
            Err(TransportError::UnexpectedEof) | Err(TransportError::AuthenticationFailed)
        ));
    }

    #[tokio::test]
    async fn handshake_rejects_weak_psk() {
        let (client_io, server_io) = duplex(1024);
        let (server_result, client_result) = tokio::join!(
            server_handshake(server_io, "abc"),
            client_handshake(client_io, "abc")
        );
        assert!(matches!(server_result, Err(TransportError::WeakPsk(_))));
        assert!(matches!(client_result, Err(TransportError::WeakPsk(_))));
    }

    #[tokio::test]
    async fn tampered_ciphertext_fails_auth_tag() {
        let keys = test_keys();
        let mut frame = build_test_frame(&keys, DIR_C2S_PREFIX, 0, b"top secret");
        let last = frame.len() - 1;
        frame[last] ^= 0x01;

        let (mut writer, reader) = duplex(4096);
        writer.write_all(&frame).await.unwrap();
        drop(writer);

        let mut server = EncryptedFrameChannel::new(reader, keys, true);
        assert_eq!(
            server.recv_frame().await.unwrap_err(),
            TransportError::AuthFailed
        );
    }

    #[tokio::test]
    async fn tampered_header_fails_authentication() {
        let keys = test_keys();
        let mut frame = build_test_frame(&keys, DIR_C2S_PREFIX, 0, b"top secret");
        // Flip a bit in the authenticated sequence header region (while keeping
        // sequence validation out of the way by starting at a matching header).
        frame[9] ^= 0x01; // ciphertext length low byte changes -> auth or framing error
        let (mut writer, reader) = duplex(4096);
        writer.write_all(&frame).await.unwrap();
        drop(writer);
        let mut server = EncryptedFrameChannel::new(reader, keys, true);
        let error = server.recv_frame().await.unwrap_err();
        assert!(matches!(
            error,
            TransportError::AuthFailed
                | TransportError::FrameTooLarge { .. }
                | TransportError::UnexpectedEof
        ));
    }

    #[tokio::test]
    async fn replayed_sequence_number_is_rejected() {
        let keys = test_keys();
        let frame = build_test_frame(&keys, DIR_C2S_PREFIX, 0, b"replay me");

        let (mut writer, reader) = duplex(4096);
        writer.write_all(&frame).await.unwrap();
        writer.write_all(&frame).await.unwrap();
        drop(writer);

        let mut server = EncryptedFrameChannel::new(reader, keys, true);
        assert_eq!(server.recv_frame().await.unwrap(), b"replay me");
        assert_eq!(
            server.recv_frame().await.unwrap_err(),
            TransportError::Replay {
                expected: 1,
                got: 0
            }
        );
    }

    #[tokio::test]
    async fn out_of_order_sequence_number_is_rejected() {
        let keys = test_keys();
        let frame0 = build_test_frame(&keys, DIR_C2S_PREFIX, 0, b"zero");
        let frame1 = build_test_frame(&keys, DIR_C2S_PREFIX, 1, b"one");

        let (mut writer, reader) = duplex(4096);
        writer.write_all(&frame1).await.unwrap();
        writer.write_all(&frame0).await.unwrap();
        drop(writer);

        let mut server = EncryptedFrameChannel::new(reader, keys, true);
        assert_eq!(
            server.recv_frame().await.unwrap_err(),
            TransportError::Replay {
                expected: 0,
                got: 1
            }
        );
    }

    #[tokio::test]
    async fn oversized_frames_are_rejected() {
        let keys = test_keys();
        let (io, _peer) = duplex(64);
        let mut client = EncryptedFrameChannel::new(io, keys.clone(), false);
        let oversized = vec![0u8; MAX_FRAME_SIZE + 1];
        assert_eq!(
            client.send_frame(&oversized).await.unwrap_err(),
            TransportError::FrameTooLarge {
                size: MAX_FRAME_SIZE + 1,
                limit: MAX_FRAME_SIZE
            }
        );

        // A malicious header claiming an over-cap payload is rejected before
        // allocating the payload buffer.
        let mut header = build_header(0, MAX_WIRE_FRAME_SIZE + 1).unwrap();
        header[9..13].copy_from_slice(&(u32::MAX).to_be_bytes());
        let (mut writer, reader) = duplex(64);
        writer.write_all(&header).await.unwrap();
        drop(writer);
        let mut server = EncryptedFrameChannel::new(reader, keys, true);
        assert_eq!(
            server.recv_frame().await.unwrap_err(),
            TransportError::FrameTooLarge {
                size: u32::MAX as usize,
                limit: MAX_WIRE_FRAME_SIZE
            }
        );
    }

    #[tokio::test]
    async fn short_frame_and_bad_version_are_rejected() {
        let keys = test_keys();
        let (mut writer, reader) = duplex(128);
        let mut header = build_header(0, 4).unwrap();
        writer.write_all(&header).await.unwrap();
        drop(writer);
        let mut server = EncryptedFrameChannel::new(reader, keys.clone(), true);
        assert!(matches!(
            server.recv_frame().await.unwrap_err(),
            TransportError::InvalidFrame(_)
        ));

        let (mut writer, reader) = duplex(128);
        header = build_header(0, AEAD_TAG_LEN).unwrap();
        header[0] = 99;
        writer.write_all(&header).await.unwrap();
        drop(writer);
        let mut server = EncryptedFrameChannel::new(reader, keys, true);
        assert!(matches!(
            server.recv_frame().await.unwrap_err(),
            TransportError::InvalidFrame(_)
        ));
    }
}
