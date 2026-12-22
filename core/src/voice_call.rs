//! Telegram one-to-one call lifecycle surface.
//!
//! Call media is deliberately gated on the official tgcalls backend. This
//! module owns only Telegram call state and RPCs; it never invents a media or
//! signaling protocol.

use std::collections::HashMap;
use std::sync::Mutex;

use futures_util::future::BoxFuture;
use grammers_client::tl;
#[cfg(feature = "voip-engine-api")]
use openssl::bn::{BigNum, BigNumContext};
use serde::Serialize;
use zeroize::Zeroize;

use crate::error::UiError;
use crate::tg::Telegram;

#[cfg(feature = "voip-engine-api")]
const TG_CALL_PROTOCOL_VERSIONS: &[&str] = &["10.0.0", "11.0.0"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum VoiceCallDirection {
    Incoming,
    Outgoing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum VoiceCallState {
    Ringing,
    Connecting,
    Active,
    Ending,
    Ended,
    Failed,
}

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
    /// Public human-comparable digest: SHA256(shared key || caller g_a).
    /// This is never the key itself.
    pub verification_code: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum VoiceCallEvent {
    Changed {
        call: VoiceCallSnapshot,
    },
    BackendStatus {
        available: bool,
        reason: Option<String>,
    },
    AudioLevel {
        call_id: i64,
        level: f32,
    },
}

struct CallRecord {
    access_hash: i64,
    snapshot: VoiceCallSnapshot,
    #[cfg(feature = "voip-engine-api")]
    protocol: Option<tl::types::PhoneCallProtocol>,
    #[cfg(feature = "voip-engine-api")]
    expected_ga_hash: Option<[u8; 32]>,
    #[cfg(feature = "voip-engine-api")]
    dh: Option<std::sync::Arc<Mutex<DhExchange>>>,
    key: Option<[u8; 256]>,
    verified: bool,
}

impl Drop for CallRecord {
    fn drop(&mut self) {
        if let Some(key) = &mut self.key {
            key.zeroize();
        }
    }
}

/// Telegram's call DH values use a 2048-bit safe prime and 256-byte big-endian
/// public values. `secret` is generated locally and OpenSSL marks it for
/// constant-time modular exponentiation.
#[cfg(feature = "voip-engine-api")]
struct DhExchange {
    p: BigNum,
    secret: BigNum,
    public: [u8; 256],
}

#[cfg(feature = "voip-engine-api")]
impl Drop for DhExchange {
    fn drop(&mut self) {
        self.secret.clear();
    }
}

#[cfg(feature = "voip-engine-api")]
impl DhExchange {
    fn from_server(p_bytes: &[u8], generator: i32, server_random: &[u8]) -> Result<Self, UiError> {
        let p = BigNum::from_slice(p_bytes).map_err(UiError::internal)?;
        if p_bytes.len() != 256 || !p.is_bit_set(2047) || p.num_bits() != 2048 {
            return Err(UiError::new(
                "CALL_DH_INVALID",
                "Telegram DH prime is not a 2048-bit value",
            ));
        }
        if !(2..=7).contains(&generator) {
            return Err(UiError::new(
                "CALL_DH_INVALID",
                "Telegram DH generator is outside the supported range",
            ));
        }
        let p_big = num_bigint::BigUint::from_bytes_be(p_bytes);
        if !grammers_crypto::check_dh_prime(&p_big, generator).map_err(UiError::internal)? {
            return Err(UiError::new(
                "CALL_DH_INVALID",
                "Telegram DH prime/generator failed safe-prime validation",
            ));
        }
        let mut ctx = BigNumContext::new().map_err(UiError::internal)?;

        // Mix server-provided entropy with a fresh local CSPRNG sample; never
        // use the untrusted server bytes as an exponent directly.
        let mut local = [0u8; 256];
        openssl::rand::rand_priv_bytes(&mut local).map_err(UiError::internal)?;
        // Exponent 2..p-2. The 256-bit CSPRNG entropy is sufficient and this
        // operation prevents edge values while avoiding secret-dependent loops.
        let mut range = BigNum::new().map_err(UiError::internal)?;
        let three = BigNum::from_u32(3).map_err(UiError::internal)?;
        range.checked_sub(&p, &three).map_err(UiError::internal)?;
        let mut mixed = [0u8; 256];
        for (block_index, block) in mixed.chunks_exact_mut(32).enumerate() {
            let counter = (block_index as u32).to_be_bytes();
            let mut input = Vec::with_capacity(server_random.len() + local.len() + counter.len());
            input.extend_from_slice(server_random);
            input.extend_from_slice(&local);
            input.extend_from_slice(&counter);
            let digest = ring::digest::digest(&ring::digest::SHA256, &input);
            input.zeroize();
            for (index, (out, mask)) in block.iter_mut().zip(digest.as_ref()).enumerate() {
                *out = local[block_index * 32 + index] ^ mask;
            }
        }
        local.zeroize();
        let mut reduced = BigNum::new().map_err(UiError::internal)?;
        let mut candidate = BigNum::from_slice(&mixed).map_err(UiError::internal)?;
        mixed.zeroize();
        reduced
            .nnmod(&candidate, &range, &mut ctx)
            .map_err(UiError::internal)?;
        candidate.clear();
        reduced.add_word(2).map_err(UiError::internal)?;
        let mut secret = reduced;
        secret.set_const_time();
        let g = BigNum::from_u32(generator as u32).map_err(UiError::internal)?;
        let mut public_bn = BigNum::new().map_err(UiError::internal)?;
        public_bn
            .mod_exp(&g, &secret, &p, &mut ctx)
            .map_err(UiError::internal)?;
        let public: [u8; 256] = public_bn
            .to_vec_padded(256)
            .map_err(UiError::internal)?
            .try_into()
            .map_err(|_| UiError::new("CALL_DH_INVALID", "DH public value has invalid length"))?;
        validate_public(&public, &p)?;
        Ok(Self { p, secret, public })
    }

    fn shared_key(&self, remote: &[u8]) -> Result<[u8; 256], UiError> {
        validate_public(remote, &self.p)?;
        let remote_bn = BigNum::from_slice(remote).map_err(UiError::internal)?;
        let mut ctx = BigNumContext::new().map_err(UiError::internal)?;
        let mut key = BigNum::new().map_err(UiError::internal)?;
        key.mod_exp(&remote_bn, &self.secret, &self.p, &mut ctx)
            .map_err(UiError::internal)?;
        let result: [u8; 256] = key
            .to_vec_padded(256)
            .map_err(UiError::internal)?
            .try_into()
            .map_err(|_| UiError::new("CALL_DH_INVALID", "DH key has invalid length"))?;
        Ok(result)
    }
}

#[cfg(feature = "voip-engine-api")]
fn validate_public(value: &[u8], p: &BigNum) -> Result<(), UiError> {
    if value.len() != 256 {
        return Err(UiError::new(
            "CALL_DH_INVALID",
            "DH public value must be 256 bytes",
        ));
    }
    let value_bn = BigNum::from_slice(value).map_err(UiError::internal)?;
    let one = BigNum::from_u32(1).map_err(UiError::internal)?;
    let one_for_shift = BigNum::from_u32(1).map_err(UiError::internal)?;
    let mut two_1984 = BigNum::new().map_err(UiError::internal)?;
    two_1984
        .lshift(&one_for_shift, 1984)
        .map_err(UiError::internal)?;
    let mut upper = BigNum::new().map_err(UiError::internal)?;
    upper.checked_sub(p, &two_1984).map_err(UiError::internal)?;
    if value_bn.ucmp(&one) != std::cmp::Ordering::Greater
        || value_bn.ucmp(&upper) != std::cmp::Ordering::Less
    {
        return Err(UiError::new(
            "CALL_DH_INVALID",
            "DH public value is outside Telegram's accepted interval",
        ));
    }
    Ok(())
}

#[cfg(feature = "voip-engine-api")]
fn key_fingerprint(key: &[u8; 256]) -> Result<i64, UiError> {
    let digest = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, key);
    let bytes: [u8; 8] = digest.as_ref()[12..20]
        .try_into()
        .expect("SHA-1 tail length");
    Ok(i64::from_le_bytes(bytes))
}

#[cfg(feature = "voip-engine-api")]
fn verification_code(key: &[u8; 256], caller_ga: &[u8]) -> String {
    let mut bytes = Vec::with_capacity(key.len() + caller_ga.len());
    bytes.extend_from_slice(key);
    bytes.extend_from_slice(caller_ga);
    let digest = ring::digest::digest(&ring::digest::SHA256, &bytes);
    bytes.zeroize();
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(feature = "voip-engine-api")]
fn verify_commitment(public_a: &[u8], expected_hash: &[u8]) -> Result<(), UiError> {
    let digest = ring::digest::digest(&ring::digest::SHA256, public_a);
    if openssl::memcmp::eq(digest.as_ref(), expected_hash) {
        Ok(())
    } else {
        Err(UiError::new(
            "CALL_DH_INVALID",
            "caller DH commitment did not match",
        ))
    }
}

#[cfg(feature = "voip-engine-api")]
fn make_engine_config(
    call: &tl::types::PhoneCall,
    key: &[u8; 256],
    direction: VoiceCallDirection,
) -> Result<voip_engine::CallConfig, UiError> {
    use voip_engine::{Endpoint, EndpointKind, RtcServer};
    let mut endpoints = Vec::new();
    let mut rtc_servers = Vec::new();
    for connection in &call.connections {
        let tl::enums::PhoneConnection::Webrtc(connection) = connection else {
            continue;
        };
        if !(1..=u16::MAX as i32).contains(&connection.port)
            || (connection.ip.is_empty() && connection.ipv6.is_empty())
        {
            return Err(UiError::new(
                "CALL_CONNECTIONS_INVALID",
                "Telegram returned an invalid WebRTC endpoint",
            ));
        }
        let port = connection.port as u16;
        let kind = if connection.turn {
            EndpointKind::UdpRelay
        } else {
            EndpointKind::Inet
        };
        // phoneConnectionWebrtc does not carry a peerTag; tgcalls' public
        // Endpoint default is sixteen zero bytes for these API endpoints.
        endpoints.push(Endpoint {
            id: connection.id,
            ipv4: connection.ip.clone(),
            ipv6: connection.ipv6.clone(),
            port,
            kind,
            peer_tag: [0; 16],
        });
        if connection.stun || connection.turn {
            rtc_servers.push(RtcServer {
                host: if !connection.ip.is_empty() {
                    connection.ip.clone()
                } else {
                    connection.ipv6.clone()
                },
                port,
                username: connection.username.clone(),
                password: connection.password.clone(),
                is_turn: connection.turn,
                is_tcp: false,
            });
        }
    }
    if endpoints.is_empty() {
        return Err(UiError::new(
            "CALL_CONNECTIONS_INVALID",
            "Telegram returned no usable WebRTC endpoint",
        ));
    }
    let protocol = protocol_value(call.protocol.clone());
    let version = protocol
        .library_versions
        .into_iter()
        .find(|v| TG_CALL_PROTOCOL_VERSIONS.contains(&v.as_str()))
        .ok_or_else(|| {
            UiError::new(
                "CALL_PROTOCOL_UNSUPPORTED",
                "no common tgcalls protocol version",
            )
        })?;
    Ok(voip_engine::CallConfig {
        encryption_key: *key,
        outgoing: direction == VoiceCallDirection::Outgoing,
        endpoints,
        rtc_servers,
        enable_p2p: call.p2p_allowed,
        version,
    })
}

#[cfg(feature = "voip-engine-api")]
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn schedule_timeout(
    client: grammers_client::Client,
    ui: std::sync::Arc<crate::updates::UiSink>,
    calls: std::sync::Arc<Mutex<HashMap<i64, CallRecord>>>,
    #[cfg(feature = "voip-engine-api")] engines: std::sync::Arc<
        Mutex<HashMap<i64, std::sync::mpsc::Sender<EngineCommand>>>,
    >,
    call_id: i64,
    access_hash: i64,
) {
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        let snapshot = {
            let Ok(mut all) = calls.lock() else {
                return;
            };
            if all.get(&call_id).is_some_and(|record| {
                matches!(
                    record.snapshot.state,
                    VoiceCallState::Active | VoiceCallState::Ended | VoiceCallState::Failed
                )
            }) {
                return;
            }
            let Some(mut record) = all.remove(&call_id) else {
                return;
            };
            record.snapshot.state = VoiceCallState::Ended;
            record.snapshot.error = Some("call timed out".into());
            record.snapshot.clone()
        };
        #[cfg(feature = "voip-engine-api")]
        stop_engine(&engines, call_id);
        let request = tl::functions::phone::DiscardCall {
            video: false,
            peer: tl::types::InputPhoneCall {
                id: call_id,
                access_hash,
            }
            .into(),
            duration: 0,
            reason: tl::enums::PhoneCallDiscardReason::Missed,
            connection_id: 0,
        };
        let _: Result<tl::enums::Updates, _> = client.invoke(&request).await;
        ui.voice_call_event(VoiceCallEvent::Changed { call: snapshot });
    });
}

#[cfg(feature = "voip-engine-api")]
async fn discard_after_engine_failure(
    client: grammers_client::Client,
    call_id: i64,
    access_hash: i64,
) {
    let request = tl::functions::phone::DiscardCall {
        video: false,
        peer: tl::types::InputPhoneCall {
            id: call_id,
            access_hash,
        }
        .into(),
        duration: 0,
        reason: tl::enums::PhoneCallDiscardReason::Disconnect,
        connection_id: 0,
    };
    let _: Result<tl::enums::Updates, _> = client.invoke(&request).await;
}

#[cfg(feature = "voip-engine-api")]
fn local_protocol() -> tl::types::PhoneCallProtocol {
    tl::types::PhoneCallProtocol {
        udp_p2p: true,
        udp_reflector: true,
        min_layer: 65,
        max_layer: 92,
        library_versions: TG_CALL_PROTOCOL_VERSIONS
            .iter()
            .map(|v| (*v).to_owned())
            .collect(),
    }
}

#[cfg(feature = "voip-engine-api")]
fn protocol_compatible(protocol: &tl::types::PhoneCallProtocol) -> bool {
    protocol
        .library_versions
        .iter()
        .any(|v| TG_CALL_PROTOCOL_VERSIONS.contains(&v.as_str()))
}

#[cfg(feature = "voip-engine-api")]
fn protocol_value(protocol: tl::enums::PhoneCallProtocol) -> tl::types::PhoneCallProtocol {
    match protocol {
        tl::enums::PhoneCallProtocol::Protocol(value) => value,
    }
}

#[cfg(feature = "voip-engine-api")]
async fn get_dh(client: &grammers_client::Client) -> Result<DhExchange, UiError> {
    let config: tl::enums::messages::DhConfig = client
        .invoke(&tl::functions::messages::GetDhConfig {
            version: 0,
            random_length: 256,
        })
        .await?;
    let tl::enums::messages::DhConfig::Config(config) = config else {
        return Err(UiError::new(
            "CALL_DH_INVALID",
            "Telegram returned unchanged DH config without a local cached prime",
        ));
    };
    DhExchange::from_server(&config.p, config.g, &config.random)
}

/// Per-session call bookkeeping. The worker should own one manager and feed
/// every `updatePhoneCall` and `updatePhoneCallSignalingData` to it.
#[cfg(feature = "voip-engine-api")]
enum EngineCommand {
    Signaling(Vec<u8>),
    Mute(bool),
    Stop(std::sync::mpsc::SyncSender<()>),
}

#[cfg(feature = "voip-engine-api")]
const MAX_ENGINE_EVENTS_PER_TICK: usize = 32;

#[cfg(feature = "voip-engine-api")]
fn stop_engine(
    engines: &std::sync::Arc<Mutex<HashMap<i64, std::sync::mpsc::Sender<EngineCommand>>>>,
    call_id: i64,
) {
    if let Ok(mut all) = engines.lock() {
        if let Some(engine) = all.remove(&call_id) {
            let (done_tx, done_rx) = std::sync::mpsc::sync_channel(0);
            if engine.send(EngineCommand::Stop(done_tx)).is_ok() {
                // Native shutdown waits for tgcalls to finish and release its
                // ADM. Acknowledge only after that cleanup has completed.
                let _ = done_rx.recv();
            }
        }
    }
}

#[derive(Default)]
pub struct VoiceCallManager {
    calls: std::sync::Arc<Mutex<HashMap<i64, CallRecord>>>,
    #[cfg(feature = "voip-engine-api")]
    engines: std::sync::Arc<Mutex<HashMap<i64, std::sync::mpsc::Sender<EngineCommand>>>>,
}

impl VoiceCallManager {
    pub fn backend_status() -> (bool, Option<String>) {
        #[cfg(feature = "voip-engine-api")]
        {
            let status = voip_engine::backend_status();
            (status.available, status.reason)
        }
        #[cfg(not(feature = "voip-engine-api"))]
        {
            (
                false,
                Some("official tgcalls bridge was not compiled".into()),
            )
        }
    }

    /// Generates and validates the Telegram DH commitment before issuing
    /// phone.requestCall. Requests are rejected if the official media backend
    /// is not compiled, so the peer is never rung by a media-less client.
    #[cfg(feature = "voip-engine-api")]
    pub async fn start_outgoing(
        &self,
        tg: &Telegram,
        peer_id: i64,
    ) -> Result<VoiceCallSnapshot, UiError> {
        let (available, reason) = Self::backend_status();
        if !available {
            return Err(UiError::new(
                "CALL_BACKEND_UNAVAILABLE",
                reason.unwrap_or_default(),
            ));
        }
        let handles = tg.handles().await?;
        let dh = get_dh(&handles.client).await?;
        let ga_hash = ring::digest::digest(&ring::digest::SHA256, &dh.public);
        let peer = crate::chats::resolve_peer(&handles, peer_id).await?;
        let user_id = tl::enums::InputUser::from(peer);
        if !matches!(
            user_id,
            tl::enums::InputUser::User(_) | tl::enums::InputUser::UserSelf
        ) {
            return Err(UiError::new(
                "PEER_INVALID",
                "voice calls are only supported for users",
            ));
        }
        let mut random = [0u8; 4];
        openssl::rand::rand_priv_bytes(&mut random).map_err(UiError::internal)?;
        let protocol = local_protocol();
        let response: tl::enums::phone::PhoneCall = handles
            .client
            .invoke(&tl::functions::phone::RequestCall {
                video: false,
                user_id,
                random_id: i32::from_ne_bytes(random),
                g_a_hash: ga_hash.as_ref().to_vec(),
                protocol: protocol.clone().into(),
            })
            .await?;
        let tl::enums::phone::PhoneCall::Call(response) = response;
        let tl::enums::PhoneCall::Waiting(call) = response.phone_call else {
            return Err(UiError::new(
                "CALL_PROTOCOL_INVALID",
                "Telegram did not return a waiting call",
            ));
        };
        let snapshot = VoiceCallSnapshot {
            call_id: call.id,
            peer_id,
            direction: VoiceCallDirection::Outgoing,
            state: VoiceCallState::Ringing,
            muted: false,
            started_at: None,
            error: None,
            verification_code: None,
        };
        self.calls.lock().map_err(UiError::internal)?.insert(
            call.id,
            CallRecord {
                access_hash: call.access_hash,
                snapshot: snapshot.clone(),
                protocol: Some(protocol.into()),
                expected_ga_hash: None,
                dh: Some(std::sync::Arc::new(Mutex::new(dh))),
                key: None,
                verified: false,
            },
        );
        schedule_timeout(
            handles.client.clone(),
            std::sync::Arc::clone(&tg.ui),
            std::sync::Arc::clone(&self.calls),
            #[cfg(feature = "voip-engine-api")]
            std::sync::Arc::clone(&self.engines),
            call.id,
            call.access_hash,
        );
        Ok(snapshot)
    }

    #[cfg(not(feature = "voip-engine-api"))]
    pub async fn start_outgoing(
        &self,
        _tg: &Telegram,
        _peer_id: i64,
    ) -> Result<VoiceCallSnapshot, UiError> {
        Err(UiError::new(
            "CALL_BACKEND_UNAVAILABLE",
            "official tgcalls bridge was not compiled",
        ))
    }

    /// Accepting requires validated Telegram DH and the official engine. Until
    /// both are present this fails closed and does not invoke phone.acceptCall.
    #[cfg(feature = "voip-engine-api")]
    pub async fn accept(&self, tg: &Telegram, call_id: i64) -> Result<VoiceCallSnapshot, UiError> {
        let (available, reason) = Self::backend_status();
        if !available {
            return Err(UiError::new(
                "CALL_BACKEND_UNAVAILABLE",
                reason.unwrap_or_default(),
            ));
        }
        let (access_hash, expected_hash, remote_protocol) = {
            let calls = self.calls.lock().map_err(UiError::internal)?;
            let record = calls
                .get(&call_id)
                .ok_or_else(|| UiError::new("CALL_ID_INVALID", "call is no longer available"))?;
            (
                record.access_hash,
                record.expected_ga_hash.ok_or_else(|| {
                    UiError::new("CALL_STATE_INVALID", "incoming DH commitment is missing")
                })?,
                record.protocol.clone().ok_or_else(|| {
                    UiError::new("CALL_PROTOCOL_INVALID", "incoming protocol is missing")
                })?,
            )
        };
        if !protocol_compatible(&remote_protocol) {
            return Err(UiError::new(
                "CALL_PROTOCOL_UNSUPPORTED",
                "caller does not advertise an interoperable tgcalls version",
            ));
        }
        let handles = tg.handles().await?;
        let dh = get_dh(&handles.client).await?;
        let protocol = local_protocol();
        let response: tl::enums::phone::PhoneCall = handles
            .client
            .invoke(&tl::functions::phone::AcceptCall {
                peer: tl::types::InputPhoneCall {
                    id: call_id,
                    access_hash,
                }
                .into(),
                g_b: dh.public.to_vec(),
                protocol: protocol.clone().into(),
            })
            .await?;
        let tl::enums::phone::PhoneCall::Call(response) = response;
        if !matches!(response.phone_call, tl::enums::PhoneCall::Accepted(_)) {
            return Err(UiError::new(
                "CALL_PROTOCOL_INVALID",
                "Telegram did not return an accepted call",
            ));
        }
        let mut calls = self.calls.lock().map_err(UiError::internal)?;
        let record = calls
            .get_mut(&call_id)
            .ok_or_else(|| UiError::new("CALL_ID_INVALID", "call ended while accepting"))?;
        record.protocol = Some(protocol);
        record.dh = Some(std::sync::Arc::new(Mutex::new(dh)));
        record.snapshot.state = VoiceCallState::Connecting;
        let _ = expected_hash;
        Ok(record.snapshot.clone())
    }

    #[cfg(not(feature = "voip-engine-api"))]
    pub async fn accept(
        &self,
        _tg: &Telegram,
        _call_id: i64,
    ) -> Result<VoiceCallSnapshot, UiError> {
        Err(UiError::new(
            "CALL_BACKEND_UNAVAILABLE",
            "official tgcalls bridge was not compiled",
        ))
    }

    pub async fn reject(&self, tg: &Telegram, call_id: i64) -> Result<VoiceCallSnapshot, UiError> {
        self.discard(tg, call_id, tl::enums::PhoneCallDiscardReason::Missed)
            .await
    }

    pub async fn hangup(&self, tg: &Telegram, call_id: i64) -> Result<VoiceCallSnapshot, UiError> {
        self.discard(tg, call_id, tl::enums::PhoneCallDiscardReason::Hangup)
            .await
    }

    pub fn set_muted(&self, call_id: i64, muted: bool) -> Result<VoiceCallSnapshot, UiError> {
        #[cfg(not(feature = "voip-engine-api"))]
        {
            let _ = (call_id, muted);
            return Err(UiError::new(
                "CALL_BACKEND_UNAVAILABLE",
                "official tgcalls bridge was not compiled",
            ));
        }
        #[cfg(feature = "voip-engine-api")]
        {
            let mut calls = self.calls.lock().map_err(UiError::internal)?;
            let record = calls
                .get_mut(&call_id)
                .ok_or_else(|| UiError::new("CALL_ID_INVALID", "call is no longer available"))?;
            if record.snapshot.state != VoiceCallState::Active {
                return Err(UiError::new(
                    "CALL_NOT_ACTIVE",
                    "mute is only available after tgcalls is established",
                ));
            }
            let engines = self.engines.lock().map_err(UiError::internal)?;
            engines
                .get(&call_id)
                .ok_or_else(|| {
                    UiError::new(
                        "CALL_ENGINE_UNAVAILABLE",
                        "call engine is no longer available",
                    )
                })?
                .send(EngineCommand::Mute(muted))
                .map_err(UiError::internal)?;
            record.snapshot.muted = muted;
            Ok(record.snapshot.clone())
        }
    }

    pub fn ingest_call_update<'a>(
        &'a self,
        client: &'a grammers_client::Client,
        ui: std::sync::Arc<crate::updates::UiSink>,
        update: tl::enums::PhoneCall,
    ) -> BoxFuture<'a, Result<Option<VoiceCallEvent>, UiError>> {
        Box::pin(async move {
            use tl::enums::PhoneCall as P;
            match update {
                P::Requested(call) => {
                    #[cfg(feature = "voip-engine-api")]
                    let protocol: tl::types::PhoneCallProtocol = call.protocol.into();
                    #[cfg(feature = "voip-engine-api")]
                    if !protocol_compatible(&protocol) {
                        return Err(UiError::new(
                            "CALL_PROTOCOL_UNSUPPORTED",
                            "caller does not advertise an interoperable tgcalls version",
                        ));
                    }
                    let snap = VoiceCallSnapshot {
                        call_id: call.id,
                        peer_id: call.admin_id,
                        direction: VoiceCallDirection::Incoming,
                        state: VoiceCallState::Ringing,
                        muted: false,
                        started_at: None,
                        error: None,
                        verification_code: None,
                    };
                    let mut calls = self.calls.lock().map_err(UiError::internal)?;
                    if calls.contains_key(&call.id) {
                        return Ok(None);
                    }
                    #[cfg(feature = "voip-engine-api")]
                    let expected_ga_hash: [u8; 32] =
                        call.g_a_hash.as_slice().try_into().map_err(|_| {
                            UiError::new("CALL_DH_INVALID", "caller commitment has invalid length")
                        })?;
                    calls.insert(
                        call.id,
                        CallRecord {
                            access_hash: call.access_hash,
                            snapshot: snap.clone(),
                            #[cfg(feature = "voip-engine-api")]
                            protocol: Some(protocol),
                            #[cfg(feature = "voip-engine-api")]
                            expected_ga_hash: Some(expected_ga_hash),
                            #[cfg(feature = "voip-engine-api")]
                            dh: None,
                            key: None,
                            verified: false,
                        },
                    );
                    drop(calls);
                    schedule_timeout(
                        client.clone(),
                        std::sync::Arc::clone(&ui),
                        std::sync::Arc::clone(&self.calls),
                        #[cfg(feature = "voip-engine-api")]
                        std::sync::Arc::clone(&self.engines),
                        call.id,
                        call.access_hash,
                    );
                    Ok(Some(VoiceCallEvent::Changed { call: snap }))
                }
                P::Waiting(call) => {
                    let snap = VoiceCallSnapshot {
                        call_id: call.id,
                        peer_id: call.participant_id,
                        direction: VoiceCallDirection::Outgoing,
                        state: VoiceCallState::Ringing,
                        muted: false,
                        started_at: None,
                        error: None,
                        verification_code: None,
                    };
                    let mut calls = self.calls.lock().map_err(UiError::internal)?;
                    if calls.contains_key(&call.id) {
                        return Ok(None);
                    }
                    calls.insert(
                        call.id,
                        CallRecord {
                            access_hash: call.access_hash,
                            snapshot: snap.clone(),
                            #[cfg(feature = "voip-engine-api")]
                            protocol: Some(call.protocol.into()),
                            #[cfg(feature = "voip-engine-api")]
                            expected_ga_hash: None,
                            #[cfg(feature = "voip-engine-api")]
                            dh: None,
                            key: None,
                            verified: false,
                        },
                    );
                    Ok(Some(VoiceCallEvent::Changed { call: snap }))
                }
                P::Accepted(call) => self.finish_caller_handshake(client, ui, call).await,
                P::Call(call) => self.finish_callee_handshake(client, ui, call).await,
                P::Discarded(call) => {
                    #[cfg(feature = "voip-engine-api")]
                    stop_engine(&self.engines, call.id);
                    let mut calls = self.calls.lock().map_err(UiError::internal)?;
                    let Some(mut record) = calls.remove(&call.id) else {
                        return Ok(None);
                    };
                    record.snapshot.state = VoiceCallState::Ended;
                    Ok(Some(VoiceCallEvent::Changed {
                        call: record.snapshot.clone(),
                    }))
                }
                P::Empty(_) => Ok(None),
            }
        })
    }

    #[cfg(feature = "voip-engine-api")]
    async fn finish_caller_handshake(
        &self,
        client: &grammers_client::Client,
        ui: std::sync::Arc<crate::updates::UiSink>,
        accepted: tl::types::PhoneCallAccepted,
    ) -> Result<Option<VoiceCallEvent>, UiError> {
        let (access_hash, exchange, protocol) = {
            let calls = self.calls.lock().map_err(UiError::internal)?;
            let Some(record) = calls.get(&accepted.id) else {
                return Ok(None);
            };
            if record.snapshot.state != VoiceCallState::Ringing {
                return Ok(None);
            }
            let Some(exchange) = record.dh.clone() else {
                return Err(UiError::new(
                    "CALL_DH_INVALID",
                    "caller private DH state is missing",
                ));
            };
            let Some(protocol) = record.protocol.clone() else {
                return Err(UiError::new(
                    "CALL_PROTOCOL_INVALID",
                    "call protocol is missing",
                ));
            };
            (record.access_hash, exchange, protocol)
        };
        if !protocol_compatible(&protocol_value(accepted.protocol.clone())) {
            return Err(UiError::new(
                "CALL_PROTOCOL_UNSUPPORTED",
                "callee does not advertise an interoperable tgcalls version",
            ));
        }
        let mut key = exchange
            .lock()
            .map_err(UiError::internal)?
            .shared_key(&accepted.g_b)?;
        let fingerprint = key_fingerprint(&key)?;
        let request = tl::functions::phone::ConfirmCall {
            peer: tl::types::InputPhoneCall {
                id: accepted.id,
                access_hash,
            }
            .into(),
            g_a: exchange.lock().map_err(UiError::internal)?.public.to_vec(),
            key_fingerprint: fingerprint,
            protocol: protocol.clone().into(),
        };
        let response: tl::enums::phone::PhoneCall = client.invoke(&request).await?;
        let tl::enums::phone::PhoneCall::Call(response) = response;
        let tl::enums::PhoneCall::Call(call) = response.phone_call else {
            key.zeroize();
            return Err(UiError::new(
                "CALL_PROTOCOL_INVALID",
                "confirmation did not return a final call",
            ));
        };
        if call.key_fingerprint != fingerprint {
            key.zeroize();
            return Err(UiError::new(
                "CALL_DH_INVALID",
                "Telegram confirmation key fingerprint mismatch",
            ));
        }
        let caller_ga = exchange.lock().map_err(UiError::internal)?.public.to_vec();
        let event = self.install_verified_call(
            client.clone(),
            ui,
            &call,
            key,
            &caller_ga,
            VoiceCallDirection::Outgoing,
        )?;
        Ok(Some(event))
    }

    #[cfg(not(feature = "voip-engine-api"))]
    async fn finish_caller_handshake(
        &self,
        _client: &grammers_client::Client,
        _ui: std::sync::Arc<crate::updates::UiSink>,
        _accepted: tl::types::PhoneCallAccepted,
    ) -> Result<Option<VoiceCallEvent>, UiError> {
        Err(UiError::new(
            "CALL_BACKEND_UNAVAILABLE",
            "official tgcalls bridge was not compiled",
        ))
    }

    #[cfg(feature = "voip-engine-api")]
    async fn finish_callee_handshake(
        &self,
        client: &grammers_client::Client,
        ui: std::sync::Arc<crate::updates::UiSink>,
        call: tl::types::PhoneCall,
    ) -> Result<Option<VoiceCallEvent>, UiError> {
        let (dh, expected_hash) = {
            let calls = self.calls.lock().map_err(UiError::internal)?;
            let Some(record) = calls.get(&call.id) else {
                return Ok(None);
            };
            if record.verified {
                return Ok(None);
            }
            let Some(dh) = record.dh.clone() else {
                return Err(UiError::new(
                    "CALL_DH_INVALID",
                    "callee private DH state is missing",
                ));
            };
            let Some(expected) = record.expected_ga_hash else {
                return Err(UiError::new(
                    "CALL_DH_INVALID",
                    "callee commitment is missing",
                ));
            };
            (dh, expected)
        };
        verify_commitment(&call.g_a_or_b, &expected_hash)?;
        let mut key = dh
            .lock()
            .map_err(UiError::internal)?
            .shared_key(&call.g_a_or_b)?;
        if key_fingerprint(&key)? != call.key_fingerprint {
            key.zeroize();
            return Err(UiError::new(
                "CALL_DH_INVALID",
                "Telegram key fingerprint mismatch",
            ));
        }
        let event = self.install_verified_call(
            client.clone(),
            ui,
            &call,
            key,
            &call.g_a_or_b,
            VoiceCallDirection::Incoming,
        )?;
        Ok(Some(event))
    }

    #[cfg(not(feature = "voip-engine-api"))]
    async fn finish_callee_handshake(
        &self,
        _client: &grammers_client::Client,
        _ui: std::sync::Arc<crate::updates::UiSink>,
        _call: tl::types::PhoneCall,
    ) -> Result<Option<VoiceCallEvent>, UiError> {
        Err(UiError::new(
            "CALL_BACKEND_UNAVAILABLE",
            "official tgcalls bridge was not compiled",
        ))
    }

    #[cfg(feature = "voip-engine-api")]
    fn install_verified_call(
        &self,
        client: grammers_client::Client,
        ui: std::sync::Arc<crate::updates::UiSink>,
        call: &tl::types::PhoneCall,
        mut key: [u8; 256],
        caller_ga: &[u8],
        direction: VoiceCallDirection,
    ) -> Result<VoiceCallEvent, UiError> {
        if !protocol_compatible(&protocol_value(call.protocol.clone())) {
            key.zeroize();
            return Err(UiError::new(
                "CALL_PROTOCOL_UNSUPPORTED",
                "peer and local tgcalls versions do not overlap",
            ));
        }
        let engine_config = match make_engine_config(call, &key, direction) {
            Ok(config) => config,
            Err(error) => {
                key.zeroize();
                return Err(error);
            }
        };
        let mut calls = self.calls.lock().map_err(UiError::internal)?;
        let Some(record) = calls.get_mut(&call.id) else {
            key.zeroize();
            return Err(UiError::new(
                "CALL_ID_INVALID",
                "call ended during DH negotiation",
            ));
        };
        if record.verified {
            key.zeroize();
            return Err(UiError::new(
                "CALL_REPLAY",
                "final call update was already processed",
            ));
        }
        record.access_hash = call.access_hash;
        record.key = Some(key);
        record.verified = true;
        record.expected_ga_hash = None;
        let _dh = record.dh.take();
        record.snapshot.verification_code = Some(verification_code(
            record.key.as_ref().expect("just stored"),
            caller_ga,
        ));
        record.snapshot.direction = direction;
        record.snapshot.state = VoiceCallState::Connecting;
        let snapshot = record.snapshot.clone();
        drop(calls);
        self.start_engine_thread(
            call.id,
            call.access_hash,
            engine_config,
            client,
            ui,
            snapshot.clone(),
        )?;
        if let Some(record) = self
            .calls
            .lock()
            .map_err(UiError::internal)?
            .get_mut(&call.id)
        {
            if let Some(secret) = &mut record.key {
                secret.zeroize();
            }
            record.key = None;
        }
        Ok(VoiceCallEvent::Changed { call: snapshot })
    }

    #[cfg(feature = "voip-engine-api")]
    fn start_engine_thread(
        &self,
        call_id: i64,
        access_hash: i64,
        config: voip_engine::CallConfig,
        client: grammers_client::Client,
        ui: std::sync::Arc<crate::updates::UiSink>,
        _snapshot: VoiceCallSnapshot,
    ) -> Result<(), UiError> {
        use std::sync::mpsc::{RecvTimeoutError, channel, sync_channel};
        let (command_tx, command_rx) = channel::<EngineCommand>();
        let (ready_tx, ready_rx) = sync_channel::<Result<(), String>>(1);
        let calls = std::sync::Arc::clone(&self.calls);
        let engines = std::sync::Arc::clone(&self.engines);
        let runtime = tokio::runtime::Handle::current();
        std::thread::Builder::new()
            .name(format!("call-engine-{call_id}"))
            .spawn(move || {
                let mut engine = match voip_engine::VoiceEngine::new() {
                    Ok(engine) => engine,
                    Err(error) => {
                        let _ = ready_tx.send(Err(error.to_string()));
                        return;
                    }
                };
                let events = engine.take_events();
                if let Err(error) = engine.start(config) {
                    let _ = ready_tx.send(Err(error.to_string()));
                    return;
                }
                let _ = ready_tx.send(Ok(()));
                loop {
                    // Always check commands first, then cap callback work so a
                    // continuous audio-level stream cannot starve Stop.
                    match command_rx.try_recv() {
                        Ok(EngineCommand::Signaling(data)) => {
                            let _ = engine.send_signaling(&data);
                        }
                        Ok(EngineCommand::Mute(muted)) => {
                            let _ = engine.set_muted(muted);
                        }
                        Ok(EngineCommand::Stop(done)) => {
                            let _ = engine.shutdown();
                            let _ = done.send(());
                            break;
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            let _ = engine.shutdown();
                            break;
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    }
                    let mut terminal = false;
                    for _ in 0..MAX_ENGINE_EVENTS_PER_TICK {
                        let Ok(event) = events.try_recv() else { break };
                        match event {
                            voip_engine::EngineEvent::State(state) => {
                                let next = match state {
                                    voip_engine::EngineState::Established => VoiceCallState::Active,
                                    voip_engine::EngineState::Failed => VoiceCallState::Failed,
                                    voip_engine::EngineState::Stopped => VoiceCallState::Ended,
                                    _ => VoiceCallState::Connecting,
                                };
                                let changed = calls.lock().ok().and_then(|mut all| {
                                    all.get_mut(&call_id).map(|record| {
                                        if next == VoiceCallState::Active
                                            && record.snapshot.started_at.is_none()
                                        {
                                            record.snapshot.started_at = Some(unix_now());
                                        }
                                        record.snapshot.state = next;
                                        record.snapshot.clone()
                                    })
                                });
                                if let Some(call) = changed {
                                    ui.voice_call_event(VoiceCallEvent::Changed { call });
                                }
                                if state == voip_engine::EngineState::Failed {
                                    runtime.spawn(discard_after_engine_failure(
                                        client.clone(),
                                        call_id,
                                        access_hash,
                                    ));
                                    let _ = engine.shutdown();
                                    terminal = true;
                                    break;
                                }
                                if state == voip_engine::EngineState::Stopped {
                                    terminal = true;
                                    break;
                                }
                            }
                            voip_engine::EngineEvent::Signaling(data) => {
                                if data.is_empty() || data.len() > 4096 {
                                    continue;
                                }
                                let client = client.clone();
                                runtime.spawn(async move {
                                    let request = tl::functions::phone::SendSignalingData {
                                        peer: tl::types::InputPhoneCall {
                                            id: call_id,
                                            access_hash,
                                        }
                                        .into(),
                                        data,
                                    };
                                    let _: Result<bool, _> = client.invoke(&request).await;
                                });
                            }
                            voip_engine::EngineEvent::AudioLevel(level) => {
                                ui.voice_call_event(VoiceCallEvent::AudioLevel { call_id, level })
                            }
                            voip_engine::EngineEvent::Error(error) => {
                                let changed = calls.lock().ok().and_then(|mut all| {
                                    all.get_mut(&call_id).map(|record| {
                                        record.snapshot.state = VoiceCallState::Failed;
                                        record.snapshot.error = Some(error);
                                        record.snapshot.clone()
                                    })
                                });
                                if let Some(call) = changed {
                                    ui.voice_call_event(VoiceCallEvent::Changed { call });
                                }
                                runtime.spawn(discard_after_engine_failure(
                                    client.clone(),
                                    call_id,
                                    access_hash,
                                ));
                                let _ = engine.shutdown();
                                terminal = true;
                                break;
                            }
                        }
                    }
                    if terminal {
                        break;
                    }
                    match command_rx.recv_timeout(std::time::Duration::from_millis(20)) {
                        Ok(EngineCommand::Signaling(data)) => {
                            let _ = engine.send_signaling(&data);
                        }
                        Ok(EngineCommand::Mute(muted)) => {
                            let _ = engine.set_muted(muted);
                        }
                        Ok(EngineCommand::Stop(done)) => {
                            let _ = engine.shutdown();
                            let _ = done.send(());
                            break;
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => {
                            let _ = engine.shutdown();
                            break;
                        }
                    }
                }
                if let Ok(mut all) = engines.lock() {
                    all.remove(&call_id);
                }
            })
            .map_err(UiError::internal)?;
        ready_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .map_err(UiError::internal)?
            .map_err(|error| UiError::new("CALL_ENGINE_START_FAILED", error))?;
        self.engines
            .lock()
            .map_err(UiError::internal)?
            .insert(call_id, command_tx);
        Ok(())
    }

    pub fn signaling_event(&self, call_id: i64, data: Vec<u8>) -> Result<bool, UiError> {
        if data.is_empty() || data.len() > 4096 {
            return Err(UiError::new(
                "CALL_SIGNALING_INVALID",
                "signaling packet size is invalid",
            ));
        }
        if !self
            .calls
            .lock()
            .map_err(UiError::internal)?
            .get(&call_id)
            .is_some_and(|r| {
                r.verified
                    && matches!(
                        r.snapshot.state,
                        VoiceCallState::Connecting | VoiceCallState::Active
                    )
            })
        {
            return Ok(false);
        }
        #[cfg(feature = "voip-engine-api")]
        {
            self.engines
                .lock()
                .map_err(UiError::internal)?
                .get(&call_id)
                .ok_or_else(|| {
                    UiError::new(
                        "CALL_ENGINE_UNAVAILABLE",
                        "call engine is no longer available",
                    )
                })?
                .send(EngineCommand::Signaling(data))
                .map_err(UiError::internal)?;
            Ok(true)
        }
        #[cfg(not(feature = "voip-engine-api"))]
        {
            let _ = data;
            Ok(false)
        }
    }

    pub async fn fail_call(
        &self,
        client: &grammers_client::Client,
        call_id: i64,
        error: String,
    ) -> Result<Option<VoiceCallEvent>, UiError> {
        #[cfg(feature = "voip-engine-api")]
        stop_engine(&self.engines, call_id);
        if let Ok(access_hash) = self.access_hash(call_id) {
            let request = tl::functions::phone::DiscardCall {
                video: false,
                peer: tl::types::InputPhoneCall {
                    id: call_id,
                    access_hash,
                }
                .into(),
                duration: 0,
                reason: tl::enums::PhoneCallDiscardReason::Disconnect,
                connection_id: 0,
            };
            let _: Result<tl::enums::Updates, _> = client.invoke(&request).await;
        }
        let mut calls = self.calls.lock().map_err(UiError::internal)?;
        let Some(record) = calls.get_mut(&call_id) else {
            return Ok(None);
        };
        if let Some(key) = &mut record.key {
            key.zeroize();
        }
        record.key = None;
        record.verified = false;
        #[cfg(feature = "voip-engine-api")]
        let _dh = record.dh.take();
        record.snapshot.state = VoiceCallState::Failed;
        record.snapshot.error = Some(error);
        Ok(Some(VoiceCallEvent::Changed {
            call: record.snapshot.clone(),
        }))
    }

    /// Relays bytes without interpreting or reframing them, and only after
    /// the engine has reported an active, verified call.
    pub async fn send_signaling(
        &self,
        tg: &Telegram,
        call_id: i64,
        data: Vec<u8>,
    ) -> Result<(), UiError> {
        if data.is_empty() || data.len() > 4096 {
            return Err(UiError::new(
                "CALL_SIGNALING_INVALID",
                "signaling packet size is invalid",
            ));
        }
        let access_hash = self.access_hash(call_id)?;
        if !self
            .calls
            .lock()
            .map_err(UiError::internal)?
            .get(&call_id)
            .is_some_and(|record| {
                record.verified
                    && matches!(
                        record.snapshot.state,
                        VoiceCallState::Connecting | VoiceCallState::Active
                    )
            })
        {
            return Err(UiError::new(
                "CALL_NOT_ACTIVE",
                "signaling is only allowed after the verified DH handshake",
            ));
        }
        let handles = tg.handles().await?;
        let request = tl::functions::phone::SendSignalingData {
            peer: tl::types::InputPhoneCall {
                id: call_id,
                access_hash,
            }
            .into(),
            data,
        };
        let _: bool = handles.client.invoke(&request).await?;
        Ok(())
    }

    #[cfg(test)]
    fn change(
        &self,
        call_id: i64,
        state: VoiceCallState,
        error: Option<String>,
    ) -> Result<Option<VoiceCallEvent>, UiError> {
        let mut calls = self.calls.lock().map_err(UiError::internal)?;
        let Some(record) = calls.get_mut(&call_id) else {
            return Ok(None);
        };
        if record.snapshot.state == state && record.snapshot.error == error {
            return Ok(None);
        }
        record.snapshot.state = state;
        record.snapshot.error = error;
        Ok(Some(VoiceCallEvent::Changed {
            call: record.snapshot.clone(),
        }))
    }

    fn access_hash(&self, call_id: i64) -> Result<i64, UiError> {
        self.calls
            .lock()
            .map_err(UiError::internal)?
            .get(&call_id)
            .map(|record| record.access_hash)
            .ok_or_else(|| UiError::new("CALL_ID_INVALID", "call is no longer available"))
    }

    async fn discard(
        &self,
        tg: &Telegram,
        call_id: i64,
        reason: tl::enums::PhoneCallDiscardReason,
    ) -> Result<VoiceCallSnapshot, UiError> {
        let access_hash = self.access_hash(call_id)?;
        // Stop local capture synchronously before waiting on Telegram. The
        // RPC can fail or stall, but the microphone must not remain open.
        #[cfg(feature = "voip-engine-api")]
        stop_engine(&self.engines, call_id);
        let handles = tg.handles().await?;
        let request = tl::functions::phone::DiscardCall {
            video: false,
            peer: tl::types::InputPhoneCall {
                id: call_id,
                access_hash,
            }
            .into(),
            duration: 0,
            reason,
            connection_id: 0,
        };
        let _: tl::enums::Updates = handles.client.invoke(&request).await?;
        let mut calls = self.calls.lock().map_err(UiError::internal)?;
        let record = calls
            .get_mut(&call_id)
            .ok_or_else(|| UiError::new("CALL_ID_INVALID", "call ended while discarding"))?;
        record.snapshot.state = VoiceCallState::Ended;
        Ok(record.snapshot.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Current Telegram safe prime, also used by grammers' MTProto auth flow.
    #[cfg(feature = "voip-engine-api")]
    const TEST_DH_PRIME: [u8; 256] = [
        0xC7, 0x1C, 0xAE, 0xB9, 0xC6, 0xB1, 0xC9, 0x04, 0x8E, 0x6C, 0x52, 0x2F, 0x70, 0xF1, 0x3F,
        0x73, 0x98, 0x0D, 0x40, 0x23, 0x8E, 0x3E, 0x21, 0xC1, 0x49, 0x34, 0xD0, 0x37, 0x56, 0x3D,
        0x93, 0x0F, 0x48, 0x19, 0x8A, 0x0A, 0xA7, 0xC1, 0x40, 0x58, 0x22, 0x94, 0x93, 0xD2, 0x25,
        0x30, 0xF4, 0xDB, 0xFA, 0x33, 0x6F, 0x6E, 0x0A, 0xC9, 0x25, 0x13, 0x95, 0x43, 0xAE, 0xD4,
        0x4C, 0xCE, 0x7C, 0x37, 0x20, 0xFD, 0x51, 0xF6, 0x94, 0x58, 0x70, 0x5A, 0xC6, 0x8C, 0xD4,
        0xFE, 0x6B, 0x6B, 0x13, 0xAB, 0xDC, 0x97, 0x46, 0x51, 0x29, 0x69, 0x32, 0x84, 0x54, 0xF1,
        0x8F, 0xAF, 0x8C, 0x59, 0x5F, 0x64, 0x24, 0x77, 0xFE, 0x96, 0xBB, 0x2A, 0x94, 0x1D, 0x5B,
        0xCD, 0x1D, 0x4A, 0xC8, 0xCC, 0x49, 0x88, 0x07, 0x08, 0xFA, 0x9B, 0x37, 0x8E, 0x3C, 0x4F,
        0x3A, 0x90, 0x60, 0xBE, 0xE6, 0x7C, 0xF9, 0xA4, 0xA4, 0xA6, 0x95, 0x81, 0x10, 0x51, 0x90,
        0x7E, 0x16, 0x27, 0x53, 0xB5, 0x6B, 0x0F, 0x6B, 0x41, 0x0D, 0xBA, 0x74, 0xD8, 0xA8, 0x4B,
        0x2A, 0x14, 0xB3, 0x14, 0x4E, 0x0E, 0xF1, 0x28, 0x47, 0x54, 0xFD, 0x17, 0xED, 0x95, 0x0D,
        0x59, 0x65, 0xB4, 0xB9, 0xDD, 0x46, 0x58, 0x2D, 0xB1, 0x17, 0x8D, 0x16, 0x9C, 0x6B, 0xC4,
        0x65, 0xB0, 0xD6, 0xFF, 0x9C, 0xA3, 0x92, 0x8F, 0xEF, 0x5B, 0x9A, 0xE4, 0xE4, 0x18, 0xFC,
        0x15, 0xE8, 0x3E, 0xBE, 0xA0, 0xF8, 0x7F, 0xA9, 0xFF, 0x5E, 0xED, 0x70, 0x05, 0x0D, 0xED,
        0x28, 0x49, 0xF4, 0x7B, 0xF9, 0x59, 0xD9, 0x56, 0x85, 0x0C, 0xE9, 0x29, 0x85, 0x1F, 0x0D,
        0x81, 0x15, 0xF6, 0x35, 0xB1, 0x05, 0xEE, 0x2E, 0x4E, 0x15, 0xD0, 0x4B, 0x24, 0x54, 0xBF,
        0x6F, 0x4F, 0xAD, 0xF0, 0x34, 0xB1, 0x04, 0x03, 0x11, 0x9C, 0xD8, 0xE3, 0xB9, 0x2F, 0xCC,
        0x5B,
    ];

    fn incoming(state: VoiceCallState) -> CallRecord {
        CallRecord {
            access_hash: 9,
            snapshot: VoiceCallSnapshot {
                call_id: 42,
                peer_id: 7,
                direction: VoiceCallDirection::Incoming,
                state,
                muted: false,
                started_at: None,
                error: None,
                verification_code: None,
            },
            #[cfg(feature = "voip-engine-api")]
            protocol: None,
            #[cfg(feature = "voip-engine-api")]
            expected_ga_hash: None,
            #[cfg(feature = "voip-engine-api")]
            dh: None,
            key: None,
            verified: false,
        }
    }

    #[test]
    fn lifecycle_deduplicates_updates_and_cleans_up_remote_end() {
        let manager = VoiceCallManager::default();
        manager
            .calls
            .lock()
            .unwrap()
            .insert(42, incoming(VoiceCallState::Ringing));
        assert!(
            manager
                .change(42, VoiceCallState::Connecting, None)
                .unwrap()
                .is_some()
        );
        assert!(
            manager
                .change(42, VoiceCallState::Connecting, None)
                .unwrap()
                .is_none()
        );
        manager.calls.lock().unwrap().remove(&42);
        assert!(
            manager
                .change(42, VoiceCallState::Ended, None)
                .unwrap()
                .is_none()
        );
    }

    #[cfg(feature = "voip-engine-api")]
    #[test]
    fn stop_waits_for_simulated_engine_shutdown_and_removes_owner() {
        let engines = std::sync::Arc::new(Mutex::new(HashMap::new()));
        let (command_tx, command_rx) = std::sync::mpsc::channel();
        engines.lock().unwrap().insert(42, command_tx);
        let worker = std::thread::spawn(move || match command_rx.recv().unwrap() {
            EngineCommand::Stop(done) => {
                // Model the engine's synchronous device teardown.
                std::thread::sleep(std::time::Duration::from_millis(10));
                let _ = done.send(());
            }
            _ => panic!("expected stop command"),
        });

        stop_engine(&engines, 42);

        worker.join().unwrap();
        assert!(!engines.lock().unwrap().contains_key(&42));
    }

    #[cfg(feature = "voip-engine-api")]
    #[test]
    fn event_burst_is_bounded_so_stop_gets_a_turn() {
        let (events_tx, events_rx) = std::sync::mpsc::channel();
        for level in 0..MAX_ENGINE_EVENTS_PER_TICK + 8 {
            events_tx.send(level).unwrap();
        }
        for _ in 0..MAX_ENGINE_EVENTS_PER_TICK {
            assert!(events_rx.try_recv().is_ok());
        }
        assert_eq!(events_rx.try_iter().count(), 8);
    }

    #[test]
    fn signaling_is_forwarded_as_opaque_bytes_only_for_known_calls() {
        let manager = VoiceCallManager::default();
        assert!(!manager.signaling_event(42, vec![0, 1, 255]).unwrap());
        let mut active = incoming(VoiceCallState::Active);
        active.verified = true;
        manager.calls.lock().unwrap().insert(42, active);
        #[cfg(feature = "voip-engine-api")]
        let (engine_tx, engine_rx) = std::sync::mpsc::channel();
        #[cfg(feature = "voip-engine-api")]
        manager.engines.lock().unwrap().insert(42, engine_tx);
        let delivered = manager.signaling_event(42, vec![0, 1, 255]).unwrap();
        #[cfg(feature = "voip-engine-api")]
        assert!(delivered);
        #[cfg(not(feature = "voip-engine-api"))]
        assert!(!delivered);
        #[cfg(feature = "voip-engine-api")]
        assert!(
            matches!(engine_rx.recv().unwrap(), EngineCommand::Signaling(data) if data == [0, 1, 255])
        );
    }

    #[test]
    fn terminal_media_handshake_fails_closed() {
        let manager = VoiceCallManager::default();
        manager
            .calls
            .lock()
            .unwrap()
            .insert(42, incoming(VoiceCallState::Connecting));
        let event = manager
            .change(
                42,
                VoiceCallState::Failed,
                Some("verification unavailable".into()),
            )
            .unwrap()
            .unwrap();
        assert!(
            matches!(event, VoiceCallEvent::Changed { call } if call.state == VoiceCallState::Failed && call.error.is_some())
        );
    }

    #[test]
    #[cfg(feature = "voip-engine-api")]
    fn telegram_dh_transport_simulation_interoperates_and_checks_commitment() {
        let caller = DhExchange::from_server(&TEST_DH_PRIME, 3, b"fixture entropy A").unwrap();
        let callee = DhExchange::from_server(&TEST_DH_PRIME, 3, b"fixture entropy B").unwrap();
        let ga_hash = ring::digest::digest(&ring::digest::SHA256, &caller.public);
        verify_commitment(&caller.public, ga_hash.as_ref()).unwrap();
        assert!(verify_commitment(&callee.public, ga_hash.as_ref()).is_err());
        let caller_key = caller.shared_key(&callee.public).unwrap();
        let callee_key = callee.shared_key(&caller.public).unwrap();
        assert_eq!(caller_key, callee_key);
        assert_eq!(
            key_fingerprint(&caller_key).unwrap(),
            key_fingerprint(&callee_key).unwrap()
        );
    }

    #[test]
    #[cfg(feature = "voip-engine-api")]
    fn telegram_dh_rejects_public_values_outside_documented_interval() {
        let p = BigNum::from_slice(&TEST_DH_PRIME).unwrap();
        assert!(validate_public(&[0; 256], &p).is_err());
        assert!(validate_public(&[0; 255], &p).is_err());
    }

    #[cfg(feature = "voip-engine-api")]
    #[test]
    fn advertises_only_versions_reported_by_the_pinned_tgcalls_engine() {
        assert_eq!(
            local_protocol().library_versions,
            voip_engine::SUPPORTED_PROTOCOL_VERSIONS
                .iter()
                .map(|version| (*version).to_owned())
                .collect::<Vec<_>>()
        );
        assert!(protocol_compatible(&local_protocol()));
        let incompatible = tl::types::PhoneCallProtocol {
            udp_p2p: true,
            udp_reflector: true,
            min_layer: 65,
            max_layer: 92,
            library_versions: vec!["legacy-lib-voice".into()],
        };
        assert!(!protocol_compatible(&incompatible));
    }
}
