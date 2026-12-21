//! Safe Rust boundary for Telegram's official tgcalls 1:1 media engine.
//!
//! `native-tgcalls` links the C++ bridge to a tdesktop-compatible WebRTC build.
//! Without it, construction reports unavailable; the crate never pretends that
//! a mock or a voice-note recorder is a working call backend.

use std::fmt;
use std::sync::mpsc::{self, Receiver, Sender};

/// Ordered protocol versions returned by this pin's
/// `InstanceV2ReferenceImpl::GetVersions()`.
pub const SUPPORTED_PROTOCOL_VERSIONS: [&str; 2] = ["10.0.0", "11.0.0"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendStatus {
    pub available: bool,
    pub reason: Option<String>,
}

pub fn backend_status() -> BackendStatus {
    #[cfg(all(
        feature = "native-tgcalls",
        target_arch = "x86_64",
        any(target_os = "linux", target_os = "windows")
    ))]
    {
        BackendStatus {
            available: true,
            reason: None,
        }
    }
    #[cfg(not(all(
        feature = "native-tgcalls",
        target_arch = "x86_64",
        any(target_os = "linux", target_os = "windows")
    )))]
    {
        BackendStatus {
            available: false,
            reason: Some("official tgcalls native bridge was not compiled".into()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum EndpointKind {
    Inet,
    Lan,
    UdpRelay,
    TcpRelay,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub id: i64,
    pub ipv4: String,
    pub ipv6: String,
    pub port: u16,
    pub kind: EndpointKind,
    pub peer_tag: [u8; 16],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RtcServer {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub is_turn: bool,
    pub is_tcp: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallConfig {
    pub encryption_key: [u8; 256],
    pub outgoing: bool,
    pub endpoints: Vec<Endpoint>,
    pub rtc_servers: Vec<RtcServer>,
    pub enable_p2p: bool,
    pub version: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineState {
    WaitInit,
    WaitInitAck,
    Established,
    Failed,
    Reconnecting,
    Stopped,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    State(EngineState),
    Signaling(Vec<u8>),
    AudioLevel(f32),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    Unavailable(String),
    AlreadyStarted,
    NotStarted,
    InvalidConfig(&'static str),
    Native(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for EngineError {}

pub struct VoiceEngine {
    events: Option<Receiver<EngineEvent>>,
    event_tx: Sender<EngineEvent>,
    #[cfg(all(
        feature = "native-tgcalls",
        target_arch = "x86_64",
        any(target_os = "linux", target_os = "windows")
    ))]
    native: NativeEngine,
    started: bool,
}

impl VoiceEngine {
    pub fn new() -> Result<Self, EngineError> {
        let status = backend_status();
        if !status.available {
            return Err(EngineError::Unavailable(
                status
                    .reason
                    .unwrap_or_else(|| "backend unavailable".into()),
            ));
        }
        let (event_tx, events) = mpsc::channel();
        #[cfg(all(
            feature = "native-tgcalls",
            target_arch = "x86_64",
            any(target_os = "linux", target_os = "windows")
        ))]
        let native = NativeEngine::new(event_tx.clone())?;
        Ok(Self {
            events: Some(events),
            event_tx,
            #[cfg(all(
                feature = "native-tgcalls",
                target_arch = "x86_64",
                any(target_os = "linux", target_os = "windows")
            ))]
            native,
            started: false,
        })
    }

    #[cfg(all(
        test,
        feature = "test-audio",
        target_os = "linux",
        target_arch = "x86_64"
    ))]
    pub fn new_with_synthetic_audio() -> Result<Self, EngineError> {
        let engine = Self::new()?;
        native_result(unsafe { ffi::tg_engine_use_synthetic_audio(engine.native.handle) })?;
        Ok(engine)
    }

    pub fn take_events(&mut self) -> Receiver<EngineEvent> {
        self.events
            .take()
            .expect("event receiver can only be taken once")
    }

    pub fn start(&mut self, mut config: CallConfig) -> Result<(), EngineError> {
        let result = self.start_inner(&config);
        zeroize::Zeroize::zeroize(&mut config.encryption_key);
        result
    }

    fn start_inner(&mut self, config: &CallConfig) -> Result<(), EngineError> {
        if self.started {
            return Err(EngineError::AlreadyStarted);
        }
        if !SUPPORTED_PROTOCOL_VERSIONS.contains(&config.version.as_str()) {
            return Err(EngineError::InvalidConfig(
                "version is not supported by this tgcalls build",
            ));
        }
        #[cfg(all(
            feature = "native-tgcalls",
            target_arch = "x86_64",
            any(target_os = "linux", target_os = "windows")
        ))]
        self.native.start(&config)?;
        self.started = true;
        let _ = self
            .event_tx
            .send(EngineEvent::State(EngineState::WaitInit));
        Ok(())
    }

    pub fn send_signaling(&self, data: &[u8]) -> Result<(), EngineError> {
        if !self.started {
            return Err(EngineError::NotStarted);
        }
        #[cfg(all(
            feature = "native-tgcalls",
            target_arch = "x86_64",
            any(target_os = "linux", target_os = "windows")
        ))]
        self.native.send_signaling(data)?;
        #[cfg(not(all(
            feature = "native-tgcalls",
            target_arch = "x86_64",
            any(target_os = "linux", target_os = "windows")
        )))]
        let _ = data;
        Ok(())
    }

    pub fn set_muted(&self, muted: bool) -> Result<(), EngineError> {
        if !self.started {
            return Err(EngineError::NotStarted);
        }
        #[cfg(all(
            feature = "native-tgcalls",
            target_arch = "x86_64",
            any(target_os = "linux", target_os = "windows")
        ))]
        self.native.set_muted(muted)?;
        #[cfg(not(all(
            feature = "native-tgcalls",
            target_arch = "x86_64",
            any(target_os = "linux", target_os = "windows")
        )))]
        let _ = muted;
        Ok(())
    }

    pub fn shutdown(&mut self) -> Result<(), EngineError> {
        if self.started {
            #[cfg(all(
                feature = "native-tgcalls",
                target_arch = "x86_64",
                any(target_os = "linux", target_os = "windows")
            ))]
            self.native.shutdown()?;
            self.started = false;
            let _ = self.event_tx.send(EngineEvent::State(EngineState::Stopped));
        }
        Ok(())
    }
}

impl Drop for VoiceEngine {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

#[cfg(all(
    feature = "native-tgcalls",
    target_arch = "x86_64",
    any(target_os = "linux", target_os = "windows")
))]
mod ffi {
    use std::ffi::c_void;
    unsafe extern "C" {
        pub fn tg_engine_create(
            callback: extern "C" fn(*mut c_void, i32, *const u8, usize, i32, f32),
            ctx: *mut c_void,
        ) -> *mut c_void;
        pub fn tg_engine_start(
            handle: *mut c_void,
            key: *const u8,
            outgoing: bool,
            enable_p2p: bool,
            version: *const u8,
            version_len: usize,
        ) -> i32;
        pub fn tg_engine_add_endpoint(
            handle: *mut c_void,
            id: i64,
            ipv4: *const u8,
            ipv4_len: usize,
            ipv6: *const u8,
            ipv6_len: usize,
            port: u16,
            kind: i32,
            tag: *const u8,
        ) -> i32;
        pub fn tg_engine_add_rtc_server(
            handle: *mut c_void,
            host: *const u8,
            host_len: usize,
            port: u16,
            user: *const u8,
            user_len: usize,
            password: *const u8,
            password_len: usize,
            turn: bool,
            tcp: bool,
        ) -> i32;
        pub fn tg_engine_signaling(handle: *mut c_void, data: *const u8, len: usize) -> i32;
        pub fn tg_engine_mute(handle: *mut c_void, muted: bool) -> i32;
        pub fn tg_engine_stop(handle: *mut c_void);
        pub fn tg_engine_destroy(handle: *mut c_void);
        #[cfg(all(test, feature = "test-audio"))]
        pub fn tg_engine_use_synthetic_audio(handle: *mut c_void) -> i32;
        #[cfg(all(test, feature = "test-audio"))]
        pub fn tg_engine_synthetic_audio_counts(
            handle: *mut c_void,
            captured: *mut u64,
            rendered: *mut u64,
        );
    }
}

#[cfg(all(
    feature = "native-tgcalls",
    target_arch = "x86_64",
    any(target_os = "linux", target_os = "windows")
))]
struct NativeEngine {
    handle: *mut std::ffi::c_void,
    context: *mut std::ffi::c_void,
    _event_tx: Sender<EngineEvent>,
}

#[cfg(all(
    feature = "native-tgcalls",
    target_arch = "x86_64",
    any(target_os = "linux", target_os = "windows")
))]
impl NativeEngine {
    fn new(event_tx: Sender<EngineEvent>) -> Result<Self, EngineError> {
        use std::ffi::c_void;
        let ctx = Box::into_raw(Box::new(event_tx.clone())).cast::<c_void>();
        let handle = unsafe { ffi::tg_engine_create(native_event, ctx) };
        if handle.is_null() {
            unsafe {
                drop(Box::from_raw(ctx.cast::<Sender<EngineEvent>>()));
            }
            return Err(EngineError::Native(
                "tgcalls instance allocation failed".into(),
            ));
        }
        Ok(Self {
            handle,
            context: ctx,
            _event_tx: event_tx,
        })
    }
    fn start(&self, config: &CallConfig) -> Result<(), EngineError> {
        for endpoint in &config.endpoints {
            let code = unsafe {
                ffi::tg_engine_add_endpoint(
                    self.handle,
                    endpoint.id,
                    endpoint.ipv4.as_ptr(),
                    endpoint.ipv4.len(),
                    endpoint.ipv6.as_ptr(),
                    endpoint.ipv6.len(),
                    endpoint.port,
                    endpoint.kind as i32,
                    endpoint.peer_tag.as_ptr(),
                )
            };
            if code != 0 {
                return Err(EngineError::Native(format!("endpoint rejected: {code}")));
            }
        }
        for server in &config.rtc_servers {
            let code = unsafe {
                ffi::tg_engine_add_rtc_server(
                    self.handle,
                    server.host.as_ptr(),
                    server.host.len(),
                    server.port,
                    server.username.as_ptr(),
                    server.username.len(),
                    server.password.as_ptr(),
                    server.password.len(),
                    server.is_turn,
                    server.is_tcp,
                )
            };
            if code != 0 {
                return Err(EngineError::Native(format!("RTC server rejected: {code}")));
            }
        }
        let code = unsafe {
            ffi::tg_engine_start(
                self.handle,
                config.encryption_key.as_ptr(),
                config.outgoing,
                config.enable_p2p,
                config.version.as_ptr(),
                config.version.len(),
            )
        };
        if code != 0 {
            return Err(EngineError::Native(format!("start failed: {code}")));
        }
        Ok(())
    }
    #[cfg(all(test, feature = "test-audio"))]
    pub fn synthetic_audio_counts(&self) -> (u64, u64) {
        let (mut captured, mut rendered) = (0, 0);
        unsafe {
            ffi::tg_engine_synthetic_audio_counts(self.handle, &mut captured, &mut rendered);
        }
        (captured, rendered)
    }
    fn send_signaling(&self, data: &[u8]) -> Result<(), EngineError> {
        native_result(unsafe { ffi::tg_engine_signaling(self.handle, data.as_ptr(), data.len()) })
    }
    fn set_muted(&self, muted: bool) -> Result<(), EngineError> {
        native_result(unsafe { ffi::tg_engine_mute(self.handle, muted) })
    }
    fn shutdown(&self) -> Result<(), EngineError> {
        unsafe { ffi::tg_engine_stop(self.handle) };
        Ok(())
    }
}
#[cfg(all(
    feature = "native-tgcalls",
    target_arch = "x86_64",
    any(target_os = "linux", target_os = "windows")
))]
impl Drop for NativeEngine {
    fn drop(&mut self) {
        unsafe {
            ffi::tg_engine_destroy(self.handle);
            drop(Box::from_raw(self.context.cast::<Sender<EngineEvent>>()));
        }
    }
}
#[cfg(all(
    feature = "native-tgcalls",
    target_arch = "x86_64",
    any(target_os = "linux", target_os = "windows")
))]
fn native_result(code: i32) -> Result<(), EngineError> {
    if code == 0 {
        Ok(())
    } else {
        Err(EngineError::Native(format!(
            "tgcalls operation failed: {code}"
        )))
    }
}
#[cfg(all(
    feature = "native-tgcalls",
    target_arch = "x86_64",
    any(target_os = "linux", target_os = "windows")
))]
extern "C" fn native_event(
    ctx: *mut std::ffi::c_void,
    kind: i32,
    data: *const u8,
    len: usize,
    state: i32,
    level: f32,
) {
    let sender = unsafe { &*ctx.cast::<Sender<EngineEvent>>() };
    let event = match kind {
        0 => EngineEvent::State(match state {
            0 => EngineState::WaitInit,
            1 => EngineState::WaitInitAck,
            2 => EngineState::Established,
            3 => EngineState::Failed,
            _ => EngineState::Reconnecting,
        }),
        1 => EngineEvent::Signaling(if len == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(data, len).to_vec() }
        }),
        2 => EngineEvent::AudioLevel(level),
        _ => EngineEvent::Error("unknown tgcalls callback".into()),
    };
    let _ = sender.send(event);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(not(all(
        feature = "native-tgcalls",
        target_arch = "x86_64",
        any(target_os = "linux", target_os = "windows")
    )))]
    fn unbuilt_native_backend_is_reported_unavailable() {
        assert!(!backend_status().available);
        assert!(matches!(
            VoiceEngine::new(),
            Err(EngineError::Unavailable(_))
        ));
    }

    #[test]
    #[cfg(all(
        feature = "native-tgcalls",
        target_arch = "x86_64",
        any(target_os = "linux", target_os = "windows")
    ))]
    fn native_bridge_can_be_created_and_dropped_without_starting_audio() {
        assert!(backend_status().available);
        let engine = VoiceEngine::new().expect("native bridge is linked");
        drop(engine);
    }
    #[test]
    fn endpoint_kind_codes_stay_stable() {
        assert_eq!(EndpointKind::Inet as i32, 0);
        assert_eq!(EndpointKind::Lan as i32, 1);
        assert_eq!(EndpointKind::UdpRelay as i32, 2);
        assert_eq!(EndpointKind::TcpRelay as i32, 3);
    }

    #[test]
    #[cfg(all(feature = "test-audio", target_os = "linux", target_arch = "x86_64"))]
    fn bridge_audio_signaling_and_shutdown_survive_repeated_normal_exit() {
        use std::time::{Duration, Instant};

        fn config(outgoing: bool) -> CallConfig {
            CallConfig {
                encryption_key: std::array::from_fn(|index| index as u8),
                outgoing,
                endpoints: Vec::new(),
                rtc_servers: Vec::new(),
                enable_p2p: true,
                version: "10.0.0".into(),
            }
        }

        for cycle in 0..3 {
            let mut a = VoiceEngine::new_with_synthetic_audio().expect("synthetic A engine");
            let mut b = VoiceEngine::new_with_synthetic_audio().expect("synthetic B engine");
            let a_events = a.take_events();
            let b_events = b.take_events();
            a.start(config(true)).expect("start A");
            b.start(config(false)).expect("start B");

            let deadline = Instant::now() + Duration::from_secs(12);
            let (a_counts, b_counts) = loop {
                for event in a_events.try_iter() {
                    if let EngineEvent::Signaling(frame) = event {
                        b.send_signaling(&frame).expect("A signaling to B");
                    }
                }
                for event in b_events.try_iter() {
                    if let EngineEvent::Signaling(frame) = event {
                        a.send_signaling(&frame).expect("B signaling to A");
                    }
                }
                let a_counts = a.native.synthetic_audio_counts();
                let b_counts = b.native.synthetic_audio_counts();
                if a_counts.0 >= 5 && a_counts.1 >= 5 && b_counts.0 >= 5 && b_counts.1 >= 5 {
                    break (a_counts, b_counts);
                }
                assert!(
                    Instant::now() < deadline,
                    "cycle {cycle}: no bidirectional audio frames"
                );
                std::thread::sleep(Duration::from_millis(10));
            };

            assert!(
                a_counts.0 >= 5 && b_counts.0 >= 5,
                "cycle {cycle}: synthetic capture did not run (A {a_counts:?}, B {b_counts:?})"
            );
            eprintln!(
                "cycle {cycle}: A captured/rendered {} / {}; B captured/rendered {} / {}",
                a_counts.0, a_counts.1, b_counts.0, b_counts.1
            );
            a.shutdown().expect("stop A");
            b.shutdown().expect("stop B");
            let stopped_a = a.native.synthetic_audio_counts();
            let stopped_b = b.native.synthetic_audio_counts();
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(
                a.native.synthetic_audio_counts(),
                stopped_a,
                "cycle {cycle}: A synthetic ADM kept capturing/rendering after shutdown"
            );
            assert_eq!(
                b.native.synthetic_audio_counts(),
                stopped_b,
                "cycle {cycle}: B synthetic ADM kept capturing/rendering after shutdown"
            );
            drop(a);
            drop(b);
        }
    }
}
