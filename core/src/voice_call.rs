//! Telegram one-to-one call lifecycle surface.
//!
//! Call media is deliberately gated on the official tgcalls backend. This
//! module owns only Telegram call state and RPCs; it never invents a media or
//! signaling protocol.

use std::collections::HashMap;
use std::sync::Mutex;

use grammers_client::tl;
use serde::Serialize;

use crate::error::UiError;
use crate::tg::Telegram;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum VoiceCallDirection { Incoming, Outgoing }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum VoiceCallState { Ringing, Connecting, Active, Ending, Ended, Failed }

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceCallSnapshot {
    pub call_id: i64,
    pub peer_id: i64,
    pub direction: VoiceCallDirection,
    pub state: VoiceCallState,
    pub muted: bool,
    pub started_at: Option<i64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum VoiceCallEvent {
    Changed { call: VoiceCallSnapshot },
    BackendStatus { available: bool, reason: Option<String> },
    Signaling { call_id: i64, data: Vec<u8> },
}

#[derive(Clone, Debug)]
struct CallRecord { access_hash: i64, snapshot: VoiceCallSnapshot }

/// Per-session call bookkeeping. The worker should own one manager and feed
/// every `updatePhoneCall` and `updatePhoneCallSignalingData` to it.
#[derive(Default)]
pub struct VoiceCallManager { calls: Mutex<HashMap<i64, CallRecord>> }

impl VoiceCallManager {
    pub fn backend_status() -> (bool, Option<String>) {
        (false, Some("official tgcalls bridge and Linux audio device module are unavailable".into()))
    }

    /// Starts no network call while a usable media backend is absent. This
    /// avoids ringing a peer from a client that cannot complete the call.
    pub async fn start_outgoing(&self, _tg: &Telegram, _peer_id: i64) -> Result<VoiceCallSnapshot, UiError> {
        Err(UiError::new("CALL_BACKEND_UNAVAILABLE", Self::backend_status().1.unwrap_or_default()))
    }

    /// Accepting requires validated Telegram DH and the official engine. Until
    /// both are present this fails closed and does not invoke phone.acceptCall.
    pub async fn accept(&self, _tg: &Telegram, call_id: i64) -> Result<VoiceCallSnapshot, UiError> {
        let _ = self.get(call_id)?;
        Err(UiError::new("CALL_BACKEND_UNAVAILABLE", Self::backend_status().1.unwrap_or_default()))
    }

    pub async fn reject(&self, tg: &Telegram, call_id: i64) -> Result<VoiceCallSnapshot, UiError> {
        self.discard(tg, call_id, tl::enums::PhoneCallDiscardReason::Missed).await
    }

    pub async fn hangup(&self, tg: &Telegram, call_id: i64) -> Result<VoiceCallSnapshot, UiError> {
        self.discard(tg, call_id, tl::enums::PhoneCallDiscardReason::Hangup).await
    }

    pub fn set_muted(&self, call_id: i64, muted: bool) -> Result<VoiceCallSnapshot, UiError> {
        let mut calls = self.calls.lock().map_err(UiError::internal)?;
        let record = calls.get_mut(&call_id).ok_or_else(|| UiError::new("CALL_ID_INVALID", "call is no longer available"))?;
        record.snapshot.muted = muted;
        Ok(record.snapshot.clone())
    }

    pub fn ingest_call_update(&self, update: tl::enums::PhoneCall) -> Result<Option<VoiceCallEvent>, UiError> {
        use tl::enums::PhoneCall as P;
        match update {
            P::Requested(call) => {
                let snap = VoiceCallSnapshot { call_id: call.id, peer_id: call.admin_id, direction: VoiceCallDirection::Incoming, state: VoiceCallState::Ringing, muted: false, started_at: None, error: None };
                let mut calls = self.calls.lock().map_err(UiError::internal)?;
                if calls.contains_key(&call.id) { return Ok(None); }
                calls.insert(call.id, CallRecord { access_hash: call.access_hash, snapshot: snap.clone() });
                Ok(Some(VoiceCallEvent::Changed { call: snap }))
            }
            P::Waiting(call) => {
                let snap = VoiceCallSnapshot { call_id: call.id, peer_id: call.participant_id, direction: VoiceCallDirection::Outgoing, state: VoiceCallState::Ringing, muted: false, started_at: None, error: None };
                let mut calls = self.calls.lock().map_err(UiError::internal)?;
                if calls.contains_key(&call.id) { return Ok(None); }
                calls.insert(call.id, CallRecord { access_hash: call.access_hash, snapshot: snap.clone() });
                Ok(Some(VoiceCallEvent::Changed { call: snap }))
            }
            P::Accepted(call) => self.change(call.id, VoiceCallState::Connecting, None),
            P::Call(call) => self.change(call.id, VoiceCallState::Failed, Some("call media backend or DH verification is unavailable".into())),
            P::Discarded(call) => {
                let mut calls = self.calls.lock().map_err(UiError::internal)?;
                let Some(mut record) = calls.remove(&call.id) else { return Ok(None); };
                record.snapshot.state = VoiceCallState::Ended;
                Ok(Some(VoiceCallEvent::Changed { call: record.snapshot }))
            }
            P::Empty(_) => Ok(None),
        }
    }

    pub fn signaling_event(&self, call_id: i64, data: Vec<u8>) -> Result<Option<VoiceCallEvent>, UiError> {
        if !self.calls.lock().map_err(UiError::internal)?.get(&call_id).is_some_and(|r| r.snapshot.state == VoiceCallState::Active) { return Ok(None); }
        Ok(Some(VoiceCallEvent::Signaling { call_id, data }))
    }

    /// Relays bytes without interpreting or reframing them, and only after
    /// the engine has reported an active, verified call.
    pub async fn send_signaling(&self, tg: &Telegram, call_id: i64, data: Vec<u8>) -> Result<(), UiError> {
        if data.is_empty() || data.len() > 4096 { return Err(UiError::new("CALL_SIGNALING_INVALID", "signaling packet size is invalid")); }
        let record = self.get(call_id)?;
        if record.snapshot.state != VoiceCallState::Active {
            return Err(UiError::new("CALL_NOT_ACTIVE", "signaling is only allowed for an active verified call"));
        }
        let handles = tg.handles().await?;
        let request = tl::functions::phone::SendSignalingData {
            peer: tl::types::InputPhoneCall { id: call_id, access_hash: record.access_hash }.into(), data,
        };
        let _: bool = handles.client.invoke(&request).await?;
        Ok(())
    }

    fn change(&self, call_id: i64, state: VoiceCallState, error: Option<String>) -> Result<Option<VoiceCallEvent>, UiError> {
        let mut calls = self.calls.lock().map_err(UiError::internal)?;
        let Some(record) = calls.get_mut(&call_id) else { return Ok(None); };
        if record.snapshot.state == state && record.snapshot.error == error { return Ok(None); }
        record.snapshot.state = state;
        record.snapshot.error = error;
        Ok(Some(VoiceCallEvent::Changed { call: record.snapshot.clone() }))
    }

    fn get(&self, call_id: i64) -> Result<CallRecord, UiError> {
        self.calls.lock().map_err(UiError::internal)?.get(&call_id).cloned().ok_or_else(|| UiError::new("CALL_ID_INVALID", "call is no longer available"))
    }

    async fn discard(&self, tg: &Telegram, call_id: i64, reason: tl::enums::PhoneCallDiscardReason) -> Result<VoiceCallSnapshot, UiError> {
        let record = self.get(call_id)?;
        let handles = tg.handles().await?;
        let request = tl::functions::phone::DiscardCall {
            video: false,
            peer: tl::types::InputPhoneCall { id: call_id, access_hash: record.access_hash }.into(),
            duration: 0,
            reason,
            connection_id: 0,
        };
        let _: tl::enums::Updates = handles.client.invoke(&request).await?;
        let mut calls = self.calls.lock().map_err(UiError::internal)?;
        let record = calls.get_mut(&call_id).ok_or_else(|| UiError::new("CALL_ID_INVALID", "call ended while discarding"))?;
        record.snapshot.state = VoiceCallState::Ended;
        Ok(record.snapshot.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn incoming(state: VoiceCallState) -> CallRecord {
        CallRecord { access_hash: 9, snapshot: VoiceCallSnapshot {
            call_id: 42, peer_id: 7, direction: VoiceCallDirection::Incoming,
            state, muted: false, started_at: None, error: None,
        } }
    }

    #[test]
    fn lifecycle_deduplicates_updates_and_cleans_up_remote_end() {
        let manager = VoiceCallManager::default();
        manager.calls.lock().unwrap().insert(42, incoming(VoiceCallState::Ringing));
        assert!(manager.change(42, VoiceCallState::Connecting, None).unwrap().is_some());
        assert!(manager.change(42, VoiceCallState::Connecting, None).unwrap().is_none());
        manager.calls.lock().unwrap().remove(&42);
        assert!(manager.change(42, VoiceCallState::Ended, None).unwrap().is_none());
    }

    #[test]
    fn signaling_is_forwarded_as_opaque_bytes_only_for_known_calls() {
        let manager = VoiceCallManager::default();
        assert!(manager.signaling_event(42, vec![0, 1, 255]).unwrap().is_none());
        manager.calls.lock().unwrap().insert(42, incoming(VoiceCallState::Active));
        match manager.signaling_event(42, vec![0, 1, 255]).unwrap().unwrap() {
            VoiceCallEvent::Signaling { call_id, data } => {
                assert_eq!(call_id, 42);
                assert_eq!(data, [0, 1, 255]);
            }
            _ => panic!("expected opaque signaling event"),
        }
    }

    #[test]
    fn terminal_media_handshake_fails_closed() {
        let manager = VoiceCallManager::default();
        manager.calls.lock().unwrap().insert(42, incoming(VoiceCallState::Connecting));
        let event = manager.change(42, VoiceCallState::Failed, Some("verification unavailable".into())).unwrap().unwrap();
        assert!(matches!(event, VoiceCallEvent::Changed { call } if call.state == VoiceCallState::Failed && call.error.is_some()));
    }
}

