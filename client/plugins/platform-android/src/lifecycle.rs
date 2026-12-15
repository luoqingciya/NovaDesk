use novadesk_domain::RemoteInputEvent;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppLifecycleState {
    #[default]
    Foreground,
    Background,
    Disconnected,
    Reconnecting,
}

#[derive(Debug, Clone)]
pub struct AndroidLifecycleManager {
    state: AppLifecycleState,
    reconnect_attempt: u32,
    max_reconnect_attempts: u32,
    decoder_paused: bool,
}

impl Default for AndroidLifecycleManager {
    fn default() -> Self {
        Self::new(5)
    }
}

impl AndroidLifecycleManager {
    pub fn new(max_reconnect_attempts: u32) -> Self {
        Self {
            state: AppLifecycleState::Foreground,
            reconnect_attempt: 0,
            max_reconnect_attempts,
            decoder_paused: false,
        }
    }

    pub fn state(&self) -> AppLifecycleState {
        self.state
    }

    pub fn reconnect_attempt(&self) -> u32 {
        self.reconnect_attempt
    }

    pub fn is_decoder_paused(&self) -> bool {
        self.decoder_paused
    }

    /// Transitions the Android client to background, pauses decoding, and emits `ReleaseAll`
    /// so no held keys or touch drag remain stuck on the remote desktop host.
    pub fn on_background(&mut self) -> Vec<RemoteInputEvent> {
        self.state = AppLifecycleState::Background;
        self.decoder_paused = true;
        vec![RemoteInputEvent::ReleaseAll]
    }

    pub fn on_foreground(&mut self) {
        self.state = AppLifecycleState::Foreground;
        self.decoder_paused = false;
    }

    /// Computes bounded exponential backoff (`250ms`..=`4000ms`) up to `max_reconnect_attempts`.
    pub fn on_network_lost(&mut self) -> Option<Duration> {
        if self.reconnect_attempt >= self.max_reconnect_attempts {
            self.state = AppLifecycleState::Disconnected;
            return None;
        }
        self.reconnect_attempt += 1;
        self.state = AppLifecycleState::Reconnecting;
        let shift = (self.reconnect_attempt - 1).min(4);
        let delay_ms = (250u64 << shift).min(4000);
        Some(Duration::from_millis(delay_ms))
    }

    pub fn on_reconnected(&mut self) {
        self.reconnect_attempt = 0;
        self.state = AppLifecycleState::Foreground;
        self.decoder_paused = false;
    }
}
