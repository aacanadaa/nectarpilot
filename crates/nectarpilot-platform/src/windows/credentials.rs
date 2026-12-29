//! Windows Credential Manager backed secret storage (`Cred*W`).
//!
//! Secrets are stored as generic credentials under `NectarPilot/<key>` with
//! `CRED_PERSIST_LOCAL_MACHINE` so Windows protects them with DPAPI. Nothing
//! is ever written to plaintext files.

use crate::error::PlatformError;
use crate::traits::{validate_credential_key, validate_credential_value, CredentialStore};
use crate::windows::to_wide;
use std::ffi::c_void;
use std::ptr;
use windows::core::{HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_NOT_FOUND, FILETIME};
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_FLAGS,
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
};

const DEFAULT_PREFIX: &str = "NectarPilot/";
const MAX_TARGET_NAME_BYTES: usize = 1024;

/// Credential vault wrapper using the Windows Credential Manager.
#[derive(Debug, Clone)]
pub struct WindowsCredentialStore {
    prefix: String,
}

impl Default for WindowsCredentialStore {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsCredentialStore {
    /// Create a store using the `NectarPilot/` credential target prefix.
    pub fn new() -> Self {
        Self {
            prefix: DEFAULT_PREFIX.to_owned(),
        }
    }

    /// Create a store with a custom prefix (a trailing `/` is ensured).
    pub fn with_prefix(prefix: impl Into<String>) -> Self {
        let mut prefix = prefix.into();
        if prefix.trim().is_empty() {
            prefix = DEFAULT_PREFIX.to_owned();
        } else if !prefix.ends_with('/') {
            prefix.push('/');
        }
        Self { prefix }
    }

    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    fn target_name(&self, key: &str) -> Result<String, PlatformError> {
        validate_credential_key(key)?;
        let target = format!("{}{}", self.prefix, key);
        if target.len() > MAX_TARGET_NAME_BYTES {
            return Err(PlatformError::Credentials(format!(
                "credential target name exceeds {MAX_TARGET_NAME_BYTES} bytes"
            )));
        }
        Ok(target)
    }
}

fn is_not_found(err: &windows::core::Error) -> bool {
    err.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0)
}

impl CredentialStore for WindowsCredentialStore {
    fn get_secret(&self, key: &str) -> Result<Option<String>, PlatformError> {
        let target = self.target_name(key)?;
        let target_wide = to_wide(&target);
        let mut credential: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: CredReadW writes an allocated credential that is freed with
        // CredFree; the target buffer is NUL-terminated and alive for the call.
        let read = unsafe {
            CredReadW(
                PCWSTR(target_wide.as_ptr()),
                CRED_TYPE_GENERIC,
                0,
                &mut credential,
            )
        };
        match read {
            Ok(()) => {}
            Err(err) if is_not_found(&err) => return Ok(None),
            Err(err) => {
                return Err(PlatformError::Credentials(format!(
                    "CredReadW failed for '{target}': {err}"
                )))
            }
        }
        if credential.is_null() {
            return Ok(None);
        }
        // SAFETY: credential is non-null and valid until CredFree below.
        let value = unsafe {
            let cred = &*credential;
            let bytes = if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize)
                    .to_vec()
            };
            CredFree(credential as *const c_void);
            bytes
        };
        String::from_utf8(value).map(Some).map_err(|_| {
            PlatformError::Credentials(format!("stored credential '{target}' is not valid UTF-8"))
        })
    }

    fn set_secret(&self, key: &str, value: &str) -> Result<(), PlatformError> {
        validate_credential_value(value)?;
        let target = self.target_name(key)?;
        let mut target_wide = to_wide(&target);
        let mut blob = value.as_bytes().to_vec();
        let blob_len = u32::try_from(blob.len()).map_err(|_| {
            PlatformError::Credentials(
                "secret value is too large for Credential Manager".to_owned(),
            )
        })?;
        let credential = CREDENTIALW {
            Flags: CRED_FLAGS(0),
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target_wide.as_mut_ptr()),
            Comment: PWSTR(ptr::null_mut()),
            LastWritten: FILETIME::default(),
            CredentialBlobSize: blob_len,
            CredentialBlob: if blob.is_empty() {
                ptr::null_mut()
            } else {
                blob.as_mut_ptr()
            },
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: ptr::null_mut(),
            TargetAlias: PWSTR(ptr::null_mut()),
            UserName: PWSTR(ptr::null_mut()),
        };
        // SAFETY: all pointers in CREDENTIALW point to buffers that outlive
        // the synchronous CredWriteW call.
        unsafe { CredWriteW(&credential, 0) }.map_err(|err| {
            PlatformError::Credentials(format!("CredWriteW failed for '{target}': {err}"))
        })
    }

    fn delete_secret(&self, key: &str) -> Result<(), PlatformError> {
        let target = self.target_name(key)?;
        let target_wide = to_wide(&target);
        // SAFETY: NUL-terminated target buffer alive for the call.
        let result = unsafe { CredDeleteW(PCWSTR(target_wide.as_ptr()), CRED_TYPE_GENERIC, 0) };
        match result {
            Ok(()) => Ok(()),
            Err(err) if is_not_found(&err) => Ok(()),
            Err(err) => Err(PlatformError::Credentials(format!(
                "CredDeleteW failed for '{target}': {err}"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traits::MAX_SECRET_VALUE_BYTES;

    #[test]
    fn prefix_and_target_names_are_normalized() {
        let store = WindowsCredentialStore::new();
        assert_eq!(store.prefix(), "NectarPilot/");
        assert_eq!(
            store.target_name("discord.token").unwrap(),
            "NectarPilot/discord.token"
        );

        let custom = WindowsCredentialStore::with_prefix("Custom");
        assert_eq!(custom.prefix(), "Custom/");
        assert_eq!(custom.target_name("relay/psk").unwrap(), "Custom/relay/psk");

        let empty = WindowsCredentialStore::with_prefix("   ");
        assert_eq!(empty.prefix(), "NectarPilot/");
    }

    #[test]
    fn validation_failures_never_reach_the_credential_vault() {
        let store = WindowsCredentialStore::new();
        assert!(matches!(
            store.get_secret(""),
            Err(PlatformError::Credentials(_))
        ));
        assert!(matches!(
            store.set_secret("bad key", "value"),
            Err(PlatformError::Credentials(_))
        ));
        assert!(matches!(
            store.set_secret("good.key", &"x".repeat(MAX_SECRET_VALUE_BYTES + 1)),
            Err(PlatformError::Credentials(_))
        ));
        assert!(matches!(
            store.set_secret("good.key", "nul\0byte"),
            Err(PlatformError::Credentials(_))
        ));
        assert!(matches!(
            store.delete_secret(""),
            Err(PlatformError::Credentials(_))
        ));
    }
}
