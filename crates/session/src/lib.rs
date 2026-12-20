//! Máquina de estados y metadatos de sesión remota de XisDesk.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;
use xisdesk_network::TransportKind;

pub type Result<T> = std::result::Result<T, SessionError>;

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("transición de sesión inválida: de {from:?} a {to:?}")]
    InvalidTransition {
        from: SessionState,
        to: SessionState,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Idle,
    Authenticating,
    Signaling,
    Authorizing,
    NegotiatingTransport,
    Handshaking,
    Active,
    Reconnecting,
    Closing,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub session_id: Uuid,
    pub peer_device_id: String,
    pub state: SessionState,
    pub transport: Option<TransportKind>,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
}

impl SessionInfo {
    pub fn new(peer_device_id: String) -> Self {
        Self {
            session_id: Uuid::now_v7(),
            peer_device_id,
            state: SessionState::Idle,
            transport: None,
            started_at: Utc::now(),
            ended_at: None,
        }
    }

    pub fn transition_to(&mut self, next: SessionState) -> Result<()> {
        if !is_valid_transition(self.state, next) {
            return Err(SessionError::InvalidTransition {
                from: self.state,
                to: next,
            });
        }
        self.state = next;
        if next == SessionState::Closed {
            self.ended_at = Some(Utc::now());
        }
        Ok(())
    }
}

pub fn is_valid_transition(from: SessionState, to: SessionState) -> bool {
    use SessionState::*;
    matches!(
        (from, to),
        (Idle, Authenticating)
            | (Authenticating, Signaling)
            | (Signaling, Authorizing)
            | (Authorizing, NegotiatingTransport)
            | (NegotiatingTransport, Handshaking)
            | (Handshaking, Active)
            | (Active, Reconnecting)
            | (Reconnecting, Active)
            | (Reconnecting, Closing)
            | (Active, Closing)
            | (
                Authenticating | Signaling | Authorizing | NegotiatingTransport | Handshaking,
                Closing
            )
            | (Closing, Closed)
    )
}

/// Política de reconexión automática con backoff exponencial acotado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconnectPolicy {
    pub max_attempts: u32,
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
}

impl Default for ReconnectPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 5,
            base_delay_ms: 1_000,
            max_delay_ms: 30_000,
        }
    }
}

impl ReconnectPolicy {
    /// Devuelve el retraso en ms para el intento `attempt` (1-indexed),
    /// o `None` si se agotó `max_attempts`.
    pub fn next_delay_ms(&self, attempt: u32) -> Option<u64> {
        if attempt == 0 || attempt > self.max_attempts {
            return None;
        }
        let exp = attempt.saturating_sub(1).min(16);
        let factor = 1u64.checked_shl(exp).unwrap_or(u64::MAX);
        let delay = self.base_delay_ms.saturating_mul(factor);
        Some(delay.min(self.max_delay_ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_lifecycle_reaches_closed() -> Result<()> {
        let mut session = SessionInfo::new("482910374".to_string());
        for state in [
            SessionState::Authenticating,
            SessionState::Signaling,
            SessionState::Authorizing,
            SessionState::NegotiatingTransport,
            SessionState::Handshaking,
            SessionState::Active,
            SessionState::Reconnecting,
            SessionState::Active,
            SessionState::Closing,
            SessionState::Closed,
        ] {
            session.transition_to(state)?;
        }
        assert!(session.ended_at.is_some());
        Ok(())
    }

    #[test]
    fn rejects_skipping_authorization() {
        let mut session = SessionInfo::new("482910374".to_string());
        assert!(session.transition_to(SessionState::Active).is_err());
    }

    #[test]
    fn reconnect_policy_backoff_is_bounded() {
        let policy = ReconnectPolicy {
            max_attempts: 4,
            base_delay_ms: 500,
            max_delay_ms: 1_500,
        };
        assert_eq!(policy.next_delay_ms(0), None);
        assert_eq!(policy.next_delay_ms(1), Some(500));
        assert_eq!(policy.next_delay_ms(2), Some(1_000));
        assert_eq!(policy.next_delay_ms(3), Some(1_500));
        assert_eq!(policy.next_delay_ms(4), Some(1_500));
        assert_eq!(policy.next_delay_ms(5), None);
    }
}
