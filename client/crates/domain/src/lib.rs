pub mod input;
pub mod keycode;

pub use input::{
    map_normalized_to_virtual_desktop, viewport_to_normalized, DisplayTopology, MonitorGeometry,
    PointerButton, RemoteInputEvent, ScaleMode,
};
pub use keycode::{vk_to_evdev_keycode, vk_to_x11_keysym};

use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

/// Validated device identifier (4..=64 ASCII `[A-Za-z0-9_-]`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DeviceId(String);

impl DeviceId {
    pub fn new(value: impl Into<String>) -> Result<Self, DomainError> {
        let s = value.into();
        let len = s.len();
        if !(4..=64).contains(&len)
            || !s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(DomainError::InvalidDeviceId(s));
        }
        Ok(Self(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformKind {
    Linux,
    Windows,
    Android,
}

impl PlatformKind {
    pub fn current_target() -> Self {
        #[cfg(target_os = "android")]
        {
            Self::Android
        }
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(not(any(target_os = "android", target_os = "windows")))]
        {
            Self::Linux
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Windows => "windows",
            Self::Android => "android",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCapabilities {
    pub can_control: bool,
    pub can_host: bool,
    pub platform: PlatformKind,
}

impl DeviceCapabilities {
    /// Returns compile-time target capabilities. Android is strictly controller-only.
    pub fn for_current_target() -> Self {
        #[cfg(target_os = "android")]
        {
            Self {
                can_control: true,
                can_host: false,
                platform: PlatformKind::Android,
            }
        }
        #[cfg(not(target_os = "android"))]
        {
            Self {
                can_control: true,
                can_host: true,
                platform: PlatformKind::current_target(),
            }
        }
    }

    pub fn controller_only(platform: PlatformKind) -> Self {
        Self {
            can_control: true,
            can_host: false,
            platform,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionScope {
    ViewOnly,
    Control,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionRole {
    Controller,
    Host,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallDecision {
    AcceptViewOnly,
    AcceptControl,
    Reject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    UserEnded,
    Revoked,
    Timeout,
    PeerOffline,
    ProtocolError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionPath {
    Disconnected,
    NegotiatingDirect,
    Direct,
    FallbackToRelay,
    Relay,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionStatus {
    pub path: ConnectionPath,
    pub endpoint: Option<String>,
    pub fallback_reason: Option<String>,
    pub rtt_ms: Option<u32>,
    pub short_auth_code: Option<String>,
}

impl ConnectionStatus {
    pub fn disconnected() -> Self {
        Self {
            path: ConnectionPath::Disconnected,
            endpoint: None,
            fallback_reason: None,
            rtt_ms: None,
            short_auth_code: None,
        }
    }

    pub fn negotiating_direct() -> Self {
        Self {
            path: ConnectionPath::NegotiatingDirect,
            endpoint: None,
            fallback_reason: None,
            rtt_ms: None,
            short_auth_code: None,
        }
    }

    pub fn direct(endpoint: String, rtt_ms: Option<u32>, short_auth_code: Option<String>) -> Self {
        Self {
            path: ConnectionPath::Direct,
            endpoint: Some(endpoint),
            fallback_reason: None,
            rtt_ms,
            short_auth_code,
        }
    }

    pub fn fallback_to_relay(reason: String) -> Self {
        Self {
            path: ConnectionPath::FallbackToRelay,
            endpoint: None,
            fallback_reason: Some(reason),
            rtt_ms: None,
            short_auth_code: None,
        }
    }

    pub fn relay(
        endpoint: String,
        fallback_reason: Option<String>,
        rtt_ms: Option<u32>,
        short_auth_code: Option<String>,
    ) -> Self {
        Self {
            path: ConnectionPath::Relay,
            endpoint: Some(endpoint),
            fallback_reason,
            rtt_ms,
            short_auth_code,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SessionState {
    Idle,
    Calling {
        session_id: String,
        peer_id: DeviceId,
        requested_scope: SessionScope,
    },
    Incoming {
        session_id: String,
        peer_id: DeviceId,
        requested_scope: SessionScope,
    },
    Active {
        session_id: String,
        peer_id: DeviceId,
        role: SessionRole,
        granted_scope: SessionScope,
        input_enabled: bool,
    },
    Ended {
        session_id: String,
        peer_id: DeviceId,
        reason: EndReason,
    },
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DomainError {
    #[error("invalid device id: {0}")]
    InvalidDeviceId(String),
    #[error("invalid session id")]
    InvalidSessionId,
    #[error("device cannot act as host")]
    HostingNotSupported,
    #[error("device cannot act as controller")]
    ControlNotSupported,
    #[error("cannot call self")]
    SelfCallNotAllowed,
    #[error("session state does not allow this operation: expected {expected}")]
    InvalidState { expected: &'static str },
    #[error("session id mismatch: expected {expected}, got {actual}")]
    SessionMismatch { expected: String, actual: String },
    #[error("cannot escalate granted scope beyond requested scope")]
    ScopeEscalationForbidden,
}

/// Core 1-to-1 session state machine governing authorization and scope rules.
#[derive(Debug, Clone)]
pub struct SessionMachine {
    local_id: DeviceId,
    capabilities: DeviceCapabilities,
    state: SessionState,
}

impl SessionMachine {
    pub fn new(local_id: DeviceId, capabilities: DeviceCapabilities) -> Self {
        Self {
            local_id,
            capabilities,
            state: SessionState::Idle,
        }
    }

    pub fn local_id(&self) -> &DeviceId {
        &self.local_id
    }

    pub fn capabilities(&self) -> &DeviceCapabilities {
        &self.capabilities
    }

    pub fn state(&self) -> &SessionState {
        &self.state
    }

    /// Initiates an outbound call from this controller device.
    pub fn start_call(
        &mut self,
        session_id: impl Into<String>,
        peer_id: DeviceId,
        requested_scope: SessionScope,
    ) -> Result<&SessionState, DomainError> {
        if !self.capabilities.can_control {
            return Err(DomainError::ControlNotSupported);
        }
        if peer_id == self.local_id {
            return Err(DomainError::SelfCallNotAllowed);
        }
        if !matches!(self.state, SessionState::Idle) {
            return Err(DomainError::InvalidState { expected: "idle" });
        }
        let session_id = validate_session_id(session_id.into())?;
        self.state = SessionState::Calling {
            session_id,
            peer_id,
            requested_scope,
        };
        Ok(&self.state)
    }

    /// Receives an inbound call targeting this host device.
    pub fn receive_incoming_call(
        &mut self,
        session_id: impl Into<String>,
        caller_id: DeviceId,
        requested_scope: SessionScope,
    ) -> Result<&SessionState, DomainError> {
        if !self.capabilities.can_host {
            return Err(DomainError::HostingNotSupported);
        }
        if caller_id == self.local_id {
            return Err(DomainError::SelfCallNotAllowed);
        }
        if !matches!(self.state, SessionState::Idle) {
            return Err(DomainError::InvalidState { expected: "idle" });
        }
        let session_id = validate_session_id(session_id.into())?;
        self.state = SessionState::Incoming {
            session_id,
            peer_id: caller_id,
            requested_scope,
        };
        Ok(&self.state)
    }

    /// Accepts an incoming call on the host side with optional scope downgrade.
    pub fn accept_incoming(
        &mut self,
        session_id: &str,
        granted_scope: SessionScope,
    ) -> Result<&SessionState, DomainError> {
        if !self.capabilities.can_host {
            return Err(DomainError::HostingNotSupported);
        }
        let (expected_sid, peer_id, requested_scope) = match &self.state {
            SessionState::Incoming {
                session_id,
                peer_id,
                requested_scope,
            } => (session_id.clone(), peer_id.clone(), *requested_scope),
            _ => {
                return Err(DomainError::InvalidState {
                    expected: "incoming",
                })
            }
        };
        if expected_sid != session_id {
            return Err(DomainError::SessionMismatch {
                expected: expected_sid,
                actual: session_id.to_string(),
            });
        }
        if requested_scope == SessionScope::ViewOnly && granted_scope == SessionScope::Control {
            return Err(DomainError::ScopeEscalationForbidden);
        }
        self.state = SessionState::Active {
            session_id: expected_sid,
            peer_id,
            role: SessionRole::Host,
            granted_scope,
            input_enabled: granted_scope == SessionScope::Control,
        };
        Ok(&self.state)
    }

    /// Rejects an incoming call on the host side.
    pub fn reject_incoming(&mut self, session_id: &str) -> Result<&SessionState, DomainError> {
        let (expected_sid, peer_id) = match &self.state {
            SessionState::Incoming {
                session_id,
                peer_id,
                ..
            } => (session_id.clone(), peer_id.clone()),
            _ => {
                return Err(DomainError::InvalidState {
                    expected: "incoming",
                })
            }
        };
        if expected_sid != session_id {
            return Err(DomainError::SessionMismatch {
                expected: expected_sid,
                actual: session_id.to_string(),
            });
        }
        self.state = SessionState::Ended {
            session_id: expected_sid,
            peer_id,
            reason: EndReason::Revoked,
        };
        Ok(&self.state)
    }

    /// Applies the remote peer's response to an outbound call.
    pub fn apply_call_response(
        &mut self,
        session_id: &str,
        decision: CallDecision,
        granted_scope: Option<SessionScope>,
    ) -> Result<&SessionState, DomainError> {
        let (expected_sid, peer_id, requested_scope) = match &self.state {
            SessionState::Calling {
                session_id,
                peer_id,
                requested_scope,
            } => (session_id.clone(), peer_id.clone(), *requested_scope),
            _ => {
                return Err(DomainError::InvalidState {
                    expected: "calling",
                })
            }
        };
        if expected_sid != session_id {
            return Err(DomainError::SessionMismatch {
                expected: expected_sid,
                actual: session_id.to_string(),
            });
        }

        match decision {
            CallDecision::Reject => {
                self.state = SessionState::Ended {
                    session_id: expected_sid,
                    peer_id,
                    reason: EndReason::Revoked,
                };
            }
            CallDecision::AcceptViewOnly | CallDecision::AcceptControl => {
                let effective = match (decision, granted_scope) {
                    (CallDecision::AcceptViewOnly, _) => SessionScope::ViewOnly,
                    (CallDecision::AcceptControl, Some(SessionScope::ViewOnly)) => {
                        SessionScope::ViewOnly
                    }
                    (CallDecision::AcceptControl, _) => SessionScope::Control,
                    _ => unreachable!(),
                };
                if requested_scope == SessionScope::ViewOnly && effective == SessionScope::Control {
                    return Err(DomainError::ScopeEscalationForbidden);
                }
                self.state = SessionState::Active {
                    session_id: expected_sid,
                    peer_id,
                    role: SessionRole::Controller,
                    granted_scope: effective,
                    input_enabled: effective == SessionScope::Control,
                };
            }
        }
        Ok(&self.state)
    }

    /// Downgrades an active control session to view-only without ending the stream.
    pub fn revoke_control(&mut self) -> Result<&SessionState, DomainError> {
        match &mut self.state {
            SessionState::Active {
                granted_scope,
                input_enabled,
                ..
            } => {
                *granted_scope = SessionScope::ViewOnly;
                *input_enabled = false;
                Ok(&self.state)
            }
            _ => Err(DomainError::InvalidState { expected: "active" }),
        }
    }

    /// Returns true only when this endpoint is an active host with control & input enabled.
    pub fn is_input_authorized(&self) -> bool {
        matches!(
            self.state,
            SessionState::Active {
                role: SessionRole::Host,
                granted_scope: SessionScope::Control,
                input_enabled: true,
                ..
            }
        )
    }

    /// Ends any non-idle session (Calling, Incoming, or Active).
    pub fn end(&mut self, reason: EndReason) -> Result<&SessionState, DomainError> {
        let (session_id, peer_id) = match &self.state {
            SessionState::Calling {
                session_id,
                peer_id,
                ..
            }
            | SessionState::Incoming {
                session_id,
                peer_id,
                ..
            }
            | SessionState::Active {
                session_id,
                peer_id,
                ..
            } => (session_id.clone(), peer_id.clone()),
            SessionState::Idle | SessionState::Ended { .. } => {
                return Err(DomainError::InvalidState {
                    expected: "calling, incoming, or active",
                })
            }
        };
        self.state = SessionState::Ended {
            session_id,
            peer_id,
            reason,
        };
        Ok(&self.state)
    }

    /// Clears a finished session so a fresh call requires new approval.
    pub fn reset_to_idle(&mut self) -> Result<(), DomainError> {
        match self.state {
            SessionState::Ended { .. } | SessionState::Idle => {
                self.state = SessionState::Idle;
                Ok(())
            }
            _ => Err(DomainError::InvalidState {
                expected: "idle or ended",
            }),
        }
    }
}

fn validate_session_id(session_id: String) -> Result<String, DomainError> {
    if session_id.trim().is_empty() || session_id.len() > 64 {
        return Err(DomainError::InvalidSessionId);
    }
    Ok(session_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> DeviceId {
        DeviceId::new(s).expect("valid device id")
    }

    fn host_caps() -> DeviceCapabilities {
        DeviceCapabilities {
            can_control: true,
            can_host: true,
            platform: PlatformKind::Linux,
        }
    }

    #[test]
    fn validates_device_id_constraints() {
        assert!(DeviceId::new("abc").is_err());
        assert!(DeviceId::new("bad id").is_err());
        assert!(DeviceId::new("a".repeat(65)).is_err());
        assert!(DeviceId::new("desk_01-lin").is_ok());
    }

    #[test]
    fn android_controller_only_rejects_incoming_host_calls() {
        let mut machine = SessionMachine::new(
            id("android-01"),
            DeviceCapabilities::controller_only(PlatformKind::Android),
        );
        let err = machine
            .receive_incoming_call("sess-1", id("caller-01"), SessionScope::ViewOnly)
            .unwrap_err();
        assert_eq!(err, DomainError::HostingNotSupported);
        assert_eq!(machine.state(), &SessionState::Idle);
    }

    #[test]
    fn forbids_scope_escalation_on_accept_and_response() {
        let mut host = SessionMachine::new(id("host-01"), host_caps());
        host.receive_incoming_call("sess-1", id("ctrl-01"), SessionScope::ViewOnly)
            .unwrap();
        let err = host
            .accept_incoming("sess-1", SessionScope::Control)
            .unwrap_err();
        assert_eq!(err, DomainError::ScopeEscalationForbidden);

        let mut caller = SessionMachine::new(id("ctrl-01"), host_caps());
        caller
            .start_call("sess-2", id("host-01"), SessionScope::ViewOnly)
            .unwrap();
        let err = caller
            .apply_call_response(
                "sess-2",
                CallDecision::AcceptControl,
                Some(SessionScope::Control),
            )
            .unwrap_err();
        assert_eq!(err, DomainError::ScopeEscalationForbidden);
    }

    #[test]
    fn host_can_downgrade_control_request_to_view_only_and_revoke_later() {
        let mut host = SessionMachine::new(id("host-01"), host_caps());
        host.receive_incoming_call("sess-1", id("ctrl-01"), SessionScope::Control)
            .unwrap();
        host.accept_incoming("sess-1", SessionScope::Control)
            .unwrap();
        assert!(host.is_input_authorized());

        host.revoke_control().unwrap();
        assert!(!host.is_input_authorized());
        assert!(matches!(
            host.state(),
            SessionState::Active {
                granted_scope: SessionScope::ViewOnly,
                input_enabled: false,
                ..
            }
        ));
    }

    #[test]
    fn ended_session_requires_reset_and_new_approval() {
        let mut host = SessionMachine::new(id("host-01"), host_caps());
        host.receive_incoming_call("sess-1", id("ctrl-01"), SessionScope::Control)
            .unwrap();
        host.accept_incoming("sess-1", SessionScope::Control)
            .unwrap();
        host.end(EndReason::UserEnded).unwrap();
        assert!(!host.is_input_authorized());

        let err = host
            .receive_incoming_call("sess-2", id("ctrl-01"), SessionScope::ViewOnly)
            .unwrap_err();
        assert_eq!(err, DomainError::InvalidState { expected: "idle" });

        host.reset_to_idle().unwrap();
        host.receive_incoming_call("sess-2", id("ctrl-01"), SessionScope::ViewOnly)
            .unwrap();
        assert!(matches!(host.state(), SessionState::Incoming { .. }));
    }

    #[test]
    fn reject_and_mismatch_handling() {
        let mut host = SessionMachine::new(id("host-01"), host_caps());
        host.receive_incoming_call("sess-1", id("ctrl-01"), SessionScope::Control)
            .unwrap();
        assert_eq!(
            host.reject_incoming("wrong-id").unwrap_err(),
            DomainError::SessionMismatch {
                expected: "sess-1".to_string(),
                actual: "wrong-id".to_string(),
            }
        );
        host.reject_incoming("sess-1").unwrap();
        assert!(matches!(
            host.state(),
            SessionState::Ended {
                reason: EndReason::Revoked,
                ..
            }
        ));
    }

    #[test]
    fn connection_status_serialization_is_orthogonal_to_session_scope() {
        let direct = ConnectionStatus::direct(
            "192.168.1.42:45123".to_string(),
            Some(4),
            Some("A1B2-C3D4".to_string()),
        );
        let json = serde_json::to_string(&direct).unwrap();
        let parsed: ConnectionStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, direct);
        assert_eq!(parsed.path, ConnectionPath::Direct);

        let relay = ConnectionStatus::relay(
            "ws://127.0.0.1:18082/ws/relay/v1".to_string(),
            Some("direct_timeout".to_string()),
            Some(28),
            Some("A1B2-C3D4".to_string()),
        );
        assert_eq!(relay.path, ConnectionPath::Relay);
        assert_eq!(relay.fallback_reason.as_deref(), Some("direct_timeout"));

        let mut machine = SessionMachine::new(id("host-01"), host_caps());
        machine
            .receive_incoming_call("sess-1", id("ctrl-01"), SessionScope::ViewOnly)
            .unwrap();
        machine
            .accept_incoming("sess-1", SessionScope::ViewOnly)
            .unwrap();
        assert!(!machine.is_input_authorized());
    }
}
