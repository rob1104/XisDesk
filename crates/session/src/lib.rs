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
}
