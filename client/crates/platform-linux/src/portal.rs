use novadesk_domain::SessionScope;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopEnvironment {
    Gnome,
    Kde,
    Other,
}

impl DesktopEnvironment {
    pub fn from_xdg_desktop(raw: Option<&str>) -> Self {
        let lower = raw.unwrap_or("").to_ascii_lowercase();
        if lower.contains("gnome") {
            Self::Gnome
        } else if lower.contains("kde") || lower.contains("plasma") {
            Self::Kde
        } else {
            Self::Other
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortalInterface {
    ScreenCast,
    RemoteDesktop,
}

impl PortalInterface {
    pub fn for_scope(scope: SessionScope) -> Self {
        match scope {
            SessionScope::ViewOnly => Self::ScreenCast,
            SessionScope::Control => Self::RemoteDesktop,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RestoreTokenKey {
    pub local_user: String,
    pub desktop_env: DesktopEnvironment,
    pub interface: PortalInterface,
}

impl RestoreTokenKey {
    pub fn new(
        local_user: impl Into<String>,
        desktop_env: DesktopEnvironment,
        scope: SessionScope,
    ) -> Self {
        Self {
            local_user: local_user.into(),
            desktop_env,
            interface: PortalInterface::for_scope(scope),
        }
    }
}

pub trait RestoreTokenStore {
    fn get(&self, key: &RestoreTokenKey) -> Option<String>;
    fn put(&mut self, key: RestoreTokenKey, token: String) -> Result<(), String>;
    fn remove(&mut self, key: &RestoreTokenKey) -> Result<(), String>;
    fn clear_all(&mut self) -> Result<(), String>;
}

#[derive(Debug, Default)]
pub struct InMemoryRestoreTokenStore {
    tokens: HashMap<RestoreTokenKey, String>,
}

impl RestoreTokenStore for InMemoryRestoreTokenStore {
    fn get(&self, key: &RestoreTokenKey) -> Option<String> {
        self.tokens.get(key).cloned()
    }

    fn put(&mut self, key: RestoreTokenKey, token: String) -> Result<(), String> {
        self.tokens.insert(key, token);
        Ok(())
    }

    fn remove(&mut self, key: &RestoreTokenKey) -> Result<(), String> {
        self.tokens.remove(key);
        Ok(())
    }

    fn clear_all(&mut self) -> Result<(), String> {
        self.tokens.clear();
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct StoredEntry {
    key: RestoreTokenKey,
    token: String,
}

/// File-backed restore token store with restrictive Unix permissions (`0600`).
pub struct FileRestoreTokenStore {
    path: PathBuf,
    entries: HashMap<RestoreTokenKey, String>,
}

impl FileRestoreTokenStore {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let mut entries = HashMap::new();
        if path.exists() {
            let raw = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            if !raw.trim().is_empty() {
                let list: Vec<StoredEntry> =
                    serde_json::from_str(&raw).map_err(|e| e.to_string())?;
                for item in list {
                    entries.insert(item.key, item.token);
                }
            }
        }
        Ok(Self { path, entries })
    }

    fn flush(&self) -> Result<(), String> {
        use std::io::Write;
        use std::sync::atomic::{AtomicU64, Ordering};
        static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let list: Vec<StoredEntry> = self
            .entries
            .iter()
            .map(|(k, v)| StoredEntry {
                key: k.clone(),
                token: v.clone(),
            })
            .collect();
        let json = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = self
            .path
            .with_extension(format!("json.tmp.{}.{seq}", std::process::id()));
        let mut opts = std::fs::OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp).map_err(|e| e.to_string())?;
        let write_res = (|| -> std::io::Result<()> {
            file.write_all(json.as_bytes())?;
            file.write_all(b"\n")?;
            file.sync_all()
        })();
        drop(file);
        if let Err(e) = write_res {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.to_string());
        }
        std::fs::rename(&tmp, &self.path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })?;
        Ok(())
    }
}

impl RestoreTokenStore for FileRestoreTokenStore {
    fn get(&self, key: &RestoreTokenKey) -> Option<String> {
        self.entries.get(key).cloned()
    }

    fn put(&mut self, key: RestoreTokenKey, token: String) -> Result<(), String> {
        self.entries.insert(key, token);
        self.flush()
    }

    fn remove(&mut self, key: &RestoreTokenKey) -> Result<(), String> {
        self.entries.remove(key);
        self.flush()
    }

    fn clear_all(&mut self) -> Result<(), String> {
        self.entries.clear();
        self.flush()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalGrant {
    pub pipewire_node_id: u32,
    pub granted_scope: SessionScope,
    pub new_restore_token: Option<String>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PortalError {
    #[error("user cancelled portal screen selection")]
    Cancelled,
    #[error("saved portal restore token was invalid or expired")]
    InvalidRestoreToken,
    #[error("system revoked portal session")]
    SystemRevoked,
    #[error("portal backend error: {0}")]
    Backend(String),
}

pub trait WaylandPortalClient {
    fn start_session(
        &mut self,
        interface: PortalInterface,
        requested_scope: SessionScope,
        restore_token: Option<&str>,
        remember_selection: bool,
    ) -> Result<PortalGrant, PortalError>;
}

pub struct WaylandPortalManager<C, S> {
    client: C,
    store: S,
    active_grant: Option<PortalGrant>,
}

impl<C: WaylandPortalClient, S: RestoreTokenStore> WaylandPortalManager<C, S> {
    pub fn new(client: C, store: S) -> Self {
        Self {
            client,
            store,
            active_grant: None,
        }
    }

    pub fn active_grant(&self) -> Option<&PortalGrant> {
        self.active_grant.as_ref()
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    /// Starts a Wayland Portal session AFTER local user approval of the remote call.
    /// Restoring a screen selection never auto-accepts incoming calls.
    pub fn authorize_session(
        &mut self,
        key: &RestoreTokenKey,
        requested_scope: SessionScope,
        remember_selection: bool,
    ) -> Result<PortalGrant, PortalError> {
        let saved = self.store.get(key);
        let grant = match self.client.start_session(
            key.interface,
            requested_scope,
            saved.as_deref(),
            remember_selection,
        ) {
            Ok(g) => g,
            Err(PortalError::InvalidRestoreToken) => {
                // Saved token became invalid -> purge it and prompt fresh selection once
                let _ = self.store.remove(key);
                self.client.start_session(
                    key.interface,
                    requested_scope,
                    None,
                    remember_selection,
                )?
            }
            Err(err) => return Err(err),
        };

        // Clamp granted scope if Portal granted view-only despite control request
        let effective_scope = match (requested_scope, grant.granted_scope) {
            (SessionScope::ViewOnly, _) => SessionScope::ViewOnly,
            (SessionScope::Control, granted) => granted,
        };
        let normalized = PortalGrant {
            pipewire_node_id: grant.pipewire_node_id,
            granted_scope: effective_scope,
            new_restore_token: grant.new_restore_token.clone(),
        };

        // Always rotate restore token when system issues a replacement
        if remember_selection {
            if let Some(new_tok) = &normalized.new_restore_token {
                self.store
                    .put(key.clone(), new_tok.clone())
                    .map_err(PortalError::Backend)?;
            }
        }
        self.active_grant = Some(normalized.clone());
        Ok(normalized)
    }

    pub fn handle_system_revoked(&mut self) {
        self.active_grant = None;
    }

    pub fn clear_saved_choice(&mut self, key: &RestoreTokenKey) -> Result<(), PortalError> {
        self.store.remove(key).map_err(PortalError::Backend)
    }

    pub fn clear_all_saved_choices(&mut self) -> Result<(), PortalError> {
        self.store.clear_all().map_err(PortalError::Backend)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockPortal {
        next_outcomes: Vec<Result<PortalGrant, PortalError>>,
        seen_tokens: Vec<Option<String>>,
    }

    impl WaylandPortalClient for MockPortal {
        fn start_session(
            &mut self,
            _interface: PortalInterface,
            _requested_scope: SessionScope,
            restore_token: Option<&str>,
            _remember_selection: bool,
        ) -> Result<PortalGrant, PortalError> {
            self.seen_tokens
                .push(restore_token.map(ToString::to_string));
            self.next_outcomes.remove(0)
        }
    }

    #[test]
    fn gnome_and_kde_first_select_remember_rotate_and_reselect_on_invalid() {
        for env in [DesktopEnvironment::Gnome, DesktopEnvironment::Kde] {
            let key = RestoreTokenKey::new("alice", env, SessionScope::Control);
            assert_eq!(key.interface, PortalInterface::RemoteDesktop);

            let portal = MockPortal {
                next_outcomes: vec![
                    // 1. First-time selection issues tok-1
                    Ok(PortalGrant {
                        pipewire_node_id: 42,
                        granted_scope: SessionScope::Control,
                        new_restore_token: Some("tok-1".to_string()),
                    }),
                    // 2. Restore with tok-1 succeeds and rotates to tok-2
                    Ok(PortalGrant {
                        pipewire_node_id: 42,
                        granted_scope: SessionScope::Control,
                        new_restore_token: Some("tok-2".to_string()),
                    }),
                    // 3. Restoring tok-2 fails as expired -> manager clears tok-2 & prompts fresh selection -> tok-3
                    Err(PortalError::InvalidRestoreToken),
                    Ok(PortalGrant {
                        pipewire_node_id: 43,
                        granted_scope: SessionScope::Control,
                        new_restore_token: Some("tok-3".to_string()),
                    }),
                ],
                seen_tokens: Vec::new(),
            };

            let mut mgr = WaylandPortalManager::new(portal, InMemoryRestoreTokenStore::default());
            let g1 = mgr
                .authorize_session(&key, SessionScope::Control, true)
                .unwrap();
            assert_eq!(g1.pipewire_node_id, 42);
            assert_eq!(mgr.store().get(&key).as_deref(), Some("tok-1"));

            let _g2 = mgr
                .authorize_session(&key, SessionScope::Control, true)
                .unwrap();
            assert_eq!(mgr.store().get(&key).as_deref(), Some("tok-2"));

            let g3 = mgr
                .authorize_session(&key, SessionScope::Control, true)
                .unwrap();
            assert_eq!(g3.pipewire_node_id, 43);
            assert_eq!(mgr.store().get(&key).as_deref(), Some("tok-3"));

            // Clear choice works
            mgr.clear_saved_choice(&key).unwrap();
            assert!(mgr.store().get(&key).is_none());
        }
    }

    #[test]
    fn portal_cancel_partial_view_only_and_system_revocation() {
        let key_view =
            RestoreTokenKey::new("bob", DesktopEnvironment::Gnome, SessionScope::ViewOnly);
        assert_eq!(key_view.interface, PortalInterface::ScreenCast);

        // Cancel returns Cancelled and stores nothing
        let cancel_portal = MockPortal {
            next_outcomes: vec![Err(PortalError::Cancelled)],
            seen_tokens: Vec::new(),
        };
        let mut mgr_cancel =
            WaylandPortalManager::new(cancel_portal, InMemoryRestoreTokenStore::default());
        assert_eq!(
            mgr_cancel
                .authorize_session(&key_view, SessionScope::ViewOnly, true)
                .unwrap_err(),
            PortalError::Cancelled
        );
        assert!(mgr_cancel.active_grant().is_none());

        // Partial grant: requested Control, Portal returned ViewOnly -> control disabled, revoke clears grant
        let key_ctrl = RestoreTokenKey::new("bob", DesktopEnvironment::Kde, SessionScope::Control);
        let partial_portal = MockPortal {
            next_outcomes: vec![Ok(PortalGrant {
                pipewire_node_id: 7,
                granted_scope: SessionScope::ViewOnly,
                new_restore_token: None,
            })],
            seen_tokens: Vec::new(),
        };
        let mut mgr_partial =
            WaylandPortalManager::new(partial_portal, InMemoryRestoreTokenStore::default());
        let g = mgr_partial
            .authorize_session(&key_ctrl, SessionScope::Control, false)
            .unwrap();
        assert_eq!(g.granted_scope, SessionScope::ViewOnly);
        assert!(mgr_partial.active_grant().is_some());

        mgr_partial.handle_system_revoked();
        assert!(mgr_partial.active_grant().is_none());
    }
}
