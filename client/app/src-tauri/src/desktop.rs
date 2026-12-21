use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Desktop {
    Ready,
    Unavailable,
    Unknown,
}

impl Desktop {
    pub async fn probe() -> Self {
        for attempt in 0..2 {
            match tokio::time::timeout(Duration::from_millis(750), active()).await {
                Ok(Some(true)) => return Self::Ready,
                Ok(Some(false)) => return Self::Unavailable,
                _ if attempt == 0 => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                _ => {}
            }
        }
        Self::Unknown
    }

    // Manual approval is still possible on desktops without a session monitor.
    // Never keep a monitored session running after losing its state.
    pub fn can_continue(self, next: Self) -> bool {
        next == Self::Ready || (self == Self::Unknown && next == Self::Unknown)
    }
}

#[cfg(target_os = "linux")]
async fn active() -> Option<bool> {
    novadesk_platform_linux::session::desktop_active().await
}

#[cfg(windows)]
async fn active() -> Option<bool> {
    tokio::task::spawn_blocking(novadesk_platform_windows::session::desktop_active)
        .await
        .ok()
        .flatten()
}

#[cfg(not(any(windows, target_os = "linux")))]
async fn active() -> Option<bool> {
    None
}

use crate::config::{encode_hex, PersistedConfig};
use novadesk_domain::SessionState;
use novadesk_protocol::pb;
use tokio::sync::oneshot;

pub struct PendingCheck {
    pub session_id: String,
    pub probe_id: String,
    pub reply: oneshot::Sender<Result<String, String>>,
}

impl PendingCheck {
    pub fn matches(&self, message: &pb::DesktopReply) -> bool {
        self.probe_id == message.probe_id && self.session_id == message.session_id
    }
}

// A status reply can only suggest a new call. The normal call authorization
// and E2E handshake still run from scratch on both peers.
pub fn checked_status(
    cfg: &PersistedConfig,
    session: &SessionState,
    msg: &pb::DesktopReply,
) -> String {
    let SessionState::Ended {
        session_id,
        peer_id,
        ..
    } = session
    else {
        return "expired".into();
    };
    if session_id != &msg.session_id {
        return "expired".into();
    }
    if matches!(msg.state.as_str(), "offline" | "expired") {
        return msg.state.clone();
    }
    let pin = cfg.pinned_peers.get(peer_id.as_str());
    if msg.peer_public_key.len() != 32
        || pin.is_some_and(|k| *k != encode_hex(&msg.peer_public_key))
    {
        return "identity_changed".into();
    }
    if pin.is_none() && msg.state == "ready" {
        return "manual".into();
    }
    msg.state.clone()
}

#[cfg(test)]
mod tests {
    use super::Desktop::*;
    #[test]
    fn lock_and_loss_of_session_state_stop_sharing() {
        assert!(Ready.can_continue(Ready));
        assert!(!Ready.can_continue(Unavailable));
        assert!(!Ready.can_continue(Unknown));
        assert!(!Unknown.can_continue(Unavailable));
        assert!(Unknown.can_continue(Unknown));
        assert!(Unknown.can_continue(Ready));
    }

    #[test]
    fn resume_requires_current_session_and_matching_pin() {
        use super::*;
        use novadesk_domain::{DeviceId, EndReason};
        let mut cfg = PersistedConfig::default();
        let session = SessionState::Ended {
            session_id: "end".into(),
            peer_id: DeviceId::new("123456789").unwrap(),
            reason: EndReason::PeerOffline,
        };
        let mut msg = pb::DesktopReply {
            session_id: "end".into(),
            state: "ready".into(),
            peer_public_key: vec![7; 32],
            ..Default::default()
        };
        assert_eq!(checked_status(&cfg, &session, &msg), "manual");
        cfg.pinned_peers
            .insert("123456789".into(), encode_hex(&msg.peer_public_key));
        assert_eq!(checked_status(&cfg, &session, &msg), "ready");
        msg.peer_public_key[0] = 1;
        assert_eq!(checked_status(&cfg, &session, &msg), "identity_changed");
        msg.session_id = "old".into();
        assert_eq!(checked_status(&cfg, &session, &msg), "expired");
    }
}
