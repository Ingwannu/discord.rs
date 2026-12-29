use std::collections::{HashMap, VecDeque};
use std::fmt;

use serde::{Deserialize, Serialize};

#[cfg(feature = "voice")]
#[path = "voice/player.rs"]
// Docs in the file's `//!` header only: with `///` docs here as well, rustdoc
// resolves the header's intra-doc links from this module's scope.
pub mod player;

use crate::error::DiscordError;
use crate::model::{ChannelId, GuildId, UserId, VoiceServerUpdate, VoiceState};
use crate::types::invalid_data_error;
#[cfg(feature = "voice")]
use crate::voice_runtime::{VoiceConnectOptions, VoiceRuntimeConfig};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API enum for `VoiceConnectionStatus`.
pub enum VoiceConnectionStatus {
    /// Discord API enum variant `Connecting`.
    Connecting,
    /// Discord API enum variant `Connected`.
    Connected,
    /// Discord API enum variant `Disconnected`.
    Disconnected,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
/// Typed Discord API object for `VoiceGatewayOpcode`.
pub struct VoiceGatewayOpcode(u8);

impl VoiceGatewayOpcode {
    /// Public API item `IDENTIFY`.
    pub const IDENTIFY: Self = Self(0);
    /// Public API item `SELECT_PROTOCOL`.
    pub const SELECT_PROTOCOL: Self = Self(1);
    /// Public API item `READY`.
    pub const READY: Self = Self(2);
    /// Public API item `HEARTBEAT`.
    pub const HEARTBEAT: Self = Self(3);
    /// Public API item `SESSION_DESCRIPTION`.
    pub const SESSION_DESCRIPTION: Self = Self(4);
    /// Public API item `SPEAKING`.
    pub const SPEAKING: Self = Self(5);
    /// Public API item `HEARTBEAT_ACK`.
    pub const HEARTBEAT_ACK: Self = Self(6);
    /// Public API item `RESUME`.
    pub const RESUME: Self = Self(7);
    /// Public API item `HELLO`.
    pub const HELLO: Self = Self(8);
    /// Public API item `RESUMED`.
    pub const RESUMED: Self = Self(9);
    /// Public API item `DAVE_PROTOCOL_TRANSITION_READY`.
    pub const DAVE_PROTOCOL_TRANSITION_READY: Self = Self(23);
    /// Public API item `DAVE_MLS_KEY_PACKAGE`.
    pub const DAVE_MLS_KEY_PACKAGE: Self = Self(26);
    /// Public API item `DAVE_MLS_COMMIT_WELCOME`.
    pub const DAVE_MLS_COMMIT_WELCOME: Self = Self(28);
    /// Public API item `DAVE_MLS_INVALID_COMMIT_WELCOME`.
    pub const DAVE_MLS_INVALID_COMMIT_WELCOME: Self = Self(31);

    pub const fn code(self) -> u8 {
        self.0
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
/// Typed Discord API object for `VoiceTransportProtocol`.
pub struct VoiceTransportProtocol(String);

impl VoiceTransportProtocol {
    /// Creates a `new` value.
    pub fn new(protocol: impl Into<String>) -> Self {
        Self(protocol.into())
    }

    /// Creates a `udp` value.
    pub fn udp() -> Self {
        Self::new("udp")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
/// Typed Discord API object for `VoiceEncryptionMode`.
pub struct VoiceEncryptionMode(String);

impl VoiceEncryptionMode {
    /// Creates a `new` value.
    pub fn new(mode: impl Into<String>) -> Self {
        Self(mode.into())
    }

    /// Creates a `aead_aes256_gcm_rtpsize` value.
    pub fn aead_aes256_gcm_rtpsize() -> Self {
        Self::new("aead_aes256_gcm_rtpsize")
    }

    /// Creates a `aead_xchacha20_poly1305_rtpsize` value.
    pub fn aead_xchacha20_poly1305_rtpsize() -> Self {
        Self::new("aead_xchacha20_poly1305_rtpsize")
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
/// Typed Discord API object for `VoiceSpeakingFlags`.
pub struct VoiceSpeakingFlags(u8);

impl VoiceSpeakingFlags {
    /// Public API item `MICROPHONE`.
    pub const MICROPHONE: Self = Self(1);
    /// Public API item `SOUNDSHARE`.
    pub const SOUNDSHARE: Self = Self(1 << 1);
    /// Public API item `PRIORITY`.
    pub const PRIORITY: Self = Self(1 << 2);

    pub const fn bits(self) -> u8 {
        self.0
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API object for `VoiceConnectionConfig`. The token is
/// redacted from `Debug` output.
pub struct VoiceConnectionConfig {
    pub guild_id: GuildId,
    pub channel_id: ChannelId,
    pub endpoint: Option<String>,
    pub session_id: Option<String>,
    pub token: Option<String>,
    pub self_mute: bool,
    pub self_deaf: bool,
}

impl fmt::Debug for VoiceConnectionConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VoiceConnectionConfig")
            .field("guild_id", &self.guild_id)
            .field("channel_id", &self.channel_id)
            .field("endpoint", &self.endpoint)
            .field("session_id", &self.session_id)
            .field(
                "token",
                &self.token.as_ref().map(|_| format_args!("[redacted]")),
            )
            .field("self_mute", &self.self_mute)
            .field("self_deaf", &self.self_deaf)
            .finish()
    }
}

impl fmt::Debug for VoiceConnectionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VoiceConnectionState")
            .field("guild_id", &self.guild_id)
            .field("channel_id", &self.channel_id)
            .field("endpoint", &self.endpoint)
            .field("session_id", &self.session_id)
            .field(
                "token",
                &self.token.as_ref().map(|_| format_args!("[redacted]")),
            )
            .field("self_mute", &self.self_mute)
            .field("self_deaf", &self.self_deaf)
            .field("status", &self.status)
            .field("transport", &self.transport)
            .field("speaking", &self.speaking)
            .finish()
    }
}

impl VoiceConnectionConfig {
    /// Creates a `new` value.
    pub fn new(guild_id: GuildId, channel_id: ChannelId) -> Self {
        Self {
            guild_id,
            channel_id,
            endpoint: None,
            session_id: None,
            token: None,
            self_mute: false,
            self_deaf: false,
        }
    }

    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }

    pub fn session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    pub fn self_mute(mut self, self_mute: bool) -> Self {
        self.self_mute = self_mute;
        self
    }

    pub fn self_deaf(mut self, self_deaf: bool) -> Self {
        self.self_deaf = self_deaf;
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API object for `VoiceTransportState`.
pub struct VoiceTransportState {
    pub protocol: VoiceTransportProtocol,
    pub ip: String,
    pub port: u16,
    pub mode: VoiceEncryptionMode,
    pub ssrc: u32,
}

impl VoiceTransportState {
    /// Creates a `udp` value.
    pub fn udp(ip: impl Into<String>, port: u16, mode: VoiceEncryptionMode, ssrc: u32) -> Self {
        Self {
            protocol: VoiceTransportProtocol::udp(),
            ip: ip.into(),
            port,
            mode,
            ssrc,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API object for `VoiceSpeakingState`.
pub struct VoiceSpeakingState {
    pub flags: VoiceSpeakingFlags,
    pub delay: u32,
}

impl VoiceSpeakingState {
    /// Creates a `new` value.
    pub fn new(flags: VoiceSpeakingFlags, delay: u32) -> Self {
        Self { flags, delay }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API object for `VoiceConnectionState`. The token is
/// redacted from `Debug` output.
pub struct VoiceConnectionState {
    pub guild_id: GuildId,
    pub channel_id: ChannelId,
    pub endpoint: Option<String>,
    pub session_id: Option<String>,
    pub token: Option<String>,
    pub self_mute: bool,
    pub self_deaf: bool,
    pub status: VoiceConnectionStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<VoiceTransportState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaking: Option<VoiceSpeakingState>,
}

impl VoiceConnectionState {
    /// Creates a `from_config` value.
    pub fn from_config(config: VoiceConnectionConfig) -> Self {
        let mut state = Self {
            guild_id: config.guild_id,
            channel_id: config.channel_id,
            endpoint: config.endpoint,
            session_id: config.session_id,
            token: config.token,
            self_mute: config.self_mute,
            self_deaf: config.self_deaf,
            status: VoiceConnectionStatus::Connecting,
            transport: None,
            speaking: None,
        };

        if state.is_ready() {
            state.mark_connected();
        }

        state
    }

    pub fn is_ready(&self) -> bool {
        self.endpoint.is_some() && self.session_id.is_some() && self.token.is_some()
    }

    pub fn mark_connected(&mut self) {
        self.status = VoiceConnectionStatus::Connected;
    }

    pub fn mark_disconnected(&mut self) {
        self.status = VoiceConnectionStatus::Disconnected;
    }

    fn clear_runtime_state(&mut self) {
        self.endpoint = None;
        self.session_id = None;
        self.token = None;
        self.transport = None;
        self.speaking = None;
    }

    fn transition_to_disconnected(&mut self) {
        self.clear_runtime_state();
        self.mark_disconnected();
    }

    pub fn apply_server_update(&mut self, update: &VoiceServerUpdate) {
        self.transport = None;
        self.speaking = None;
        self.endpoint = update.endpoint.clone();
        self.token = Some(update.token.clone());
        if self.endpoint.is_none() {
            self.session_id = None;
            self.token = None;
            self.mark_disconnected();
            return;
        }
        if self.is_ready() {
            self.mark_connected();
        } else {
            self.status = VoiceConnectionStatus::Connecting;
        }
    }

    pub fn apply_voice_state(&mut self, state: &VoiceState) {
        if let Some(channel_id) = state.channel_id {
            self.channel_id = channel_id;
        } else {
            self.self_mute = state.self_mute;
            self.self_deaf = state.self_deaf;
            self.transition_to_disconnected();
            return;
        }
        self.session_id = state.session_id.clone();
        self.self_mute = state.self_mute;
        self.self_deaf = state.self_deaf;
        if self.is_ready() {
            self.mark_connected();
        } else {
            self.status = VoiceConnectionStatus::Connecting;
        }
    }

    pub fn set_transport(&mut self, transport: VoiceTransportState) {
        self.transport = Some(transport);
    }

    pub fn set_speaking(&mut self, speaking: VoiceSpeakingState) {
        self.speaking = Some(speaking);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API object for `VoiceGatewayHello`.
pub struct VoiceGatewayHello {
    pub heartbeat_interval_ms: u64,
}

impl VoiceGatewayHello {
    /// Creates a `new` value.
    pub fn new(heartbeat_interval_ms: u64) -> Self {
        Self {
            heartbeat_interval_ms,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API object for `VoiceGatewayReady`.
pub struct VoiceGatewayReady {
    pub ssrc: u32,
    pub ip: String,
    pub port: u16,
    #[serde(default)]
    pub modes: Vec<VoiceEncryptionMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heartbeat_interval_ms: Option<u64>,
}

impl VoiceGatewayReady {
    /// Creates a `new` value.
    pub fn new(ssrc: u32, ip: impl Into<String>, port: u16) -> Self {
        Self {
            ssrc,
            ip: ip.into(),
            port,
            modes: Vec::new(),
            heartbeat_interval_ms: None,
        }
    }

    pub fn mode(mut self, mode: VoiceEncryptionMode) -> Self {
        self.modes.push(mode);
        self
    }

    pub fn heartbeat_interval_ms(mut self, heartbeat_interval_ms: u64) -> Self {
        self.heartbeat_interval_ms = Some(heartbeat_interval_ms);
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API object for `VoiceSelectProtocolData`.
pub struct VoiceSelectProtocolData {
    pub address: String,
    pub port: u16,
    pub mode: VoiceEncryptionMode,
}

impl VoiceSelectProtocolData {
    /// Creates a `new` value.
    pub fn new(address: impl Into<String>, port: u16, mode: VoiceEncryptionMode) -> Self {
        Self {
            address: address.into(),
            port,
            mode,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API object for `VoiceSelectProtocolCommand`.
pub struct VoiceSelectProtocolCommand {
    pub protocol: VoiceTransportProtocol,
    pub data: VoiceSelectProtocolData,
}

impl VoiceSelectProtocolCommand {
    /// Creates a `new` value.
    pub fn new(protocol: VoiceTransportProtocol, data: VoiceSelectProtocolData) -> Self {
        Self { protocol, data }
    }

    /// Creates a `udp` value.
    pub fn udp(address: impl Into<String>, port: u16, mode: VoiceEncryptionMode) -> Self {
        Self::new(
            VoiceTransportProtocol::udp(),
            VoiceSelectProtocolData::new(address, port, mode),
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API object for `VoiceSpeakingCommand`.
pub struct VoiceSpeakingCommand {
    pub speaking: VoiceSpeakingFlags,
    pub delay: u32,
    pub ssrc: u32,
}

impl VoiceSpeakingCommand {
    /// Creates a `new` value.
    pub fn new(ssrc: u32) -> Self {
        Self {
            speaking: VoiceSpeakingFlags::default(),
            delay: 0,
            ssrc,
        }
    }

    pub fn speaking(mut self, speaking: VoiceSpeakingFlags) -> Self {
        self.speaking = speaking;
        self
    }

    pub fn delay(mut self, delay: u32) -> Self {
        self.delay = delay;
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API enum for `VoiceGatewayCommand`.
pub enum VoiceGatewayCommand {
    /// Discord API enum variant `Identify`.
    Identify {
        /// Guild or server ID for the voice session.
        server_id: GuildId,
        /// Current user ID.
        user_id: UserId,
        /// Voice session ID from Gateway voice state.
        session_id: String,
        /// Voice server token from Gateway voice server update.
        token: String,
    },
    /// Discord API enum variant `SelectProtocol`.
    SelectProtocol(VoiceSelectProtocolCommand),
    /// Discord API enum variant `Speaking`.
    Speaking(VoiceSpeakingCommand),
    /// Discord API enum variant `Resume`.
    Resume {
        /// Guild or server ID for the voice session.
        server_id: GuildId,
        /// Voice session ID from the previous connection.
        session_id: String,
        /// Voice server token for resuming the session.
        token: String,
    },
    /// Discord API enum variant `Heartbeat`.
    Heartbeat {
        /// Heartbeat nonce sent to the voice gateway.
        nonce: u64,
    },
    /// Discord API enum variant `DaveProtocolTransitionReady`.
    DaveProtocolTransitionReady {
        /// DAVE transition ID being acknowledged.
        transition_id: u64,
    },
    /// Discord API enum variant `DaveMlsKeyPackage`.
    DaveMlsKeyPackage {
        /// MLS key package bytes.
        key_package: Vec<u8>,
    },
    /// Discord API enum variant `DaveMlsCommitWelcome`.
    DaveMlsCommitWelcome {
        /// MLS commit bytes.
        commit: Vec<u8>,
        /// Optional MLS welcome bytes.
        welcome: Option<Vec<u8>>,
    },
    /// Discord API enum variant `DaveMlsInvalidCommitWelcome`.
    DaveMlsInvalidCommitWelcome {
        /// DAVE transition ID rejected by the client.
        transition_id: u64,
    },
}

impl VoiceGatewayCommand {
    pub fn opcode(&self) -> VoiceGatewayOpcode {
        match self {
            VoiceGatewayCommand::Identify { .. } => VoiceGatewayOpcode::IDENTIFY,
            VoiceGatewayCommand::SelectProtocol(_) => VoiceGatewayOpcode::SELECT_PROTOCOL,
            VoiceGatewayCommand::Speaking(_) => VoiceGatewayOpcode::SPEAKING,
            VoiceGatewayCommand::Resume { .. } => VoiceGatewayOpcode::RESUME,
            VoiceGatewayCommand::Heartbeat { .. } => VoiceGatewayOpcode::HEARTBEAT,
            VoiceGatewayCommand::DaveProtocolTransitionReady { .. } => {
                VoiceGatewayOpcode::DAVE_PROTOCOL_TRANSITION_READY
            }
            VoiceGatewayCommand::DaveMlsKeyPackage { .. } => {
                VoiceGatewayOpcode::DAVE_MLS_KEY_PACKAGE
            }
            VoiceGatewayCommand::DaveMlsCommitWelcome { .. } => {
                VoiceGatewayOpcode::DAVE_MLS_COMMIT_WELCOME
            }
            VoiceGatewayCommand::DaveMlsInvalidCommitWelcome { .. } => {
                VoiceGatewayOpcode::DAVE_MLS_INVALID_COMMIT_WELCOME
            }
        }
    }

    pub fn payload(&self) -> serde_json::Value {
        let data = match self {
            VoiceGatewayCommand::Identify {
                server_id,
                user_id,
                session_id,
                token,
            } => serde_json::json!({
                "server_id": server_id,
                "user_id": user_id,
                "session_id": session_id,
                "token": token,
            }),
            VoiceGatewayCommand::SelectProtocol(command) => {
                serde_json::to_value(command).unwrap_or(serde_json::Value::Null)
            }
            VoiceGatewayCommand::Speaking(command) => {
                serde_json::to_value(command).unwrap_or(serde_json::Value::Null)
            }
            VoiceGatewayCommand::Resume {
                server_id,
                session_id,
                token,
            } => serde_json::json!({
                "server_id": server_id,
                "session_id": session_id,
                "token": token,
            }),
            VoiceGatewayCommand::Heartbeat { nonce } => serde_json::json!(*nonce),
            VoiceGatewayCommand::DaveProtocolTransitionReady { transition_id }
            | VoiceGatewayCommand::DaveMlsInvalidCommitWelcome { transition_id } => {
                serde_json::json!({
                    "transition_id": transition_id,
                })
            }
            VoiceGatewayCommand::DaveMlsKeyPackage { key_package } => {
                serde_json::json!(key_package)
            }
            VoiceGatewayCommand::DaveMlsCommitWelcome { commit, welcome } => {
                serde_json::json!({
                    "commit": commit,
                    "welcome": welcome,
                })
            }
        };

        serde_json::json!({
            "op": self.opcode().code(),
            "d": data,
        })
    }

    pub fn binary_payload(&self) -> Option<Vec<u8>> {
        match self {
            VoiceGatewayCommand::DaveMlsKeyPackage { key_package } => {
                let mut bytes = Vec::with_capacity(1 + key_package.len());
                bytes.push(self.opcode().code());
                bytes.extend_from_slice(key_package);
                Some(bytes)
            }
            VoiceGatewayCommand::DaveMlsCommitWelcome { commit, welcome } => {
                let welcome_len = welcome.as_ref().map_or(0, Vec::len);
                let mut bytes = Vec::with_capacity(1 + commit.len() + welcome_len);
                bytes.push(self.opcode().code());
                bytes.extend_from_slice(commit);
                if let Some(welcome) = welcome {
                    bytes.extend_from_slice(welcome);
                }
                Some(bytes)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// Typed Discord API object for `VoiceUdpDiscoveryPacket`.
pub struct VoiceUdpDiscoveryPacket {
    pub ssrc: u32,
    pub address: String,
    pub port: u16,
}

impl VoiceUdpDiscoveryPacket {
    /// Public API item `LEN`.
    pub const LEN: usize = 74;
    /// Public API item `REQUEST_TYPE`.
    pub const REQUEST_TYPE: u16 = 1;
    /// Public API item `RESPONSE_TYPE`.
    pub const RESPONSE_TYPE: u16 = 2;
    /// Public API item `BODY_LEN`.
    pub const BODY_LEN: u16 = 70;

    /// Creates a `request` value.
    pub fn request(ssrc: u32) -> [u8; Self::LEN] {
        let mut packet = [0_u8; Self::LEN];
        packet[..2].copy_from_slice(&Self::REQUEST_TYPE.to_be_bytes());
        packet[2..4].copy_from_slice(&Self::BODY_LEN.to_be_bytes());
        packet[4..8].copy_from_slice(&ssrc.to_be_bytes());
        packet
    }

    /// Creates a `decode` value.
    pub fn decode(packet: &[u8]) -> Result<Self, DiscordError> {
        if packet.len() < Self::LEN {
            return Err(invalid_data_error(format!(
                "voice discovery packet must be at least {} bytes",
                Self::LEN
            )));
        }

        let packet_type = u16::from_be_bytes([packet[0], packet[1]]);
        if packet_type != Self::RESPONSE_TYPE {
            return Err(invalid_data_error(format!(
                "unexpected voice discovery packet type {packet_type}"
            )));
        }

        let packet_len = u16::from_be_bytes([packet[2], packet[3]]);
        if packet_len != Self::BODY_LEN {
            return Err(invalid_data_error(format!(
                "unexpected voice discovery packet length {packet_len}"
            )));
        }

        let ssrc = u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]);
        let address_end = packet[8..72]
            .iter()
            .position(|byte| *byte == 0)
            .map(|offset| offset + 8)
            .unwrap_or(72);
        let address_bytes = &packet[8..address_end];
        let address = std::str::from_utf8(address_bytes)
            .map_err(|error| invalid_data_error(format!("invalid voice discovery ip: {error}")))?
            .to_string();
        let port = u16::from_be_bytes([packet[72], packet[73]]);

        Ok(Self {
            ssrc,
            address,
            port,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API object for `AudioTrack`.
pub struct AudioTrack {
    pub id: String,
    pub source: String,
    pub title: Option<String>,
}

impl AudioTrack {
    /// Creates a `new` value.
    pub fn new(id: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            source: source.into(),
            title: None,
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
/// Typed Discord API object for `AudioPlayer`.
///
/// This is the legacy queue/bookkeeping player kept for compatibility. For an
/// actual playback pipeline (FFmpeg input, Opus encoding, 20 ms pacing, and
/// connection subscriptions) use [`player::AudioPlayer`] from the
/// [`player`] module; [`AudioTrack::to_ffmpeg_resource`] bridges tracks from
/// this API into the new one.
pub struct AudioPlayer {
    queue: VecDeque<AudioTrack>,
    current: Option<AudioTrack>,
    volume: f32,
    paused: bool,
}

impl Default for AudioPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioPlayer {
    /// Creates a `new` value.
    pub fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            current: None,
            volume: 1.0,
            paused: false,
        }
    }

    pub fn enqueue(&mut self, track: AudioTrack) {
        self.queue.push_back(track);
    }

    pub fn current(&self) -> Option<&AudioTrack> {
        self.current.as_ref()
    }

    pub fn queue_len(&self) -> usize {
        self.queue.len()
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn pause(&mut self) {
        if self.current.is_some() {
            self.paused = true;
        }
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    pub fn clear_queue(&mut self) -> usize {
        let removed = self.queue.len();
        self.queue.clear();
        removed
    }

    pub fn skip(&mut self) -> Option<&AudioTrack> {
        self.paused = false;
        self.current = self.queue.pop_front();
        self.current.as_ref()
    }

    pub fn play_next(&mut self) -> Option<&AudioTrack> {
        self.current = self.queue.pop_front();
        self.paused = false;
        self.current.as_ref()
    }

    pub fn stop(&mut self) -> Option<AudioTrack> {
        self.paused = false;
        self.current.take()
    }

    pub fn stop_all(&mut self) -> (Option<AudioTrack>, usize) {
        let current = self.stop();
        let queued = self.clear_queue();
        (current, queued)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API enum for `VoiceEvent`.
pub enum VoiceEvent {
    /// Discord API enum variant `Connecting`.
    Connecting {
        /// Guild ID for the voice connection.
        guild_id: GuildId,
        /// Voice channel ID being joined.
        channel_id: ChannelId,
    },
    /// Discord API enum variant `Connected`.
    Connected(VoiceConnectionState),
    /// Discord API enum variant `Disconnected`.
    Disconnected {
        /// Guild ID for the disconnected voice session.
        guild_id: GuildId,
    },
    /// Discord API enum variant `ServerUpdated`.
    ServerUpdated {
        /// Guild ID whose voice server data changed.
        guild_id: GuildId,
    },
    /// Discord API enum variant `SessionUpdated`.
    SessionUpdated {
        /// Guild ID whose voice session data changed.
        guild_id: GuildId,
    },
    /// Discord API enum variant `TransportConfigured`.
    TransportConfigured {
        /// Guild ID for the configured transport.
        guild_id: GuildId,
        /// Voice transport details.
        transport: VoiceTransportState,
    },
    /// Discord API enum variant `SpeakingUpdated`.
    SpeakingUpdated {
        /// Guild ID for the speaking update.
        guild_id: GuildId,
        /// Current speaking state.
        speaking: VoiceSpeakingState,
    },
    /// Discord API enum variant `PlayerStarted`.
    PlayerStarted {
        /// Guild ID for the player event.
        guild_id: GuildId,
        /// Track that started.
        track: AudioTrack,
    },
    /// Discord API enum variant `PlayerStopped`.
    PlayerStopped {
        /// Guild ID for the player event.
        guild_id: GuildId,
        /// Track that stopped.
        track: AudioTrack,
    },
    /// Discord API enum variant `PlayerPaused`.
    PlayerPaused {
        /// Guild ID for the player event.
        guild_id: GuildId,
        /// Track that paused.
        track: AudioTrack,
    },
    /// Discord API enum variant `PlayerResumed`.
    PlayerResumed {
        /// Guild ID for the player event.
        guild_id: GuildId,
        /// Track that resumed.
        track: AudioTrack,
    },
    /// Discord API enum variant `PlayerSkipped`.
    PlayerSkipped {
        /// Guild ID for the player event.
        guild_id: GuildId,
        /// Track that was skipped.
        track: AudioTrack,
    },
}

#[derive(Clone, Debug, Default)]
/// Typed Discord API object for `VoiceManager`.
pub struct VoiceManager {
    connections: HashMap<GuildId, VoiceConnectionState>,
    players: HashMap<GuildId, AudioPlayer>,
    events: Vec<VoiceEvent>,
    /// The bot's own user (from READY in a gateway client), whose voice
    /// states alone [`Self::update_own_voice_state`] applies.
    current_user_id: Option<UserId>,
    /// The latest VOICE_SERVER_UPDATE of each guild that had no tracked
    /// connection when it arrived, kept until a connection is tracked
    /// ([`Self::update_server`]). Never holds a guild that is in
    /// `connections`.
    pending_servers: HashMap<GuildId, VoiceServerUpdate>,
}

impl VoiceManager {
    /// Creates a `new` value.
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts tracking the guild's connection from `config`, replacing any
    /// tracked state. A VOICE_SERVER_UPDATE kept for the guild
    /// ([`Self::update_server`]) supplies the token and endpoint when
    /// `config` has neither.
    pub fn connect(&mut self, config: VoiceConnectionConfig) -> VoiceConnectionState {
        let guild_id = config.guild_id;
        let channel_id = config.channel_id;
        self.events.push(VoiceEvent::Connecting {
            guild_id,
            channel_id,
        });

        let pending_server = self.pending_servers.remove(&guild_id);
        let keeps_server = config.endpoint.is_none() && config.token.is_none();
        let mut state = VoiceConnectionState::from_config(config);
        if let Some(server) = pending_server.filter(|_| keeps_server) {
            state.apply_server_update(&server);
            self.events.push(VoiceEvent::ServerUpdated { guild_id });
        }
        if state.status == VoiceConnectionStatus::Connected {
            self.events.push(VoiceEvent::Connected(state.clone()));
        }

        self.connections.insert(guild_id, state.clone());
        self.players.entry(guild_id).or_default();
        state
    }

    pub fn disconnect(&mut self, guild_id: GuildId) -> Option<VoiceConnectionState> {
        self.players.remove(&guild_id);
        self.pending_servers.remove(&guild_id);
        let mut state = self.connections.remove(&guild_id)?;
        state.mark_disconnected();
        self.events.push(VoiceEvent::Disconnected { guild_id });
        Some(state)
    }

    /// Applies a VOICE_SERVER_UPDATE (voice token and endpoint) to the
    /// guild's tracked connection and returns it.
    ///
    /// Discord sends the VOICE_SERVER_UPDATE and the bot's own
    /// VOICE_STATE_UPDATE in either order. When the guild has no tracked
    /// connection yet, the update is kept and this returns `None`; the
    /// voice state that creates the connection ([`Self::update_voice_state`])
    /// or [`Self::connect`] applies it. A later server update replaces a
    /// kept one, one with a null endpoint (the server went away) drops it,
    /// and so do a voice state with no channel (a leave) and
    /// [`Self::disconnect`].
    ///
    /// [Decision Log]
    /// - Purpose: a join where the server update comes first must still end
    ///   with a complete connection (session ID, token, endpoint); before,
    ///   the update was dropped and `connect_voice_runtime*` failed.
    /// - Constraint: VOICE_STATE_UPDATE for a guild with no connection
    ///   already creates one, so the state needs no buffer of its own; a
    ///   server update has no channel to create one with.
    /// - Alternatives: track the guild in `Context::join_voice` only (misses
    ///   joins sent another way, and a server update after `disconnect`); a
    ///   connection without a channel (changes the public state type).
    /// - Chosen: keep the latest server update per untracked guild, and apply
    ///   it when the guild's connection is created.
    /// - Trade-offs: one kept update per guild until it is applied or
    ///   dropped; Discord sends server updates only for the bot's own voice
    ///   connections, so these are the bot's joins.
    pub fn update_server(
        &mut self,
        update: impl Into<VoiceServerUpdate>,
    ) -> Option<VoiceConnectionState> {
        let update = update.into();
        let Some(state) = self.connections.get_mut(&update.guild_id) else {
            if update.endpoint.is_some() {
                self.pending_servers.insert(update.guild_id, update);
            } else {
                self.pending_servers.remove(&update.guild_id);
            }
            return None;
        };
        let was_disconnected = state.status == VoiceConnectionStatus::Disconnected;
        state.apply_server_update(&update);
        let guild_id = state.guild_id;
        self.events.push(VoiceEvent::ServerUpdated { guild_id });
        if !was_disconnected && state.status == VoiceConnectionStatus::Disconnected {
            self.events.push(VoiceEvent::Disconnected { guild_id });
        }
        if state.status == VoiceConnectionStatus::Connected {
            self.events.push(VoiceEvent::Connected(state.clone()));
        }
        Some(state.clone())
    }

    /// Sets the bot's own user, so [`Self::update_own_voice_state`] ignores
    /// other members' voice states. A gateway client sets it from READY.
    pub fn set_current_user(&mut self, user_id: UserId) {
        self.current_user_id = Some(user_id);
    }

    /// The bot's own user, if known.
    pub fn current_user(&self) -> Option<UserId> {
        self.current_user_id
    }

    /// Like [`Self::update_voice_state`], for the bot's own voice state only.
    ///
    /// VOICE_STATE_UPDATE arrives for every member of a guild, and a
    /// connection is tracked per guild, so another member joining or moving
    /// would replace the bot's channel and session ID, and another member
    /// leaving would clear the bot's connection. This applies `update` only
    /// when it is the [current user](Self::set_current_user)'s, and returns
    /// `None` otherwise. Without a current user it applies every update, as
    /// `update_voice_state` does.
    ///
    /// [Decision Log]
    /// - Purpose: keep the session ID, channel, and token the voice runtime
    ///   authenticates with the bot's own (`Context::connect_voice_runtime*`).
    /// - Constraint: `update_voice_state` is public and applies any member's
    ///   state; 3.0.0 code may call it that way.
    /// - Alternatives: change `update_voice_state` (changes a public method's
    ///   behaviour); filter in the gateway pipeline only (manual
    ///   `VoiceManager` users keep the problem); a filtering method next to
    ///   it.
    /// - Chosen: this method plus `set_current_user`; the gateway pipeline
    ///   sets the user from READY and uses it.
    /// - Trade-offs: before READY (or without `set_current_user`) every
    ///   update still applies.
    pub fn update_own_voice_state(&mut self, update: &VoiceState) -> Option<VoiceConnectionState> {
        match self.current_user_id {
            Some(current) if update.user_id != Some(current) => None,
            _ => self.update_voice_state(update),
        }
    }

    /// Applies a member's VOICE_STATE_UPDATE (channel and session ID) to the
    /// guild's connection, creating it when the guild has none and the
    /// state has a channel. A server update kept for the guild
    /// ([`Self::update_server`]) is applied to a connection created here,
    /// and dropped when the state has no channel (a leave).
    pub fn update_voice_state(&mut self, update: &VoiceState) -> Option<VoiceConnectionState> {
        let guild_id = update.guild_id?;
        if update.channel_id.is_none() {
            self.pending_servers.remove(&guild_id);
        }
        let state = match self.connections.get_mut(&guild_id) {
            Some(state) => state,
            None => {
                let channel_id = update.channel_id?;
                let mut state = VoiceConnectionState::from_config(VoiceConnectionConfig::new(
                    guild_id, channel_id,
                ));
                if let Some(server) = self.pending_servers.remove(&guild_id) {
                    state.apply_server_update(&server);
                    self.events.push(VoiceEvent::ServerUpdated { guild_id });
                }
                self.players.entry(guild_id).or_default();
                self.connections.entry(guild_id).or_insert(state)
            }
        };

        let was_disconnected = state.status == VoiceConnectionStatus::Disconnected;
        state.apply_voice_state(update);
        self.events.push(VoiceEvent::SessionUpdated { guild_id });
        if !was_disconnected && state.status == VoiceConnectionStatus::Disconnected {
            self.events.push(VoiceEvent::Disconnected { guild_id });
        }
        if state.status == VoiceConnectionStatus::Connected {
            self.events.push(VoiceEvent::Connected(state.clone()));
        }
        Some(state.clone())
    }

    pub fn configure_transport(
        &mut self,
        guild_id: GuildId,
        transport: VoiceTransportState,
    ) -> Option<VoiceTransportState> {
        let state = self.connections.get_mut(&guild_id)?;
        state.set_transport(transport.clone());
        self.events.push(VoiceEvent::TransportConfigured {
            guild_id,
            transport: transport.clone(),
        });
        Some(transport)
    }

    pub fn set_speaking(
        &mut self,
        guild_id: GuildId,
        speaking: VoiceSpeakingState,
    ) -> Option<VoiceSpeakingState> {
        let state = self.connections.get_mut(&guild_id)?;
        state.set_speaking(speaking.clone());
        self.events.push(VoiceEvent::SpeakingUpdated {
            guild_id,
            speaking: speaking.clone(),
        });
        Some(speaking)
    }

    pub fn identify_command(
        &self,
        guild_id: GuildId,
        user_id: UserId,
    ) -> Option<VoiceGatewayCommand> {
        let connection = self.connections.get(&guild_id)?;
        Some(VoiceGatewayCommand::Identify {
            server_id: guild_id,
            user_id,
            session_id: connection.session_id.clone()?,
            token: connection.token.clone()?,
        })
    }

    pub fn runtime_config(&self, guild_id: GuildId, user_id: UserId) -> Option<VoiceRuntimeConfig> {
        let connection = self.connections.get(&guild_id)?;
        Some(VoiceRuntimeConfig::new(
            guild_id,
            user_id,
            connection.session_id.clone()?,
            connection.token.clone()?,
            connection.endpoint.clone()?,
        ))
    }

    /// The options for connecting the guild's voice runtime with
    /// [`connect_with_options`](crate::voice_runtime::connect_with_options)
    /// (`connect_voice_runtime_with_options`), so that it runs DAVE end-to-end
    /// encryption: the connection's channel, which DAVE uses as its MLS
    /// group.
    pub fn runtime_options(&self, guild_id: GuildId) -> Option<VoiceConnectOptions> {
        let connection = self.connections.get(&guild_id)?;
        Some(VoiceConnectOptions::new(connection.channel_id))
    }

    pub fn resume_command(&self, guild_id: GuildId) -> Option<VoiceGatewayCommand> {
        let connection = self.connections.get(&guild_id)?;
        Some(VoiceGatewayCommand::Resume {
            server_id: guild_id,
            session_id: connection.session_id.clone()?,
            token: connection.token.clone()?,
        })
    }

    pub fn select_protocol_command(&self, guild_id: GuildId) -> Option<VoiceGatewayCommand> {
        let transport = self.connections.get(&guild_id)?.transport.clone()?;
        Some(VoiceGatewayCommand::SelectProtocol(
            VoiceSelectProtocolCommand::new(
                transport.protocol,
                VoiceSelectProtocolData::new(transport.ip, transport.port, transport.mode),
            ),
        ))
    }

    pub fn speaking_command(
        &mut self,
        guild_id: GuildId,
        flags: VoiceSpeakingFlags,
        delay: u32,
    ) -> Option<VoiceGatewayCommand> {
        let transport = self.connections.get(&guild_id)?.transport.clone()?;
        self.set_speaking(guild_id, VoiceSpeakingState::new(flags, delay))?;
        Some(VoiceGatewayCommand::Speaking(
            VoiceSpeakingCommand::new(transport.ssrc)
                .speaking(flags)
                .delay(delay),
        ))
    }

    pub fn connection(&self, guild_id: GuildId) -> Option<&VoiceConnectionState> {
        self.connections.get(&guild_id)
    }

    pub fn player(&self, guild_id: GuildId) -> Option<&AudioPlayer> {
        self.players.get(&guild_id)
    }

    pub fn enqueue(&mut self, guild_id: GuildId, track: AudioTrack) -> Option<usize> {
        let player = self.players.get_mut(&guild_id)?;
        player.enqueue(track);
        Some(player.queue_len())
    }

    pub fn start_next(&mut self, guild_id: GuildId) -> Option<&AudioTrack> {
        let player = self.players.get_mut(&guild_id)?;
        let started_track = player.play_next().cloned()?;
        self.events.push(VoiceEvent::PlayerStarted {
            guild_id,
            track: started_track,
        });
        player.current()
    }

    pub fn stop(&mut self, guild_id: GuildId) -> Option<AudioTrack> {
        let player = self.players.get_mut(&guild_id)?;
        let stopped_track = player.stop()?;
        self.events.push(VoiceEvent::PlayerStopped {
            guild_id,
            track: stopped_track.clone(),
        });
        Some(stopped_track)
    }

    pub fn pause(&mut self, guild_id: GuildId) -> Option<&AudioTrack> {
        let player = self.players.get_mut(&guild_id)?;
        player.pause();
        let paused_track = player.current().cloned()?;
        self.events.push(VoiceEvent::PlayerPaused {
            guild_id,
            track: paused_track,
        });
        player.current()
    }

    pub fn resume(&mut self, guild_id: GuildId) -> Option<&AudioTrack> {
        let player = self.players.get_mut(&guild_id)?;
        player.resume();
        let resumed_track = player.current().cloned()?;
        self.events.push(VoiceEvent::PlayerResumed {
            guild_id,
            track: resumed_track,
        });
        player.current()
    }

    pub fn skip(&mut self, guild_id: GuildId) -> Option<&AudioTrack> {
        let player = self.players.get_mut(&guild_id)?;
        let skipped_track = player.current().cloned();
        let next_track = player.skip().cloned()?;
        if let Some(track) = skipped_track {
            self.events
                .push(VoiceEvent::PlayerSkipped { guild_id, track });
        }
        self.events.push(VoiceEvent::PlayerStarted {
            guild_id,
            track: next_track,
        });
        player.current()
    }

    pub fn clear_queue(&mut self, guild_id: GuildId) -> Option<usize> {
        self.players
            .get_mut(&guild_id)
            .map(AudioPlayer::clear_queue)
    }

    pub fn set_volume(&mut self, guild_id: GuildId, volume: f32) -> Option<f32> {
        let player = self.players.get_mut(&guild_id)?;
        player.set_volume(volume);
        Some(player.volume())
    }

    pub fn events(&self) -> &[VoiceEvent] {
        &self.events
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AudioTrack, VoiceConnectionConfig, VoiceConnectionState, VoiceConnectionStatus,
        VoiceEncryptionMode, VoiceGatewayCommand, VoiceGatewayHello, VoiceGatewayReady,
        VoiceManager, VoiceSelectProtocolCommand, VoiceSpeakingCommand, VoiceSpeakingFlags,
        VoiceTransportProtocol, VoiceTransportState, VoiceUdpDiscoveryPacket,
    };
    use crate::model::test_id;
    use crate::model::{VoiceServerUpdate, VoiceState};

    #[test]
    fn voice_manager_promotes_gateway_updates_into_ready_connection() {
        let mut manager = VoiceManager::new();
        let guild_id = test_id(1);
        let channel_id = test_id(2);

        let state = manager.connect(VoiceConnectionConfig::new(guild_id, channel_id));
        assert_eq!(state.status, VoiceConnectionStatus::Connecting);

        manager.update_voice_state(&VoiceState {
            guild_id: Some(guild_id),
            channel_id: Some(test_id(2)),
            session_id: Some("session".to_string()),
            self_mute: false,
            self_deaf: false,
            ..VoiceState::default()
        });
        manager.update_server(VoiceServerUpdate {
            guild_id,
            token: "token".to_string(),
            endpoint: Some("voice.discord.media".to_string()),
        });
        manager.configure_transport(
            guild_id,
            VoiceTransportState::udp(
                "127.0.0.1",
                5000,
                VoiceEncryptionMode::aead_aes256_gcm_rtpsize(),
                42,
            ),
        );

        let identify = manager
            .identify_command(guild_id, test_id(3))
            .expect("identify command should be available after voice session is ready");
        assert_eq!(identify.opcode().code(), 0);

        let speaking = manager
            .speaking_command(guild_id, VoiceSpeakingFlags::MICROPHONE, 0)
            .expect("speaking command should use configured transport");
        assert_eq!(speaking.opcode().code(), 5);
        assert_eq!(
            manager.connection(guild_id).unwrap().status,
            VoiceConnectionStatus::Connected
        );
    }

    #[test]
    fn voice_udp_discovery_packet_decodes_discord_response_shape() {
        let mut packet = VoiceUdpDiscoveryPacket::request(1337);
        let address = b"203.0.113.7";
        packet[..2].copy_from_slice(&VoiceUdpDiscoveryPacket::RESPONSE_TYPE.to_be_bytes());
        packet[2..4].copy_from_slice(&VoiceUdpDiscoveryPacket::BODY_LEN.to_be_bytes());
        packet[8..8 + address.len()].copy_from_slice(address);
        packet[72..74].copy_from_slice(&5000_u16.to_be_bytes());

        let decoded = VoiceUdpDiscoveryPacket::decode(&packet).unwrap();
        assert_eq!(decoded.ssrc, 1337);
        assert_eq!(decoded.address, "203.0.113.7");
        assert_eq!(decoded.port, 5000);
    }

    #[test]
    fn voice_gateway_command_payloads_keep_expected_wire_shape() {
        let payload = VoiceGatewayCommand::Heartbeat { nonce: 99 }.payload();
        assert_eq!(payload["op"], serde_json::json!(3));
        assert_eq!(payload["d"], serde_json::json!(99));
    }

    #[test]
    fn voice_gateway_command_payloads_cover_all_variants() {
        let commands = [
            (
                VoiceGatewayCommand::Identify {
                    server_id: test_id(1),
                    user_id: test_id(2),
                    session_id: "session".to_string(),
                    token: "token".to_string(),
                },
                0,
                serde_json::json!({
                    "server_id": "1",
                    "user_id": "2",
                    "session_id": "session",
                    "token": "token",
                }),
            ),
            (
                VoiceGatewayCommand::Resume {
                    server_id: test_id(1),
                    session_id: "session".to_string(),
                    token: "token".to_string(),
                },
                7,
                serde_json::json!({
                    "server_id": "1",
                    "session_id": "session",
                    "token": "token",
                }),
            ),
            (
                VoiceGatewayCommand::SelectProtocol(VoiceSelectProtocolCommand::udp(
                    "203.0.113.7",
                    5000,
                    VoiceEncryptionMode::aead_aes256_gcm_rtpsize(),
                )),
                1,
                serde_json::json!({
                    "protocol": "udp",
                    "data": {
                        "address": "203.0.113.7",
                        "port": 5000,
                        "mode": "aead_aes256_gcm_rtpsize",
                    }
                }),
            ),
            (
                VoiceGatewayCommand::Speaking(
                    VoiceSpeakingCommand::new(42)
                        .speaking(VoiceSpeakingFlags::PRIORITY)
                        .delay(5),
                ),
                5,
                serde_json::json!({
                    "speaking": VoiceSpeakingFlags::PRIORITY.bits(),
                    "delay": 5,
                    "ssrc": 42,
                }),
            ),
        ];

        for (command, opcode, data) in commands {
            let payload = command.payload();
            assert_eq!(command.opcode().code(), opcode);
            assert_eq!(payload["op"], serde_json::json!(opcode));
            assert_eq!(payload["d"], data);
        }
    }

    #[test]
    fn voice_gateway_dave_command_payloads_match_json_and_binary_wire_shapes() {
        let transition_ready =
            VoiceGatewayCommand::DaveProtocolTransitionReady { transition_id: 77 };
        assert_eq!(transition_ready.opcode().code(), 23);
        assert_eq!(transition_ready.payload()["op"], serde_json::json!(23));
        assert_eq!(
            transition_ready.payload()["d"],
            serde_json::json!({ "transition_id": 77 })
        );
        assert_eq!(transition_ready.binary_payload(), None);

        let key_package = VoiceGatewayCommand::DaveMlsKeyPackage {
            key_package: vec![1, 2, 3],
        };
        assert_eq!(key_package.opcode().code(), 26);
        assert_eq!(key_package.binary_payload(), Some(vec![26, 1, 2, 3]));

        let commit_welcome = VoiceGatewayCommand::DaveMlsCommitWelcome {
            commit: vec![4, 5],
            welcome: Some(vec![6, 7]),
        };
        assert_eq!(commit_welcome.opcode().code(), 28);
        assert_eq!(commit_welcome.binary_payload(), Some(vec![28, 4, 5, 6, 7]));

        let invalid = VoiceGatewayCommand::DaveMlsInvalidCommitWelcome { transition_id: 88 };
        assert_eq!(invalid.opcode().code(), 31);
        assert_eq!(invalid.payload()["op"], serde_json::json!(31));
        assert_eq!(
            invalid.payload()["d"],
            serde_json::json!({ "transition_id": 88 })
        );
        assert_eq!(invalid.binary_payload(), None);
    }

    #[test]
    fn voice_player_queue_still_works_with_transport_state() {
        let mut manager = VoiceManager::new();
        manager.connect(
            VoiceConnectionConfig::new(test_id(1), test_id(2))
                .session_id("session")
                .token("token")
                .endpoint("voice.discord.media"),
        );

        manager
            .enqueue(
                test_id(1),
                AudioTrack::new("track-1", "memory://track").title("Track 1"),
            )
            .unwrap();
        let current = manager.start_next(test_id(1)).unwrap();
        assert_eq!(current.id, "track-1");
    }

    #[test]
    fn voice_state_disconnect_clears_runtime_state_and_marks_disconnected() {
        let mut manager = VoiceManager::new();
        let guild_id = test_id(1);

        manager.connect(
            VoiceConnectionConfig::new(guild_id, test_id(2))
                .session_id("session")
                .token("token")
                .endpoint("voice.discord.media"),
        );
        manager.configure_transport(
            guild_id,
            VoiceTransportState::udp(
                "127.0.0.1",
                5000,
                VoiceEncryptionMode::aead_aes256_gcm_rtpsize(),
                42,
            ),
        );
        manager.set_speaking(
            guild_id,
            super::VoiceSpeakingState::new(VoiceSpeakingFlags::MICROPHONE, 0),
        );

        let state = manager
            .update_voice_state(&VoiceState {
                guild_id: Some(guild_id),
                channel_id: None,
                session_id: None,
                self_mute: true,
                self_deaf: true,
                ..VoiceState::default()
            })
            .expect("disconnect update should keep tracked state");

        assert_eq!(state.status, VoiceConnectionStatus::Disconnected);
        assert_eq!(state.endpoint, None);
        assert_eq!(state.session_id, None);
        assert_eq!(state.token, None);
        assert_eq!(state.transport, None);
        assert_eq!(state.speaking, None);
        assert_eq!(manager.identify_command(guild_id, test_id(3)), None);
        assert!(matches!(
            manager.events().last(),
            Some(super::VoiceEvent::Disconnected { guild_id: event_guild_id }) if *event_guild_id == guild_id
        ));

        let tracked = manager.connection(guild_id).unwrap();
        assert_eq!(tracked.status, VoiceConnectionStatus::Disconnected);
        assert_eq!(tracked.endpoint, None);
        assert_eq!(tracked.session_id, None);
        assert_eq!(tracked.token, None);
        assert_eq!(tracked.transport, None);
        assert_eq!(tracked.speaking, None);
    }

    #[test]
    fn voice_server_endpoint_loss_clears_runtime_state_and_marks_disconnected() {
        let mut manager = VoiceManager::new();
        let guild_id = test_id(1);

        manager.connect(
            VoiceConnectionConfig::new(guild_id, test_id(2))
                .session_id("session")
                .token("token")
                .endpoint("voice.discord.media"),
        );
        manager.configure_transport(
            guild_id,
            VoiceTransportState::udp(
                "127.0.0.1",
                5000,
                VoiceEncryptionMode::aead_aes256_gcm_rtpsize(),
                42,
            ),
        );
        manager.set_speaking(
            guild_id,
            super::VoiceSpeakingState::new(VoiceSpeakingFlags::MICROPHONE, 0),
        );

        let state = manager
            .update_server(VoiceServerUpdate {
                guild_id,
                token: "replacement-token".to_string(),
                endpoint: None,
            })
            .expect("server update should keep tracked state");

        assert_eq!(state.status, VoiceConnectionStatus::Disconnected);
        assert_eq!(state.endpoint, None);
        assert_eq!(state.session_id, None);
        assert_eq!(state.token, None);
        assert_eq!(state.transport, None);
        assert_eq!(state.speaking, None);
        assert_eq!(manager.resume_command(guild_id), None);
        assert_eq!(manager.runtime_config(guild_id, test_id(3)), None);
        assert!(matches!(
            manager.events().last(),
            Some(super::VoiceEvent::Disconnected { guild_id: event_guild_id }) if *event_guild_id == guild_id
        ));

        let tracked = manager.connection(guild_id).unwrap();
        assert_eq!(tracked.status, VoiceConnectionStatus::Disconnected);
        assert_eq!(tracked.endpoint, None);
        assert_eq!(tracked.session_id, None);
        assert_eq!(tracked.token, None);
        assert_eq!(tracked.transport, None);
        assert_eq!(tracked.speaking, None);
    }

    #[test]
    fn voice_udp_discovery_packet_rejects_invalid_payloads() {
        let short_packet = [0_u8; VoiceUdpDiscoveryPacket::LEN - 1];
        let short_error = VoiceUdpDiscoveryPacket::decode(&short_packet).unwrap_err();
        assert!(short_error
            .to_string()
            .contains("voice discovery packet must be at least"));

        let mut wrong_type = VoiceUdpDiscoveryPacket::request(7);
        wrong_type[..2].copy_from_slice(&9_u16.to_be_bytes());
        let wrong_type_error = VoiceUdpDiscoveryPacket::decode(&wrong_type).unwrap_err();
        assert!(wrong_type_error
            .to_string()
            .contains("unexpected voice discovery packet type 9"));

        let mut wrong_length = VoiceUdpDiscoveryPacket::request(7);
        wrong_length[..2].copy_from_slice(&VoiceUdpDiscoveryPacket::RESPONSE_TYPE.to_be_bytes());
        wrong_length[2..4].copy_from_slice(&12_u16.to_be_bytes());
        let wrong_length_error = VoiceUdpDiscoveryPacket::decode(&wrong_length).unwrap_err();
        assert!(wrong_length_error
            .to_string()
            .contains("unexpected voice discovery packet length 12"));

        let mut invalid_address = VoiceUdpDiscoveryPacket::request(7);
        invalid_address[..2].copy_from_slice(&VoiceUdpDiscoveryPacket::RESPONSE_TYPE.to_be_bytes());
        invalid_address[2..4].copy_from_slice(&VoiceUdpDiscoveryPacket::BODY_LEN.to_be_bytes());
        invalid_address[8] = 0xff;
        let invalid_address_error = VoiceUdpDiscoveryPacket::decode(&invalid_address).unwrap_err();
        assert!(invalid_address_error
            .to_string()
            .contains("invalid voice discovery ip"));
    }

    #[test]
    fn voice_connection_state_stays_connecting_until_all_runtime_fields_exist() {
        let config =
            VoiceConnectionConfig::new(test_id(1), test_id(2)).endpoint("voice.discord.media");
        let mut state = VoiceConnectionState::from_config(config);
        assert_eq!(state.status, VoiceConnectionStatus::Connecting);
        assert!(!state.is_ready());

        state.set_transport(VoiceTransportState::udp(
            "127.0.0.1",
            5000,
            VoiceEncryptionMode::aead_aes256_gcm_rtpsize(),
            42,
        ));
        state.set_speaking(super::VoiceSpeakingState::new(
            VoiceSpeakingFlags::MICROPHONE,
            0,
        ));

        state.apply_server_update(&VoiceServerUpdate {
            guild_id: test_id(1),
            token: "token".to_string(),
            endpoint: Some("voice-next.discord.media".to_string()),
        });
        assert_eq!(state.status, VoiceConnectionStatus::Connecting);
        assert_eq!(state.endpoint.as_deref(), Some("voice-next.discord.media"));
        assert_eq!(state.token.as_deref(), Some("token"));
        assert_eq!(state.transport, None);
        assert_eq!(state.speaking, None);

        state.apply_voice_state(&VoiceState {
            guild_id: Some(test_id(1)),
            channel_id: Some(test_id(2)),
            session_id: Some("session".to_string()),
            self_mute: true,
            self_deaf: false,
            ..VoiceState::default()
        });
        assert!(state.is_ready());
        assert_eq!(state.status, VoiceConnectionStatus::Connected);
        assert_eq!(state.session_id.as_deref(), Some("session"));
        assert!(state.self_mute);
        assert!(!state.self_deaf);
    }

    #[test]
    fn voice_manager_handles_missing_updates_and_disconnect_cleans_state() {
        let mut manager = VoiceManager::new();
        assert_eq!(manager.update_voice_state(&VoiceState::default()), None);
        assert_eq!(
            manager.update_voice_state(&VoiceState {
                guild_id: Some(test_id(1)),
                ..VoiceState::default()
            }),
            None
        );

        manager.connect(
            VoiceConnectionConfig::new(test_id(1), test_id(2))
                .session_id("session")
                .token("token")
                .endpoint("voice.discord.media"),
        );
        manager
            .enqueue(test_id(1), AudioTrack::new("track-1", "memory://track"))
            .unwrap();

        let disconnected = manager.disconnect(test_id(1)).unwrap();
        assert_eq!(disconnected.status, VoiceConnectionStatus::Disconnected);
        assert_eq!(manager.connection(test_id(1)), None);
        assert_eq!(manager.player(test_id(1)), None);
        assert!(matches!(
            manager.events().last(),
            Some(super::VoiceEvent::Disconnected { guild_id }) if *guild_id == test_id(1)
        ));
    }

    #[test]
    fn voice_manager_command_helpers_return_none_without_required_runtime_data() {
        let mut manager = VoiceManager::new();
        manager.connect(VoiceConnectionConfig::new(test_id(1), test_id(2)));

        assert_eq!(manager.identify_command(test_id(1), test_id(3)), None);
        assert_eq!(manager.runtime_config(test_id(1), test_id(3)), None);
        assert_eq!(manager.resume_command(test_id(1)), None);
        assert_eq!(manager.select_protocol_command(test_id(1)), None);
        assert_eq!(
            manager.speaking_command(test_id(1), VoiceSpeakingFlags::MICROPHONE, 0),
            None
        );
    }

    #[test]
    fn voice_manager_records_event_order_for_connect_and_updates() {
        let mut manager = VoiceManager::new();
        let guild_id = test_id(1);
        manager.connect(
            VoiceConnectionConfig::new(guild_id, test_id(2))
                .session_id("session")
                .token("token")
                .endpoint("voice.discord.media"),
        );

        assert!(matches!(
            manager.events(),
            [
                super::VoiceEvent::Connecting { guild_id: connect_guild, channel_id },
                super::VoiceEvent::Connected(state),
            ] if *connect_guild == guild_id && *channel_id == test_id(2) && state.guild_id == guild_id
        ));

        manager.update_server(VoiceServerUpdate {
            guild_id,
            token: "next-token".to_string(),
            endpoint: Some("voice-next.discord.media".to_string()),
        });
        assert!(matches!(
            &manager.events()[2..],
            [
                super::VoiceEvent::ServerUpdated { guild_id: server_guild },
                super::VoiceEvent::Connected(state),
            ] if *server_guild == guild_id && state.guild_id == guild_id
        ));

        manager.update_voice_state(&VoiceState {
            guild_id: Some(guild_id),
            channel_id: Some(test_id(2)),
            session_id: Some("next-session".to_string()),
            self_mute: false,
            self_deaf: true,
            ..VoiceState::default()
        });
        assert!(matches!(
            &manager.events()[4..],
            [
                super::VoiceEvent::SessionUpdated { guild_id: session_guild },
                super::VoiceEvent::Connected(state),
            ] if *session_guild == guild_id && state.session_id.as_deref() == Some("next-session")
        ));
    }

    #[test]
    fn voice_audio_player_controls_preserve_fifo_queue_and_current_track() {
        let mut player = super::AudioPlayer::new();
        assert_eq!(player.play_next(), None);
        assert_eq!(player.stop(), None);
        assert!(!player.is_paused());
        assert_eq!(player.volume(), 1.0);

        player.enqueue(AudioTrack::new("track-1", "memory://one"));
        player.enqueue(AudioTrack::new("track-2", "memory://two"));
        assert_eq!(player.queue_len(), 2);

        let first = player.play_next().unwrap();
        assert_eq!(first.id, "track-1");
        assert_eq!(player.queue_len(), 1);
        player.pause();
        assert!(player.is_paused());
        player.resume();
        assert!(!player.is_paused());
        player.set_volume(1.5);
        assert_eq!(player.volume(), 1.0);
        player.set_volume(0.25);
        assert_eq!(player.volume(), 0.25);

        let stopped = player.stop().unwrap();
        assert_eq!(stopped.id, "track-1");
        assert_eq!(player.queue_len(), 1);
        assert_eq!(player.current(), None);

        let second = player.play_next().unwrap().clone();
        assert_eq!(second.id, "track-2");
        assert_eq!(player.queue_len(), 0);
        assert_eq!(player.stop_all(), (Some(second), 0));
        player.enqueue(AudioTrack::new("track-3", "memory://three"));
        player.enqueue(AudioTrack::new("track-4", "memory://four"));
        assert_eq!(player.clear_queue(), 2);
        assert_eq!(player.queue_len(), 0);
    }

    #[test]
    fn voice_manager_exposes_playback_queue_controls_and_events() {
        let mut manager = VoiceManager::new();
        let guild_id = test_id(1);
        manager.connect(
            VoiceConnectionConfig::new(guild_id, test_id(2))
                .session_id("session")
                .token("token")
                .endpoint("voice.discord.media"),
        );
        manager
            .enqueue(guild_id, AudioTrack::new("track-1", "memory://one"))
            .unwrap();
        manager
            .enqueue(guild_id, AudioTrack::new("track-2", "memory://two"))
            .unwrap();

        assert_eq!(manager.set_volume(guild_id, 2.0), Some(1.0));
        assert_eq!(
            manager.start_next(guild_id).map(|track| track.id.as_str()),
            Some("track-1")
        );
        assert_eq!(
            manager.pause(guild_id).map(|track| track.id.as_str()),
            Some("track-1")
        );
        assert!(manager.player(guild_id).unwrap().is_paused());
        assert_eq!(
            manager.resume(guild_id).map(|track| track.id.as_str()),
            Some("track-1")
        );
        assert!(!manager.player(guild_id).unwrap().is_paused());
        assert_eq!(
            manager.skip(guild_id).map(|track| track.id.as_str()),
            Some("track-2")
        );
        assert_eq!(manager.clear_queue(guild_id), Some(0));
        assert!(matches!(
            manager.events(),
            events if events.iter().any(|event| matches!(
                event,
                super::VoiceEvent::PlayerPaused { track, .. } if track.id == "track-1"
            )) && events.iter().any(|event| matches!(
                event,
                super::VoiceEvent::PlayerResumed { track, .. } if track.id == "track-1"
            )) && events.iter().any(|event| matches!(
                event,
                super::VoiceEvent::PlayerSkipped { track, .. } if track.id == "track-1"
            ))
        ));
    }

    #[test]
    fn voice_builder_and_wrapper_types_serialize_expected_wire_shape() {
        assert_eq!(
            VoiceTransportProtocol::udp(),
            VoiceTransportProtocol::new("udp")
        );
        assert_eq!(
            VoiceEncryptionMode::aead_aes256_gcm_rtpsize(),
            VoiceEncryptionMode::new("aead_aes256_gcm_rtpsize")
        );
        assert_eq!(
            VoiceEncryptionMode::aead_xchacha20_poly1305_rtpsize(),
            VoiceEncryptionMode::new("aead_xchacha20_poly1305_rtpsize")
        );
        assert_eq!(VoiceSpeakingFlags::MICROPHONE.bits(), 1);
        assert_eq!(VoiceSpeakingFlags::SOUNDSHARE.bits(), 2);
        assert_eq!(VoiceSpeakingFlags::PRIORITY.bits(), 4);
        assert_eq!(VoiceGatewayHello::new(250).heartbeat_interval_ms, 250);

        let ready = VoiceGatewayReady::new(42, "127.0.0.1", 5000)
            .mode(VoiceEncryptionMode::aead_aes256_gcm_rtpsize())
            .mode(VoiceEncryptionMode::aead_xchacha20_poly1305_rtpsize())
            .heartbeat_interval_ms(250);
        assert_eq!(
            serde_json::to_value(&ready).unwrap(),
            serde_json::json!({
                "ssrc": 42,
                "ip": "127.0.0.1",
                "port": 5000,
                "modes": [
                    "aead_aes256_gcm_rtpsize",
                    "aead_xchacha20_poly1305_rtpsize"
                ],
                "heartbeat_interval_ms": 250,
            })
        );
    }

    #[test]
    fn voice_manager_update_own_voice_state_ignores_other_members() {
        let mut manager = VoiceManager::new();
        let guild_id: crate::model::GuildId = test_id(1);
        let state = |user: u64, channel: Option<u64>, session: &str| VoiceState {
            guild_id: Some(guild_id),
            channel_id: channel.map(test_id),
            user_id: Some(test_id(user)),
            session_id: Some(session.to_string()),
            ..VoiceState::default()
        };

        // Without a current user every state applies, as before.
        assert!(manager
            .update_own_voice_state(&state(9, Some(2), "nine"))
            .is_some());
        assert_eq!(manager.current_user(), None);

        manager.set_current_user(test_id(3));
        assert!(manager
            .update_own_voice_state(&state(3, Some(2), "mine"))
            .is_some());
        assert!(manager
            .update_own_voice_state(&state(9, Some(4), "other"))
            .is_none());
        assert!(manager
            .update_own_voice_state(&state(9, None, "other"))
            .is_none());
        let connection = manager.connection(guild_id).unwrap();
        assert_eq!(connection.channel_id, test_id(2));
        assert_eq!(connection.session_id.as_deref(), Some("mine"));
    }

    fn own_state(channel: Option<u64>) -> VoiceState {
        VoiceState {
            guild_id: Some(test_id(1)),
            channel_id: channel.map(test_id),
            user_id: Some(test_id(3)),
            session_id: Some("session".to_string()),
            ..VoiceState::default()
        }
    }

    fn server(token: &str, endpoint: Option<&str>) -> VoiceServerUpdate {
        VoiceServerUpdate {
            guild_id: test_id(1),
            token: token.to_string(),
            endpoint: endpoint.map(str::to_string),
        }
    }

    /// Token and endpoint of the tracked connection, and whether it is
    /// complete enough for the voice runtime.
    fn tracked_server(manager: &VoiceManager) -> (Option<String>, Option<String>, bool) {
        let connection = manager.connection(test_id(1)).unwrap();
        (
            connection.token.clone(),
            connection.endpoint.clone(),
            manager.runtime_config(test_id(1), test_id(3)).is_some(),
        )
    }

    /// Discord sends the bot's VOICE_STATE_UPDATE and the VOICE_SERVER_UPDATE
    /// in either order. A server update for an untracked guild used to be
    /// dropped, leaving a connection with a session ID but no token or
    /// endpoint once the voice state arrived.
    #[test]
    fn voice_manager_combines_server_and_state_updates_in_either_order() {
        let complete = (
            Some("token".to_string()),
            Some("voice.discord.media".to_string()),
            true,
        );

        let mut server_first = VoiceManager::new();
        server_first.set_current_user(test_id(3));
        assert!(server_first
            .update_server(server("token", Some("voice.discord.media")))
            .is_none());
        assert!(server_first.connection(test_id(1)).is_none());
        let state = server_first
            .update_own_voice_state(&own_state(Some(2)))
            .unwrap();
        assert_eq!(state.status, VoiceConnectionStatus::Connected);
        assert_eq!(tracked_server(&server_first), complete);
        assert!(matches!(
            server_first.events(),
            [
                super::VoiceEvent::ServerUpdated { .. },
                super::VoiceEvent::SessionUpdated { .. },
                super::VoiceEvent::Connected(_),
            ]
        ));
        assert_eq!(
            server_first
                .runtime_options(test_id(1))
                .map(|options| options.channel_id),
            Some(test_id(2))
        );

        let mut state_first = VoiceManager::new();
        state_first.set_current_user(test_id(3));
        state_first.update_own_voice_state(&own_state(Some(2)));
        assert!(state_first
            .update_server(server("token", Some("voice.discord.media")))
            .is_some());
        assert_eq!(tracked_server(&state_first), complete);

        // Another member's voice state does not pick up the bot's server
        // update.
        let mut other = VoiceManager::new();
        other.set_current_user(test_id(3));
        other.update_server(server("token", Some("voice.discord.media")));
        let mut others_state = own_state(Some(2));
        others_state.user_id = Some(test_id(9));
        assert!(other.update_own_voice_state(&others_state).is_none());
        other.update_own_voice_state(&own_state(Some(2)));
        assert_eq!(tracked_server(&other), complete);
    }

    #[test]
    fn voice_manager_keeps_only_the_latest_pending_server_update() {
        let mut manager = VoiceManager::new();
        manager.update_server(server("old-token", Some("old.discord.media")));
        manager.update_server(server("new-token", Some("new.discord.media")));
        manager.update_voice_state(&own_state(Some(2)));
        assert_eq!(
            tracked_server(&manager),
            (
                Some("new-token".to_string()),
                Some("new.discord.media".to_string()),
                true
            )
        );

        // A null endpoint (the server went away) drops the kept update.
        let mut manager = VoiceManager::new();
        manager.update_server(server("old-token", Some("old.discord.media")));
        assert!(manager.update_server(server("gone", None)).is_none());
        manager.update_voice_state(&own_state(Some(2)));
        assert_eq!(tracked_server(&manager), (None, None, false));
        assert_eq!(
            manager.connection(test_id(1)).unwrap().status,
            VoiceConnectionStatus::Connecting
        );
    }

    #[test]
    fn voice_manager_drops_a_pending_server_update_on_leave_or_disconnect() {
        // The bot left before its voice state arrived.
        let mut manager = VoiceManager::new();
        manager.update_server(server("token", Some("voice.discord.media")));
        assert!(manager.update_voice_state(&own_state(None)).is_none());
        manager.update_voice_state(&own_state(Some(2)));
        assert_eq!(tracked_server(&manager), (None, None, false));

        // Disconnecting an untracked guild drops it too.
        let mut manager = VoiceManager::new();
        manager.update_server(server("token", Some("voice.discord.media")));
        assert!(manager.disconnect(test_id(1)).is_none());
        manager.update_voice_state(&own_state(Some(2)));
        assert_eq!(tracked_server(&manager), (None, None, false));
    }

    #[test]
    fn voice_manager_connect_applies_a_pending_server_update() {
        let mut manager = VoiceManager::new();
        manager.update_server(server("token", Some("voice.discord.media")));
        let state = manager.connect(VoiceConnectionConfig::new(test_id(1), test_id(2)));
        assert_eq!(state.token.as_deref(), Some("token"));
        assert_eq!(state.endpoint.as_deref(), Some("voice.discord.media"));
        assert_eq!(state.status, VoiceConnectionStatus::Connecting);
        manager.update_voice_state(&own_state(Some(2)));
        assert!(tracked_server(&manager).2);

        // A config with its own token or endpoint wins, and the kept update
        // is dropped rather than applied later.
        let mut manager = VoiceManager::new();
        manager.update_server(server("kept", Some("kept.discord.media")));
        let state = manager.connect(
            VoiceConnectionConfig::new(test_id(1), test_id(2))
                .token("explicit")
                .endpoint("explicit.discord.media"),
        );
        assert_eq!(state.token.as_deref(), Some("explicit"));
        manager.disconnect(test_id(1));
        manager.update_voice_state(&own_state(Some(2)));
        assert_eq!(tracked_server(&manager), (None, None, false));
    }
}
