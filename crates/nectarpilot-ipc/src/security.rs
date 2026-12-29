//! Security primitives for the loopback IPC server, remote control, and MCP.
//!
//! Every network listener in this crate refuses non-loopback bind addresses.
//! Session tokens are 256-bit random values generated from the OS CSPRNG and
//! compared in constant time. `Host` and `Origin` validation rejects
//! DNS-rebinding / cross-site requests from arbitrary web pages.

use std::net::IpAddr;

use axum::http::HeaderMap;
use nectarpilot_core::presets::is_secret_key;
use rand::rngs::OsRng;
use rand::RngCore;

use crate::error::IpcError;

/// Default loopback port for the IPC HTTP/WS server.
pub const DEFAULT_IPC_PORT: u16 = 39124;
/// Default loopback port for the opt-in MCP server.
pub const DEFAULT_MCP_PORT: u16 = 38472;
/// Number of random bytes in a session token (256 bits).
pub const SESSION_TOKEN_BYTES: usize = 32;
/// Length of a hex-encoded session token (64 lowercase hex characters).
pub const SESSION_TOKEN_HEX_LEN: usize = SESSION_TOKEN_BYTES * 2;

/// Strict CSP attached to every static UI response.
pub const STATIC_CSP_HEADER: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' ws://127.0.0.1:* http://127.0.0.1:*;";

/// Generate a fresh 256-bit session token from `OsRng`, hex-encoded as 64
/// lowercase characters.
pub fn generate_session_token() -> String {
    let mut bytes = [0u8; SESSION_TOKEN_BYTES];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// Constant-time byte comparison. Length is allowed to leak (tokens are fixed
/// length), but the contents are compared without short-circuiting.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (left, right) in a.iter().zip(b.iter()) {
        diff |= left ^ right;
    }
    diff == 0
}

/// Refuse any bind address that is not loopback (`127.0.0.0/8` or `::1`).
///
/// This is enforced unconditionally for both [`crate::server::start_ipc_server`]
/// and [`crate::mcp::start_mcp_server`]; there is no LAN opt-in for the IPC or
/// MCP control planes.
pub fn validate_loopback_bind(addr: IpAddr) -> Result<(), IpcError> {
    if addr.is_loopback() {
        Ok(())
    } else {
        Err(IpcError::NonLoopbackBind(addr))
    }
}

/// Extract a session bearer token from HTTP headers, a query parameter, or a
/// WebSocket subprotocol.
///
/// Order of precedence:
/// 1. `Authorization: Bearer <token>` header.
/// 2. `query_token` (`?token=<token>` on WebSocket upgrades).
/// 3. `ws_protocol` (`Sec-WebSocket-Protocol: bearer.<token>`; may contain a
///    comma-separated list of protocols).
pub fn extract_bearer_token(
    headers: &HeaderMap,
    query_token: Option<&str>,
    ws_protocol: Option<&str>,
) -> Option<String> {
    if let Some(value) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
    {
        if let Some((scheme, token)) = value.split_once(' ') {
            if scheme.eq_ignore_ascii_case("bearer") {
                let token = token.trim();
                if !token.is_empty() {
                    return Some(token.to_owned());
                }
            }
        }
    }

    if let Some(token) = query_token.map(str::trim) {
        if !token.is_empty() {
            return Some(token.to_owned());
        }
    }

    if let Some(protocols) = ws_protocol {
        for protocol in protocols.split(',') {
            let protocol = protocol.trim();
            let prefix = b"bearer.";
            let bytes = protocol.as_bytes();
            if bytes.len() > prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix) {
                let token = &protocol[prefix.len()..];
                if !token.is_empty() {
                    return Some(token.to_owned());
                }
            }
        }
    }

    None
}

fn strip_host_port(raw: &str) -> Option<String> {
    let host = raw.trim().to_ascii_lowercase();
    if host.is_empty() || host.contains('/') || host.contains('@') || host.contains(' ') {
        return None;
    }
    if let Some(rest) = host.strip_prefix('[') {
        // Bracketed IPv6 literal, optionally followed by `:port`.
        let end = rest.find(']')?;
        let address = &rest[..end];
        let trailing = &rest[end + 1..];
        if !trailing.is_empty() {
            let port = trailing.strip_prefix(':')?;
            if port.is_empty() || !port.chars().all(|ch| ch.is_ascii_digit()) {
                return None;
            }
        }
        return Some(address.to_owned());
    }
    if host.matches(':').count() > 1 {
        // Unbracketed IPv6 (e.g. `::1`) is accepted as a bare address only.
        return Some(host);
    }
    if let Some((name, port)) = host.rsplit_once(':') {
        if port.is_empty() || !port.chars().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
        return Some(name.to_owned());
    }
    Some(host)
}

/// Allowed `Host` header values: loopback IPv4, `localhost`, IPv6 `::1`, or
/// the Tauri local host name. Ports are stripped before comparison.
pub fn is_allowed_host(host: &str) -> bool {
    let Some(name) = strip_host_port(host) else {
        return false;
    };
    matches!(
        name.as_str(),
        "127.0.0.1" | "localhost" | "::1" | "tauri.localhost"
    )
}

/// Allowed `Origin` header values: loopback HTTP origins, the Tauri custom
/// scheme (`tauri://localhost`), and `http://tauri.localhost`.
///
/// Any scheme/userinfo/path/query/fragment outside these exact shapes is
/// rejected.
pub fn is_allowed_origin(origin: &str) -> bool {
    let origin = origin.trim();
    if origin.is_empty() {
        return false;
    }
    let lower = origin.to_ascii_lowercase();
    if lower == "tauri://localhost" {
        return true;
    }
    if lower == "tauri://tauri.localhost" {
        return true;
    }
    let rest = if let Some(rest) = lower.strip_prefix("http://") {
        rest
    } else if let Some(rest) = lower.strip_prefix("https://") {
        rest
    } else {
        return false;
    };
    if rest.is_empty()
        || rest.contains('/')
        || rest.contains('?')
        || rest.contains('#')
        || rest.contains('@')
    {
        return false;
    }
    let Some(host) = strip_host_port(rest) else {
        return false;
    };
    matches!(
        host.as_str(),
        "127.0.0.1" | "localhost" | "::1" | "tauri.localhost"
    )
}

/// Validate the request `Host` and optional `Origin` headers.
///
/// An absent `Origin` is allowed (CLI/curl with a valid bearer token). An
/// absent `Host` is allowed for HTTP/2-style requests; when present it must
/// be a loopback/Tauri host.
pub fn validate_host_origin_headers(headers: &HeaderMap) -> Result<(), &'static str> {
    if let Some(host) = headers.get(axum::http::header::HOST) {
        let host = host.to_str().map_err(|_| "invalid host header")?;
        if !is_allowed_host(host) {
            return Err("forbidden host");
        }
    }
    if let Some(origin) = headers.get(axum::http::header::ORIGIN) {
        let origin = origin.to_str().map_err(|_| "invalid origin header")?;
        if !is_allowed_origin(origin) {
            return Err("forbidden origin");
        }
    }
    Ok(())
}

/// Split a store path (dot + bracket notation) into lowercase segments.
fn path_segments_lower(path: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut in_bracket = false;
    let mut quote: Option<char> = None;
    for ch in path.chars() {
        if let Some(active_quote) = quote {
            if ch == active_quote {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        match ch {
            '"' | '\'' if in_bracket => quote = Some(ch),
            '.' if !in_bracket => {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
            }
            '[' if !in_bracket => {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
                in_bracket = true;
            }
            ']' if in_bracket => {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
                in_bracket = false;
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    segments
        .into_iter()
        .map(|segment| segment.trim().to_ascii_lowercase())
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// Returns true when a remote-control mutation to `path` must be rejected.
///
/// Blocked:
/// - any path whose segments include a secret key (`is_secret_key`), e.g.
///   `token`, `webhook_url`, `private_server_link`, `join_code`, `auth`;
/// - `remote.*` / `settings.remote.*`;
/// - `safety.*` / `settings.safety.*`;
/// - `relay.allow_lan` / `settings.relay.allow_lan`.
///
/// Malformed/empty paths are blocked defensively.
pub fn is_remote_patch_blocked(path: &str) -> bool {
    let segments = path_segments_lower(path);
    if segments.is_empty() {
        return true;
    }
    if segments.iter().any(|segment| is_secret_key(segment)) {
        return true;
    }
    let effective: &[String] = if segments.first().map(String::as_str) == Some("settings") {
        &segments[1..]
    } else {
        &segments[..]
    };
    if matches!(
        effective.first().map(String::as_str),
        Some("remote") | Some("safety")
    ) {
        return true;
    }
    if effective
        .windows(2)
        .any(|window| window[0] == "relay" && window[1].replace(['_', '-'], "") == "allowlan")
    {
        return true;
    }
    false
}

/// Decode `%XX` percent escapes in a URI component. Returns `None` when the
/// input is malformed or decodes to invalid UTF-8.
pub fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' => {
                if index + 2 >= bytes.len() {
                    return None;
                }
                let high = (bytes[index + 1] as char).to_digit(16)?;
                let low = (bytes[index + 2] as char).to_digit(16)?;
                output.push((high * 16 + low) as u8);
                index += 3;
            }
            byte => {
                output.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(output).ok()
}

/// Extract and percent-decode a query parameter value (first match).
pub fn query_param(query: Option<&str>, key: &str) -> Option<String> {
    let query = query?;
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        if name == key {
            return Some(percent_decode(value).unwrap_or_else(|| value.to_owned()));
        }
    }
    None
}

/// Format a `SocketAddr` as a URL authority (`[::1]:port` for IPv6).
pub fn format_socket_addr(addr: std::net::SocketAddr) -> String {
    match addr {
        std::net::SocketAddr::V4(v4) => format!("{}:{}", v4.ip(), v4.port()),
        std::net::SocketAddr::V6(v6) => format!("[{}]:{}", v6.ip(), v6.port()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    #[test]
    fn session_tokens_are_256_bit_hex() {
        let token = generate_session_token();
        assert_eq!(token.len(), SESSION_TOKEN_HEX_LEN);
        assert_eq!(token.len(), 64);
        assert!(token
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase()));
        assert_ne!(token, generate_session_token());
    }

    #[test]
    fn constant_time_eq_matches_equality() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn loopback_bind_validation_rejects_lan_and_unspecified() {
        assert!(validate_loopback_bind(IpAddr::V4(Ipv4Addr::LOCALHOST)).is_ok());
        assert!(validate_loopback_bind(IpAddr::V6(Ipv6Addr::LOCALHOST)).is_ok());
        assert!(matches!(
            validate_loopback_bind(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
            Err(IpcError::NonLoopbackBind(_))
        ));
        assert!(matches!(
            validate_loopback_bind("192.168.1.20".parse().unwrap()),
            Err(IpcError::NonLoopbackBind(_))
        ));
    }

    #[test]
    fn bearer_extraction_checks_header_query_and_protocol() {
        let mut headers = HeaderMap::new();
        assert_eq!(extract_bearer_token(&headers, None, None), None);
        headers.insert(
            axum::http::header::AUTHORIZATION,
            HeaderValue::from_static("Bearer abc123"),
        );
        assert_eq!(
            extract_bearer_token(&headers, Some("query"), Some("bearer.proto")),
            Some("abc123".to_owned())
        );
        let empty = HeaderMap::new();
        assert_eq!(
            extract_bearer_token(&empty, Some("qtoken"), None),
            Some("qtoken".to_owned())
        );
        assert_eq!(
            extract_bearer_token(&empty, None, Some("chat, bearer.protocol-token")),
            Some("protocol-token".to_owned())
        );
        assert_eq!(extract_bearer_token(&empty, None, Some("bearer.")), None);
    }

    #[test]
    fn host_and_origin_allowlists_are_strict() {
        for host in [
            "127.0.0.1",
            "127.0.0.1:39124",
            "localhost",
            "LOCALHOST:8080",
            "[::1]:39124",
            "::1",
        ] {
            assert!(is_allowed_host(host), "expected host allowed: {host}");
        }
        for host in [
            "evil.example",
            "127.0.0.1.evil.example",
            "10.0.0.5:80",
            "localhost@evil",
            "",
        ] {
            assert!(!is_allowed_host(host), "expected host rejected: {host}");
        }
        for origin in [
            "http://127.0.0.1:39124",
            "http://localhost:5173",
            "http://[::1]:39124",
            "tauri://localhost",
            "http://tauri.localhost",
        ] {
            assert!(
                is_allowed_origin(origin),
                "expected origin allowed: {origin}"
            );
        }
        for origin in [
            "https://evil.example",
            "http://127.0.0.1.evil.example",
            "null",
            "file://",
            "http://localhost/path",
            "http://user@localhost",
        ] {
            assert!(
                !is_allowed_origin(origin),
                "expected origin rejected: {origin}"
            );
        }

        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::HOST,
            HeaderValue::from_static("127.0.0.1:39124"),
        );
        headers.insert(
            axum::http::header::ORIGIN,
            HeaderValue::from_static("https://evil.example"),
        );
        assert!(validate_host_origin_headers(&headers).is_err());
    }

    #[test]
    fn remote_patch_blocking_covers_protected_paths_and_secrets() {
        for path in [
            "remote.enabled",
            "settings.remote.enabled",
            "safety.dry_run_default",
            "settings.safety.kill_switch_hotkey",
            "relay.allow_lan",
            "settings.relay.allow_lan",
            "settings.discord.token",
            "settings.discord.webhook_url",
            "settings.join.private_server_link",
            "settings.presets[Default].discord.webhook_url",
            "settings.macros['Default'].networking.join_code",
            "",
        ] {
            assert!(is_remote_patch_blocked(path), "expected blocked: {path}");
        }
        for path in [
            "settings.capture.dry_run",
            "settings.gather.hive",
            "state.ui.theme",
            "settings.presets[Default].gather.hive",
            "settings.appearance.theme",
        ] {
            assert!(!is_remote_patch_blocked(path), "expected allowed: {path}");
        }
    }
}
