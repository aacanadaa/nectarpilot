//! Approval-gated remote view/control manager.
//!
//! Security invariants (SEC-03 / SEC-11):
//! - Remote control is **disabled by default** (`remote.enabled: false`).
//! - Every remote session requires an explicit per-session host approval
//!   (`request_session` -> `approve` / `deny`).
//! - `view` sessions are strictly read-only; every mutating RPC or runtime
//!   patch is rejected.
//! - `control` sessions may not mutate `remote.*`, `safety.*`,
//!   `relay.allow_lan`, or any secret-named path.
//! - Every request, approval, denial, command, blocked attempt, and session
//!   end is appended to an audit log (with secrets redacted), optionally
//!   mirrored to an append-only local JSONL file.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use nectarpilot_core::presets::redact_string_secrets;
use serde::{Deserialize, Serialize};

use crate::error::IpcError;
use crate::security::is_remote_patch_blocked;

/// Permission granted to a remote guest session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemotePermission {
    /// Read-only: status snapshots, listings, diagnostics, captures.
    View,
    /// View plus control commands and non-protected state patches.
    Control,
}

impl RemotePermission {
    /// Wire/permission string (`view` or `control`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::View => "view",
            Self::Control => "control",
        }
    }

    /// Parse a permission string (case-insensitive).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "view" => Some(Self::View),
            "control" => Some(Self::Control),
            _ => None,
        }
    }

    /// Whether this permission may mutate state.
    pub fn can_mutate(self) -> bool {
        matches!(self, Self::Control)
    }
}

impl std::fmt::Display for RemotePermission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle state of a pending/approved/denied session request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteRequestStatus {
    Pending,
    Approved,
    Denied,
}

/// A guest's request to open a remote view/control session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteRequest {
    pub id: String,
    pub guest: String,
    pub requested_permission: RemotePermission,
    pub status: RemoteRequestStatus,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

/// An approved (and possibly ended) remote session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteSession {
    pub id: String,
    pub request_id: String,
    pub guest: String,
    pub permission: RemotePermission,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub active: bool,
}

/// One append-only audit log entry. Details are redacted of secrets before
/// being stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAuditEntry {
    pub seq: u64,
    pub timestamp: String,
    pub action: String,
    pub allowed: bool,
    pub guest: Option<String>,
    pub session_id: Option<String>,
    pub permission: Option<RemotePermission>,
    pub detail: String,
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Manager for remote session approval, permission enforcement, and audit.
#[derive(Debug, Clone)]
pub struct RemoteManager {
    enabled: bool,
    requests: Vec<RemoteRequest>,
    active: Option<RemoteSession>,
    audit: Vec<RemoteAuditEntry>,
    next_audit_seq: u64,
    audit_file: Option<PathBuf>,
}

impl Default for RemoteManager {
    fn default() -> Self {
        Self::new(false)
    }
}

impl RemoteManager {
    /// Create a manager. Remote control is disabled unless `enabled` is true;
    /// [`Default`] and [`Self::disabled`] create a disabled manager.
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            requests: Vec::new(),
            active: None,
            audit: Vec::new(),
            next_audit_seq: 0,
            audit_file: None,
        }
    }

    /// Disabled-by-default constructor.
    pub fn disabled() -> Self {
        Self::new(false)
    }

    /// Enable or disable remote control. Disabling ends any active session and
    /// records an audit entry.
    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if !enabled {
            if let Some(mut session) = self.active.take() {
                session.active = false;
                session.ended_at = Some(now_rfc3339());
                let now = session.ended_at.clone();
                let guest = Some(session.guest.clone());
                let session_id = Some(session.id.clone());
                let permission = Some(session.permission);
                self.record(
                    "session_ended_disabled",
                    true,
                    guest,
                    session_id,
                    permission,
                    "remote control disabled in configuration",
                );
                // Record resolved_at on the owning request for completeness.
                if let Some(request) = self
                    .requests
                    .iter_mut()
                    .find(|request| request.id == session.request_id)
                {
                    request.resolved_at = now;
                }
            }
            self.record(
                "remote_disabled",
                true,
                None,
                None,
                None,
                "remote control disabled",
            );
        } else {
            self.record(
                "remote_enabled",
                true,
                None,
                None,
                None,
                "remote control enabled (per-session approval still required)",
            );
        }
    }

    /// Whether remote control is enabled.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Point the manager at an append-only JSONL audit file. Existing entries
    /// begin being appended immediately on the next audit event.
    pub fn with_audit_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.audit_file = Some(path.into());
        self
    }

    /// Set/replace the append-only audit file path.
    pub fn set_audit_file(&mut self, path: Option<PathBuf>) {
        self.audit_file = path;
    }

    fn record(
        &mut self,
        action: &str,
        allowed: bool,
        guest: Option<String>,
        session_id: Option<String>,
        permission: Option<RemotePermission>,
        detail: impl Into<String>,
    ) {
        self.next_audit_seq += 1;
        let detail = redact_string_secrets(&detail.into());
        let guest = guest.map(|value| redact_string_secrets(&value));
        let entry = RemoteAuditEntry {
            seq: self.next_audit_seq,
            timestamp: now_rfc3339(),
            action: action.to_owned(),
            allowed,
            guest,
            session_id,
            permission,
            detail,
        };
        if let Some(path) = &self.audit_file {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = fs::create_dir_all(parent);
                }
            }
            if let Ok(line) = serde_json::to_string(&entry) {
                if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
                    let _ = writeln!(file, "{line}");
                }
            }
        }
        self.audit.push(entry);
    }

    fn active_context(&self) -> (Option<String>, Option<String>, Option<RemotePermission>) {
        match &self.active {
            Some(session) => (
                Some(session.guest.clone()),
                Some(session.id.clone()),
                Some(session.permission),
            ),
            None => (None, None, None),
        }
    }

    /// Request a remote session. Always rejected while remote control is
    /// disabled. Creates a `Pending` request that requires host approval.
    pub fn request_session(
        &mut self,
        guest_label: impl Into<String>,
        requested_permission: RemotePermission,
    ) -> Result<RemoteRequest, IpcError> {
        let guest = guest_label.into();
        if !self.enabled {
            self.record(
                "session_request_rejected",
                false,
                Some(guest.clone()),
                None,
                Some(requested_permission),
                "remote control is disabled",
            );
            return Err(IpcError::RemoteDisabled);
        }
        if guest.trim().is_empty() {
            self.record(
                "session_request_rejected",
                false,
                Some(guest.clone()),
                None,
                Some(requested_permission),
                "guest label must not be empty",
            );
            return Err(IpcError::Validation(
                "guest label must not be empty".to_owned(),
            ));
        }
        let request = RemoteRequest {
            id: uuid::Uuid::new_v4().to_string(),
            guest: guest.clone(),
            requested_permission,
            status: RemoteRequestStatus::Pending,
            created_at: now_rfc3339(),
            resolved_at: None,
        };
        self.requests.push(request.clone());
        self.record(
            "session_requested",
            true,
            Some(guest),
            Some(request.id.clone()),
            Some(requested_permission),
            format!(
                "pending approval for {} access",
                requested_permission.as_str()
            ),
        );
        Ok(request)
    }

    /// Approve a pending request with an explicit granted permission. Returns
    /// the new active session.
    pub fn approve(
        &mut self,
        request_id: impl AsRef<str>,
        granted_permission: RemotePermission,
    ) -> Result<RemoteSession, IpcError> {
        let request_id = request_id.as_ref();
        if !self.enabled {
            self.record(
                "session_approval_rejected",
                false,
                self.pending_guest(request_id),
                Some(request_id.to_owned()),
                Some(granted_permission),
                "remote control is disabled",
            );
            return Err(IpcError::RemoteDisabled);
        }
        if self.active.is_some() {
            self.record(
                "session_approval_rejected",
                false,
                self.pending_guest(request_id),
                Some(request_id.to_owned()),
                Some(granted_permission),
                "a remote session is already active",
            );
            return Err(IpcError::RemoteSession(
                "a remote session is already active; end it first".to_owned(),
            ));
        }
        let Some(index) = self
            .requests
            .iter()
            .position(|request| request.id == request_id)
        else {
            self.record(
                "session_approval_rejected",
                false,
                None,
                Some(request_id.to_owned()),
                Some(granted_permission),
                "unknown remote request",
            );
            return Err(IpcError::RemoteRequestNotFound(request_id.to_owned()));
        };
        if self.requests[index].status != RemoteRequestStatus::Pending {
            self.record(
                "session_approval_rejected",
                false,
                Some(self.requests[index].guest.clone()),
                Some(request_id.to_owned()),
                Some(granted_permission),
                "remote request is no longer pending",
            );
            return Err(IpcError::Validation(format!(
                "remote request {request_id} is not pending"
            )));
        }
        let guest = self.requests[index].guest.clone();
        let now = now_rfc3339();
        self.requests[index].status = RemoteRequestStatus::Approved;
        self.requests[index].resolved_at = Some(now.clone());
        let session = RemoteSession {
            id: uuid::Uuid::new_v4().to_string(),
            request_id: request_id.to_owned(),
            guest: guest.clone(),
            permission: granted_permission,
            started_at: now,
            ended_at: None,
            active: true,
        };
        self.active = Some(session.clone());
        self.record(
            "session_approved",
            true,
            Some(guest),
            Some(session.id.clone()),
            Some(granted_permission),
            format!(
                "request {request_id} approved with {} permission",
                granted_permission.as_str()
            ),
        );
        Ok(session)
    }

    /// Deny a pending request.
    pub fn deny(&mut self, request_id: impl AsRef<str>) -> Result<RemoteRequest, IpcError> {
        let request_id = request_id.as_ref();
        let Some(index) = self
            .requests
            .iter()
            .position(|request| request.id == request_id)
        else {
            self.record(
                "session_denial_rejected",
                false,
                None,
                Some(request_id.to_owned()),
                None,
                "unknown remote request",
            );
            return Err(IpcError::RemoteRequestNotFound(request_id.to_owned()));
        };
        if self.requests[index].status != RemoteRequestStatus::Pending {
            return Err(IpcError::Validation(format!(
                "remote request {request_id} is not pending"
            )));
        }
        self.requests[index].status = RemoteRequestStatus::Denied;
        self.requests[index].resolved_at = Some(now_rfc3339());
        let guest = self.requests[index].guest.clone();
        let permission = self.requests[index].requested_permission;
        let request = self.requests[index].clone();
        self.record(
            "session_denied",
            true,
            Some(guest),
            Some(request_id.to_owned()),
            Some(permission),
            format!("request {request_id} denied by host"),
        );
        Ok(request)
    }

    fn pending_guest(&self, request_id: &str) -> Option<String> {
        self.requests
            .iter()
            .find(|request| request.id == request_id)
            .map(|request| request.guest.clone())
    }

    /// End the active session. `session_id_or_active` may be a specific
    /// session id, or `"active"` / empty to end whichever session is active.
    pub fn end_session(
        &mut self,
        session_id_or_active: impl AsRef<str>,
    ) -> Result<RemoteSession, IpcError> {
        let session_id_or_active = session_id_or_active.as_ref();
        let Some(mut session) = self.active.take() else {
            self.record(
                "session_end_rejected",
                false,
                None,
                Some(session_id_or_active.to_owned()),
                None,
                "no active remote session",
            );
            return Err(IpcError::NoActiveRemoteSession);
        };
        let selector = session_id_or_active.trim();
        let matches = selector.is_empty()
            || selector.eq_ignore_ascii_case("active")
            || session.id == selector
            || session.request_id == selector;
        if !matches {
            // Put it back; the caller targeted a different session.
            let guest = Some(session.guest.clone());
            let session_id = Some(session.id.clone());
            let permission = Some(session.permission);
            self.active = Some(session);
            self.record(
                "session_end_rejected",
                false,
                guest,
                session_id,
                permission,
                "session id does not match the active session",
            );
            return Err(IpcError::NotFound(format!(
                "remote session {session_id_or_active:?} is not active"
            )));
        }
        let now = now_rfc3339();
        session.active = false;
        session.ended_at = Some(now.clone());
        if let Some(request) = self
            .requests
            .iter_mut()
            .find(|request| request.id == session.request_id)
        {
            request.resolved_at = Some(now);
        }
        self.record(
            "session_ended",
            true,
            Some(session.guest.clone()),
            Some(session.id.clone()),
            Some(session.permission),
            "remote session ended",
        );
        Ok(session)
    }

    /// All session requests, oldest first.
    pub fn list_requests(&self) -> Vec<RemoteRequest> {
        self.requests.clone()
    }

    /// The currently active remote session, if any.
    pub fn active_session(&self) -> Option<&RemoteSession> {
        self.active.as_ref()
    }

    /// Append-only audit log in chronological order.
    pub fn audit_log(&self) -> &[RemoteAuditEntry] {
        &self.audit
    }

    /// Authorize an RPC command for the active remote session.
    ///
    /// - Requires an active session.
    /// - `view` only permits read-only RPC methods.
    /// - `control` rejects mutations targeting protected paths (`remote.*`,
    ///   `safety.*`, `relay.allow_lan`, secret keys).
    /// - Every attempt (allowed or blocked) is recorded in the audit log.
    pub fn authorize_rpc(
        &mut self,
        namespace: &str,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<(), IpcError> {
        let (guest, session_id, permission) = self.active_context();
        let Some(permission) = permission else {
            self.record(
                "rpc_blocked",
                false,
                guest,
                session_id,
                None,
                format!("{namespace}.{method} rejected: no active remote session"),
            );
            return Err(IpcError::NoActiveRemoteSession);
        };

        if !permission.can_mutate() && !is_read_only_rpc(namespace, method) {
            self.record(
                "rpc_blocked",
                false,
                guest,
                session_id,
                Some(permission),
                format!(
                    "{namespace}.{method} requires control permission (session has {})",
                    permission.as_str()
                ),
            );
            return Err(IpcError::Forbidden(format!(
                "{namespace}.{method} requires control permission (session has {permission})"
            )));
        }

        if permission.can_mutate() {
            if let Some(path) = first_blocked_param_path(params) {
                self.record(
                    "rpc_blocked",
                    false,
                    guest,
                    session_id,
                    Some(permission),
                    format!("{namespace}.{method} rejected: remote guests may not change {path:?}"),
                );
                return Err(IpcError::Forbidden(format!(
                    "remote guests may not change {path:?}"
                )));
            }
            if namespace.eq_ignore_ascii_case("System")
                && method.eq_ignore_ascii_case("ResetSettings")
            {
                self.record(
                    "rpc_blocked",
                    false,
                    guest,
                    session_id,
                    Some(permission),
                    "System.ResetSettings rejected: remote guests may not reset protected settings",
                );
                return Err(IpcError::Forbidden(
                    "remote guests may not reset settings".to_owned(),
                ));
            }
        }

        self.record(
            "rpc_allowed",
            true,
            guest,
            session_id,
            Some(permission),
            format!("{namespace}.{method} authorized"),
        );
        Ok(())
    }

    /// Authorize a runtime patch to a store path for the active remote session.
    pub fn authorize_patch(&mut self, path: impl AsRef<str>) -> Result<(), IpcError> {
        let path = path.as_ref();
        let (guest, session_id, permission) = self.active_context();
        let Some(permission) = permission else {
            self.record(
                "patch_blocked",
                false,
                guest,
                session_id,
                None,
                format!("runtime_patch {path:?} rejected: no active remote session"),
            );
            return Err(IpcError::NoActiveRemoteSession);
        };
        if !permission.can_mutate() {
            self.record(
                "patch_blocked",
                false,
                guest,
                session_id,
                Some(permission),
                format!(
                    "runtime_patch needs control permission (session has {}) for {path:?}",
                    permission.as_str()
                ),
            );
            return Err(IpcError::Forbidden(format!(
                "runtime_patch needs control permission (session has {permission})"
            )));
        }
        if is_remote_patch_blocked(path) {
            self.record(
                "patch_blocked",
                false,
                guest,
                session_id,
                Some(permission),
                format!("remote guests may not change {path:?}"),
            );
            return Err(IpcError::Forbidden(format!(
                "remote guests may not change {path:?}"
            )));
        }
        self.record(
            "patch_allowed",
            true,
            guest,
            session_id,
            Some(permission),
            format!("runtime_patch {path:?} authorized"),
        );
        Ok(())
    }
}

fn first_blocked_param_path(params: &serde_json::Value) -> Option<String> {
    let mut candidates: Vec<&str> = Vec::new();
    if let Some(path) = params.get("path").and_then(serde_json::Value::as_str) {
        candidates.push(path);
    }
    if let Some(paths) = params.get("paths").and_then(serde_json::Value::as_array) {
        for path in paths {
            if let Some(path) = path.as_str() {
                candidates.push(path);
            }
        }
    }
    candidates
        .into_iter()
        .find(|path| is_remote_patch_blocked(path))
        .map(str::to_owned)
}

/// RPC methods that never mutate state and may be called by a `view`-only
/// remote session. Everything not listed here requires `control` permission.
pub fn is_read_only_rpc(namespace: &str, method: &str) -> bool {
    let ns = namespace.to_ascii_lowercase();
    let method_lower = method.to_ascii_lowercase();
    match ns.as_str() {
        "control" => matches!(method_lower.as_str(), "status"),
        "field" => matches!(method_lower.as_str(), "listfields" | "listpatterns"),
        "preset" => matches!(method_lower.as_str(), "list" | "exportsanitized"),
        "planter" => matches!(method_lower.as_str(), "getstate" | "predicthorizon"),
        "profilestudio" => matches!(
            method_lower.as_str(),
            "listprofiles" | "getprofile" | "listrecordings" | "steprecording"
        ),
        "system" => matches!(
            method_lower.as_str(),
            "doctor"
                | "backendstatuses"
                | "listwindows"
                | "probecapture"
                | "exportdiagnostics"
                | "getlogs"
        ),
        "theme" => matches!(method_lower.as_str(), "gettheme" | "getcolorscheme"),
        "dashboard" => matches!(method_lower.as_str(), "snapshot"),
        "relay" => matches!(method_lower.as_str(), "status" | "listremoterequests"),
        "statistics" => matches!(
            method_lower.as_str(),
            "getsession" | "gethourly" | "gethistory"
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn remote_is_disabled_by_default() {
        let mut manager = RemoteManager::default();
        assert!(!manager.enabled());
        let error = manager
            .request_session("guest", RemotePermission::View)
            .unwrap_err();
        assert!(matches!(error, IpcError::RemoteDisabled));
        assert!(manager.list_requests().is_empty());
        assert_eq!(manager.audit_log().len(), 1);
        assert!(!manager.audit_log()[0].allowed);
    }

    #[test]
    fn approval_is_required_and_grants_scoped_permission() {
        let mut manager = RemoteManager::new(true);
        let request = manager
            .request_session("guest-1", RemotePermission::Control)
            .unwrap();
        assert_eq!(request.status, RemoteRequestStatus::Pending);
        assert!(manager.active_session().is_none());

        let session = manager
            .approve(&request.id, RemotePermission::View)
            .unwrap();
        assert_eq!(session.permission, RemotePermission::View);
        assert!(manager
            .authorize_rpc("Control", "Status", &json!({}))
            .is_ok());
        let blocked = manager
            .authorize_rpc("Control", "Start", &json!({}))
            .unwrap_err();
        assert!(matches!(blocked, IpcError::Forbidden(_)));
        let blocked = manager
            .authorize_patch("settings.capture.dry_run")
            .unwrap_err();
        assert!(matches!(blocked, IpcError::Forbidden(_)));
        let ended = manager.end_session("active").unwrap();
        assert!(!ended.active);
        assert!(manager.active_session().is_none());
    }

    #[test]
    fn control_blocks_protected_paths_and_secret_keys() {
        let mut manager = RemoteManager::new(true);
        let request = manager
            .request_session("operator", RemotePermission::Control)
            .unwrap();
        manager
            .approve(&request.id, RemotePermission::Control)
            .unwrap();

        assert!(manager.authorize_patch("settings.capture.dry_run").is_ok());
        assert!(manager
            .authorize_rpc("Control", "Start", &json!({}))
            .is_ok());
        for path in [
            "remote.enabled",
            "settings.remote.enabled",
            "safety.dry_run_default",
            "settings.safety.dry_run_default",
            "relay.allow_lan",
            "settings.relay.allow_lan",
            "settings.discord.token",
            "settings.presets[Default].discord.webhook_url",
            "settings.join.private_server_link",
        ] {
            assert!(
                manager.authorize_patch(path).is_err(),
                "expected block: {path}"
            );
        }
        assert!(manager
            .authorize_rpc(
                "Relay",
                "SetPolicy",
                &json!({ "path": "settings.safety.dry_run_default" })
            )
            .is_err());
        assert!(manager
            .authorize_rpc("System", "ResetSettings", &json!({}))
            .is_err());

        // Audit log captured allowed and blocked attempts.
        let audit = manager.audit_log();
        assert!(audit
            .iter()
            .any(|entry| entry.action == "session_requested"));
        assert!(audit.iter().any(|entry| entry.action == "session_approved"));
        assert!(audit.iter().any(|entry| entry.action == "patch_allowed"));
        assert!(audit
            .iter()
            .any(|entry| entry.action == "patch_blocked" && !entry.allowed));
        assert!(audit
            .iter()
            .any(|entry| entry.action == "rpc_blocked" && !entry.allowed));
    }

    #[test]
    fn audit_log_redacts_secret_strings() {
        let mut manager = RemoteManager::new(true);
        let request = manager
            .request_session(
                "guest https://discord.com/api/webhooks/123/abcdefSECRET",
                RemotePermission::View,
            )
            .unwrap();
        let audit = manager.audit_log();
        let serialized = serde_json::to_string(audit).unwrap();
        assert!(!serialized.contains("abcdefSECRET"));
        assert!(serialized.contains("[REDACTED]"));
        assert_eq!(
            request.guest,
            "guest https://discord.com/api/webhooks/123/abcdefSECRET"
        );
    }
}
