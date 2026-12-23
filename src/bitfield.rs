use std::fmt;
use std::marker::PhantomData;
use std::ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign, BitXor, BitXorAssign, Not, Sub};

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Trait defining the flags for a specific BitField type.
///
/// Implement this for a zero-sized marker type to create a typed BitField.
pub trait BitFieldFlags:
    Copy + Clone + fmt::Debug + PartialEq + Eq + Send + Sync + 'static
{
    /// All defined flag bits as `(bit_value, name)` pairs.
    const BITS: &'static [(u64, &'static str)];

    /// Whether the set is written to JSON as a decimal string (`"8"`) rather
    /// than a number (`8`).
    ///
    /// Discord sends and expects permissions as strings (they exceed what
    /// some JSON parsers hold exactly) and every other bitfield (message,
    /// channel, user flags, intents, capabilities) as numbers. Only
    /// [`PermissionFlags`] sets this. Reading accepts both shapes either way.
    const STRING_ENCODED: bool = false;
}

/// A generic bitfield type with named flags, paralleling discord.js's `BitField`.
///
/// # Examples
/// ```
/// use discordrs::bitfield::{BitField, BitFieldFlags};
///
/// #[derive(Copy, Clone, Debug, PartialEq, Eq)]
/// struct MyFlags;
/// impl BitFieldFlags for MyFlags {
///     const BITS: &'static [(u64, &'static str)] = &[
///         (1 << 0, "READ"),
///         (1 << 1, "WRITE"),
///     ];
/// }
///
/// type MyBitField = BitField<MyFlags>;
/// let bf = MyBitField::from_bits(1 << 0);
/// assert!(bf.contains(1 << 0));
/// assert!(!bf.contains(1 << 1));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BitField<T: BitFieldFlags>(u64, PhantomData<T>);

impl<T: BitFieldFlags> BitField<T> {
    /// Create a BitField from raw bits.
    pub const fn from_bits(bits: u64) -> Self {
        Self(bits, PhantomData)
    }

    /// Returns the raw bit value.
    pub const fn bits(self) -> u64 {
        self.0
    }

    /// Returns `true` if the specified flag bit is set.
    pub const fn contains(self, flag: u64) -> bool {
        (self.0 & flag) == flag
    }

    /// Alias for `contains`.
    pub const fn is_set(self, flag: u64) -> bool {
        self.contains(flag)
    }

    /// Sets the specified flag bit, returning a new BitField (`self` is not
    /// changed; use `|=` to update in place).
    #[must_use = "add returns a new set; use `|=` to change this one"]
    pub const fn add(self, flag: u64) -> Self {
        Self(self.0 | flag, PhantomData)
    }

    /// Clears the specified flag bit, returning a new BitField (`self` is not
    /// changed; write `set = set.remove(flag)` or `set = set - flag`).
    ///
    /// The 2.x `PermissionsBitField::remove` changed the set in place; with
    /// the deprecated alias this method takes its place, so `#[must_use]`
    /// flags old call sites that drop the result.
    #[must_use = "remove returns a new set; it does not change this one"]
    pub const fn remove(self, flag: u64) -> Self {
        Self(self.0 & !flag, PhantomData)
    }

    /// Returns a new BitField with the union of this and another.
    #[must_use = "merge returns a new set; use `|=` to change this one"]
    pub const fn merge(self, other: Self) -> Self {
        Self(self.0 | other.0, PhantomData)
    }

    /// Returns `true` if no bits are set.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Returns the bits that are set in `other` but not in `self`.
    #[must_use]
    pub const fn missing(self, other: Self) -> Self {
        Self((!self.0) & other.0, PhantomData)
    }

    /// Returns a BitField with all defined bits set.
    pub fn all() -> Self {
        let mut bits = 0u64;
        let mut i = 0;
        while i < T::BITS.len() {
            bits |= T::BITS[i].0;
            i += 1;
        }
        Self(bits, PhantomData)
    }

    /// Returns `true` if any of the specified flags are set.
    pub const fn any(self, flags: u64) -> bool {
        (self.0 & flags) != 0
    }

    /// Returns `true` if all of the specified flags are set.
    pub const fn has_all(self, flags: u64) -> bool {
        (self.0 & flags) == flags
    }

    /// Returns the names of all set flags.
    pub fn flag_names(self) -> Vec<&'static str> {
        T::BITS
            .iter()
            .filter(|(bit, _)| self.contains(*bit))
            .map(|(_, name)| *name)
            .collect()
    }

    /// Serialize this bitfield as a string (Discord API format).
    pub fn to_api_string(self) -> String {
        self.0.to_string()
    }
}

impl<T: BitFieldFlags> Default for BitField<T> {
    fn default() -> Self {
        Self(0, PhantomData)
    }
}

// --- Operator overloads ---

impl<T: BitFieldFlags> BitOr for BitField<T> {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0, PhantomData)
    }
}

impl<T: BitFieldFlags> BitOr<u64> for BitField<T> {
    type Output = Self;
    fn bitor(self, rhs: u64) -> Self::Output {
        Self(self.0 | rhs, PhantomData)
    }
}

impl<T: BitFieldFlags> BitOrAssign for BitField<T> {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl<T: BitFieldFlags> BitOrAssign<u64> for BitField<T> {
    fn bitor_assign(&mut self, rhs: u64) {
        self.0 |= rhs;
    }
}

impl<T: BitFieldFlags> BitAnd for BitField<T> {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0, PhantomData)
    }
}

impl<T: BitFieldFlags> BitAnd<u64> for BitField<T> {
    type Output = Self;
    fn bitand(self, rhs: u64) -> Self::Output {
        Self(self.0 & rhs, PhantomData)
    }
}

impl<T: BitFieldFlags> BitAndAssign for BitField<T> {
    fn bitand_assign(&mut self, rhs: Self) {
        self.0 &= rhs.0;
    }
}

impl<T: BitFieldFlags> BitAndAssign<u64> for BitField<T> {
    fn bitand_assign(&mut self, rhs: u64) {
        self.0 &= rhs;
    }
}

impl<T: BitFieldFlags> BitXor for BitField<T> {
    type Output = Self;
    fn bitxor(self, rhs: Self) -> Self::Output {
        Self(self.0 ^ rhs.0, PhantomData)
    }
}

impl<T: BitFieldFlags> BitXorAssign for BitField<T> {
    fn bitxor_assign(&mut self, rhs: Self) {
        self.0 ^= rhs.0;
    }
}

impl<T: BitFieldFlags> Sub for BitField<T> {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self::Output {
        Self(self.0 & !rhs.0, PhantomData)
    }
}

impl<T: BitFieldFlags> Sub<u64> for BitField<T> {
    type Output = Self;
    fn sub(self, rhs: u64) -> Self::Output {
        Self(self.0 & !rhs, PhantomData)
    }
}

impl<T: BitFieldFlags> Not for BitField<T> {
    type Output = Self;
    fn not(self) -> Self::Output {
        Self(!self.0, PhantomData)
    }
}

impl<T: BitFieldFlags> From<u64> for BitField<T> {
    fn from(bits: u64) -> Self {
        Self(bits, PhantomData)
    }
}

impl<T: BitFieldFlags> From<BitField<T>> for u64 {
    fn from(bf: BitField<T>) -> u64 {
        bf.0
    }
}

// --- Serde: the wire shape Discord uses for each kind of set ---

// [Decision Log]
// - 목적과 의도: 비트필드를 Discord가 쓰는 JSON 모양 그대로 읽고 쓴다(설계 §2 권한 문단).
// - 기존 구현 및 제약 조건: 2.x는 모든 BitField를 문자열로 썼다. Discord는 권한만 문자열이고
//   메시지·채널·사용자 플래그, 인텐트, 게이트웨이 capabilities는 숫자다. 읽기는 문자열과
//   정수를 모두 받았고 음수 i64는 2의 보수 비트로 받아들였다.
// - 검토한 주요 대안: (1) 필드마다 `serialize_with`, (2) 별도 타입(StringBitField 등),
//   (3) `BitFieldFlags`의 연관 상수 `STRING_ENCODED`(기본 false).
// - 선택한 방식: (3). PermissionFlags만 true. 읽기는 두 모양을 계속 받고, 음수는 거부한다.
// - 다른 대안 대신 이 방식을 선택한 이유: (1)은 필드마다 잊기 쉽다. (2)는 같은 연산을 두 번
//   구현한다. (3)은 플래그 종류가 와이어 모양을 정하므로 쓰는 곳에서 고를 일이 없다.
// - 장점, 단점 및 영향: 사용자 정의 BitFieldFlags와 MessageFlags 등은 이제 숫자로 쓴다(2.x는
//   문자열). 음수 입력은 Discord가 보내지 않는 값이라 디코딩 오류다(2.x는 비트를 그대로 썼다).
impl<T: BitFieldFlags> Serialize for BitField<T> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if T::STRING_ENCODED {
            serializer.serialize_str(&self.0.to_string())
        } else {
            serializer.serialize_u64(self.0)
        }
    }
}

impl<'de, T: BitFieldFlags> Deserialize<'de> for BitField<T> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct BitFieldVisitor<T>(PhantomData<T>);

        impl<'de, T: BitFieldFlags> Visitor<'de> for BitFieldVisitor<T> {
            type Value = BitField<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a bitfield encoded as a string or integer")
            }

            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(BitField::from_bits(value))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                // Discord never sends negative sets; reading one as its
                // two's-complement bits (2.x) would invent bit 63 and up.
                u64::try_from(value)
                    .map(BitField::from_bits)
                    .map_err(|_| E::custom("invalid bitfield value: negative"))
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                value
                    .parse::<u64>()
                    .map(BitField::from_bits)
                    .map_err(|e| E::custom(format!("invalid bitfield value: {e}")))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                self.visit_str(&value)
            }
        }

        deserializer.deserialize_any(BitFieldVisitor(PhantomData))
    }
}

impl<T: BitFieldFlags> fmt::Display for BitField<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

// --- Concrete BitField flag definitions ---

/// Gateway Intents flags.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct IntentFlags;

impl BitFieldFlags for IntentFlags {
    const BITS: &'static [(u64, &'static str)] = &[
        (1 << 0, "GUILDS"),
        (1 << 1, "GUILD_MEMBERS"),
        (1 << 2, "GUILD_MODERATION"),
        (1 << 3, "GUILD_EMOJIS_AND_STICKERS"),
        (1 << 4, "GUILD_INTEGRATIONS"),
        (1 << 5, "GUILD_WEBHOOKS"),
        (1 << 6, "GUILD_INVITES"),
        (1 << 7, "GUILD_VOICE_STATES"),
        (1 << 8, "GUILD_PRESENCES"),
        (1 << 9, "GUILD_MESSAGES"),
        (1 << 10, "GUILD_MESSAGE_REACTIONS"),
        (1 << 11, "GUILD_MESSAGE_TYPING"),
        (1 << 12, "DIRECT_MESSAGES"),
        (1 << 13, "DIRECT_MESSAGE_REACTIONS"),
        (1 << 14, "DIRECT_MESSAGE_TYPING"),
        (1 << 15, "MESSAGE_CONTENT"),
        (1 << 16, "GUILD_SCHEDULED_EVENTS"),
        (1 << 20, "AUTO_MODERATION_CONFIGURATION"),
        (1 << 21, "AUTO_MODERATION_EXECUTION"),
        (1 << 24, "GUILD_MESSAGE_POLLS"),
        (1 << 25, "DIRECT_MESSAGE_POLLS"),
    ];
}

/// Gateway Intents type alias.
pub type Intents = BitField<IntentFlags>;

/// Convenience constants for Intents, matching the old `gateway_intents` module.
pub mod gateway_intents {
    use super::{BitField, IntentFlags};

    /// Bit flag constant for `GUILDS`.
    pub const GUILDS: BitField<IntentFlags> = BitField::from_bits(1 << 0);
    /// Bit flag constant for `GUILD_MEMBERS`.
    pub const GUILD_MEMBERS: BitField<IntentFlags> = BitField::from_bits(1 << 1);
    /// Bit flag constant for `GUILD_MODERATION`.
    pub const GUILD_MODERATION: BitField<IntentFlags> = BitField::from_bits(1 << 2);
    /// Bit flag constant for `GUILD_EMOJIS_AND_STICKERS`.
    pub const GUILD_EMOJIS_AND_STICKERS: BitField<IntentFlags> = BitField::from_bits(1 << 3);
    /// Bit flag constant for `GUILD_EXPRESSIONS` (current Discord name for
    /// bit 3, covering emojis, stickers, and soundboard sounds).
    pub const GUILD_EXPRESSIONS: BitField<IntentFlags> = BitField::from_bits(1 << 3);
    /// Bit flag constant for `GUILD_INTEGRATIONS`.
    pub const GUILD_INTEGRATIONS: BitField<IntentFlags> = BitField::from_bits(1 << 4);
    /// Bit flag constant for `GUILD_WEBHOOKS`.
    pub const GUILD_WEBHOOKS: BitField<IntentFlags> = BitField::from_bits(1 << 5);
    /// Bit flag constant for `GUILD_INVITES`.
    pub const GUILD_INVITES: BitField<IntentFlags> = BitField::from_bits(1 << 6);
    /// Bit flag constant for `GUILD_VOICE_STATES`.
    pub const GUILD_VOICE_STATES: BitField<IntentFlags> = BitField::from_bits(1 << 7);
    /// Bit flag constant for `GUILD_PRESENCES`.
    pub const GUILD_PRESENCES: BitField<IntentFlags> = BitField::from_bits(1 << 8);
    /// Bit flag constant for `GUILD_MESSAGES`.
    pub const GUILD_MESSAGES: BitField<IntentFlags> = BitField::from_bits(1 << 9);
    /// Bit flag constant for `GUILD_MESSAGE_REACTIONS`.
    pub const GUILD_MESSAGE_REACTIONS: BitField<IntentFlags> = BitField::from_bits(1 << 10);
    /// Bit flag constant for `GUILD_MESSAGE_TYPING`.
    pub const GUILD_MESSAGE_TYPING: BitField<IntentFlags> = BitField::from_bits(1 << 11);
    /// Bit flag constant for `DIRECT_MESSAGES`.
    pub const DIRECT_MESSAGES: BitField<IntentFlags> = BitField::from_bits(1 << 12);
    /// Bit flag constant for `DIRECT_MESSAGE_REACTIONS`.
    pub const DIRECT_MESSAGE_REACTIONS: BitField<IntentFlags> = BitField::from_bits(1 << 13);
    /// Bit flag constant for `DIRECT_MESSAGE_TYPING`.
    pub const DIRECT_MESSAGE_TYPING: BitField<IntentFlags> = BitField::from_bits(1 << 14);
    /// Bit flag constant for `MESSAGE_CONTENT`.
    pub const MESSAGE_CONTENT: BitField<IntentFlags> = BitField::from_bits(1 << 15);
    /// Bit flag constant for `GUILD_SCHEDULED_EVENTS`.
    pub const GUILD_SCHEDULED_EVENTS: BitField<IntentFlags> = BitField::from_bits(1 << 16);
    /// Bit flag constant for `AUTO_MODERATION_CONFIGURATION`.
    pub const AUTO_MODERATION_CONFIGURATION: BitField<IntentFlags> = BitField::from_bits(1 << 20);
    /// Bit flag constant for `AUTO_MODERATION_EXECUTION`.
    pub const AUTO_MODERATION_EXECUTION: BitField<IntentFlags> = BitField::from_bits(1 << 21);
    /// Bit flag constant for `GUILD_MESSAGE_POLLS`.
    pub const GUILD_MESSAGE_POLLS: BitField<IntentFlags> = BitField::from_bits(1 << 24);
    /// Bit flag constant for `DIRECT_MESSAGE_POLLS`.
    pub const DIRECT_MESSAGE_POLLS: BitField<IntentFlags> = BitField::from_bits(1 << 25);

    /// All non-privileged intents (safe for default use).
    pub const NON_PRIVILEGED: BitField<IntentFlags> = BitField::from_bits(
        (1 << 0)
            | (1 << 2)
            | (1 << 3)
            | (1 << 4)
            | (1 << 5)
            | (1 << 6)
            | (1 << 7)
            | (1 << 9)
            | (1 << 10)
            | (1 << 11)
            | (1 << 12)
            | (1 << 13)
            | (1 << 14)
            | (1 << 16)
            | (1 << 20)
            | (1 << 21)
            | (1 << 24)
            | (1 << 25),
    );

    /// All privileged intents (requires enabling in Developer Portal).
    pub const PRIVILEGED: BitField<IntentFlags> =
        BitField::from_bits((1 << 1) | (1 << 8) | (1 << 15));
}

/// Permission flags.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PermissionFlags;

impl BitFieldFlags for PermissionFlags {
    const STRING_ENCODED: bool = true;
    const BITS: &'static [(u64, &'static str)] = &[
        (1 << 0, "CREATE_INSTANT_INVITE"),
        (1 << 1, "KICK_MEMBERS"),
        (1 << 2, "BAN_MEMBERS"),
        (1 << 3, "ADMINISTRATOR"),
        (1 << 4, "MANAGE_CHANNELS"),
        (1 << 5, "MANAGE_GUILD"),
        (1 << 6, "ADD_REACTIONS"),
        (1 << 7, "VIEW_AUDIT_LOG"),
        (1 << 8, "PRIORITY_SPEAKER"),
        (1 << 9, "STREAM"),
        (1 << 10, "VIEW_CHANNEL"),
        (1 << 11, "SEND_MESSAGES"),
        (1 << 12, "SEND_TTS_MESSAGES"),
        (1 << 13, "MANAGE_MESSAGES"),
        (1 << 14, "EMBED_LINKS"),
        (1 << 15, "ATTACH_FILES"),
        (1 << 16, "READ_MESSAGE_HISTORY"),
        (1 << 17, "MENTION_EVERYONE"),
        (1 << 18, "USE_EXTERNAL_EMOJIS"),
        (1 << 19, "VIEW_GUILD_INSIGHTS"),
        (1 << 20, "CONNECT"),
        (1 << 21, "SPEAK"),
        (1 << 22, "MUTE_MEMBERS"),
        (1 << 23, "DEAFEN_MEMBERS"),
        (1 << 24, "MOVE_MEMBERS"),
        (1 << 25, "USE_VAD"),
        (1 << 26, "CHANGE_NICKNAME"),
        (1 << 27, "MANAGE_NICKNAMES"),
        (1 << 28, "MANAGE_ROLES"),
        (1 << 29, "MANAGE_WEBHOOKS"),
        (1 << 30, "MANAGE_EMOJIS_AND_STICKERS"),
        (1 << 31, "USE_APPLICATION_COMMANDS"),
        (1 << 32, "REQUEST_TO_SPEAK"),
        (1 << 33, "MANAGE_EVENTS"),
        (1 << 34, "MANAGE_THREADS"),
        (1 << 35, "CREATE_PUBLIC_THREADS"),
        (1 << 36, "CREATE_PRIVATE_THREADS"),
        (1 << 37, "USE_EXTERNAL_STICKERS"),
        (1 << 38, "SEND_MESSAGES_IN_THREADS"),
        (1 << 39, "USE_EMBEDDED_ACTIVITIES"),
        (1 << 40, "MODERATE_MEMBERS"),
        // Bits 41+ follow developers/topics/permissions.mdx (discord-api-docs
        // 3714862). Until 3.0 this table was shifted by one from bit 41 up,
        // so e.g. SEND_POLLS named bit 50 (really USE_EXTERNAL_APPS). Bit 47
        // (the retired USE_CLYDE_AI) is no longer documented; unknown bits
        // are still preserved by BitField.
        (1 << 41, "VIEW_CREATOR_MONETIZATION_ANALYTICS"),
        (1 << 42, "USE_SOUNDBOARD"),
        (1 << 43, "CREATE_GUILD_EXPRESSIONS"),
        (1 << 44, "CREATE_EVENTS"),
        (1 << 45, "USE_EXTERNAL_SOUNDS"),
        (1 << 46, "SEND_VOICE_MESSAGES"),
        (1 << 48, "SET_VOICE_CHANNEL_STATUS"),
        (1 << 49, "SEND_POLLS"),
        (1 << 50, "USE_EXTERNAL_APPS"),
        (1 << 51, "PIN_MESSAGES"),
        (1 << 52, "BYPASS_SLOWMODE"),
    ];
}

/// Permissions type alias.
pub type Permissions = BitField<PermissionFlags>;

/// Convenience constants for Permissions.
pub mod permissions {
    use super::{BitField, PermissionFlags};

    /// Bit flag constant for `CREATE_INSTANT_INVITE`.
    pub const CREATE_INSTANT_INVITE: BitField<PermissionFlags> = BitField::from_bits(1 << 0);
    /// Bit flag constant for `KICK_MEMBERS`.
    pub const KICK_MEMBERS: BitField<PermissionFlags> = BitField::from_bits(1 << 1);
    /// Bit flag constant for `BAN_MEMBERS`.
    pub const BAN_MEMBERS: BitField<PermissionFlags> = BitField::from_bits(1 << 2);
    /// Bit flag constant for `ADMINISTRATOR`.
    pub const ADMINISTRATOR: BitField<PermissionFlags> = BitField::from_bits(1 << 3);
    /// Bit flag constant for `MANAGE_CHANNELS`.
    pub const MANAGE_CHANNELS: BitField<PermissionFlags> = BitField::from_bits(1 << 4);
    /// Bit flag constant for `MANAGE_GUILD`.
    pub const MANAGE_GUILD: BitField<PermissionFlags> = BitField::from_bits(1 << 5);
    /// Bit flag constant for `ADD_REACTIONS`.
    pub const ADD_REACTIONS: BitField<PermissionFlags> = BitField::from_bits(1 << 6);
    /// Bit flag constant for `VIEW_AUDIT_LOG`.
    pub const VIEW_AUDIT_LOG: BitField<PermissionFlags> = BitField::from_bits(1 << 7);
    /// Bit flag constant for `PRIORITY_SPEAKER`.
    pub const PRIORITY_SPEAKER: BitField<PermissionFlags> = BitField::from_bits(1 << 8);
    /// Bit flag constant for `STREAM`.
    pub const STREAM: BitField<PermissionFlags> = BitField::from_bits(1 << 9);
    /// Bit flag constant for `VIEW_CHANNEL`.
    pub const VIEW_CHANNEL: BitField<PermissionFlags> = BitField::from_bits(1 << 10);
    /// Bit flag constant for `SEND_MESSAGES`.
    pub const SEND_MESSAGES: BitField<PermissionFlags> = BitField::from_bits(1 << 11);
    /// Bit flag constant for `SEND_TTS_MESSAGES`.
    pub const SEND_TTS_MESSAGES: BitField<PermissionFlags> = BitField::from_bits(1 << 12);
    /// Bit flag constant for `MANAGE_MESSAGES`.
    pub const MANAGE_MESSAGES: BitField<PermissionFlags> = BitField::from_bits(1 << 13);
    /// Bit flag constant for `EMBED_LINKS`.
    pub const EMBED_LINKS: BitField<PermissionFlags> = BitField::from_bits(1 << 14);
    /// Bit flag constant for `ATTACH_FILES`.
    pub const ATTACH_FILES: BitField<PermissionFlags> = BitField::from_bits(1 << 15);
    /// Bit flag constant for `READ_MESSAGE_HISTORY`.
    pub const READ_MESSAGE_HISTORY: BitField<PermissionFlags> = BitField::from_bits(1 << 16);
    /// Bit flag constant for `MENTION_EVERYONE`.
    pub const MENTION_EVERYONE: BitField<PermissionFlags> = BitField::from_bits(1 << 17);
    /// Bit flag constant for `USE_EXTERNAL_EMOJIS`.
    pub const USE_EXTERNAL_EMOJIS: BitField<PermissionFlags> = BitField::from_bits(1 << 18);
    /// Bit flag constant for `VIEW_GUILD_INSIGHTS`.
    pub const VIEW_GUILD_INSIGHTS: BitField<PermissionFlags> = BitField::from_bits(1 << 19);
    /// Bit flag constant for `CONNECT`.
    pub const CONNECT: BitField<PermissionFlags> = BitField::from_bits(1 << 20);
    /// Bit flag constant for `SPEAK`.
    pub const SPEAK: BitField<PermissionFlags> = BitField::from_bits(1 << 21);
    /// Bit flag constant for `MUTE_MEMBERS`.
    pub const MUTE_MEMBERS: BitField<PermissionFlags> = BitField::from_bits(1 << 22);
    /// Bit flag constant for `DEAFEN_MEMBERS`.
    pub const DEAFEN_MEMBERS: BitField<PermissionFlags> = BitField::from_bits(1 << 23);
    /// Bit flag constant for `MOVE_MEMBERS`.
    pub const MOVE_MEMBERS: BitField<PermissionFlags> = BitField::from_bits(1 << 24);
    /// Bit flag constant for `USE_VAD`.
    pub const USE_VAD: BitField<PermissionFlags> = BitField::from_bits(1 << 25);
    /// Bit flag constant for `CHANGE_NICKNAME`.
    pub const CHANGE_NICKNAME: BitField<PermissionFlags> = BitField::from_bits(1 << 26);
    /// Bit flag constant for `MANAGE_NICKNAMES`.
    pub const MANAGE_NICKNAMES: BitField<PermissionFlags> = BitField::from_bits(1 << 27);
    /// Bit flag constant for `MANAGE_ROLES`.
    pub const MANAGE_ROLES: BitField<PermissionFlags> = BitField::from_bits(1 << 28);
    /// Bit flag constant for `MANAGE_WEBHOOKS`.
    pub const MANAGE_WEBHOOKS: BitField<PermissionFlags> = BitField::from_bits(1 << 29);
    /// Bit flag constant for `MANAGE_EMOJIS_AND_STICKERS`.
    pub const MANAGE_EMOJIS_AND_STICKERS: BitField<PermissionFlags> = BitField::from_bits(1 << 30);
    /// Bit flag constant for `USE_APPLICATION_COMMANDS`.
    pub const USE_APPLICATION_COMMANDS: BitField<PermissionFlags> = BitField::from_bits(1 << 31);
    /// Bit flag constant for `REQUEST_TO_SPEAK`.
    pub const REQUEST_TO_SPEAK: BitField<PermissionFlags> = BitField::from_bits(1 << 32);
    /// Bit flag constant for `MANAGE_EVENTS`.
    pub const MANAGE_EVENTS: BitField<PermissionFlags> = BitField::from_bits(1 << 33);
    /// Bit flag constant for `MANAGE_THREADS`.
    pub const MANAGE_THREADS: BitField<PermissionFlags> = BitField::from_bits(1 << 34);
    /// Bit flag constant for `CREATE_PUBLIC_THREADS`.
    pub const CREATE_PUBLIC_THREADS: BitField<PermissionFlags> = BitField::from_bits(1 << 35);
    /// Bit flag constant for `CREATE_PRIVATE_THREADS`.
    pub const CREATE_PRIVATE_THREADS: BitField<PermissionFlags> = BitField::from_bits(1 << 36);
    /// Bit flag constant for `USE_EXTERNAL_STICKERS`.
    pub const USE_EXTERNAL_STICKERS: BitField<PermissionFlags> = BitField::from_bits(1 << 37);
    /// Bit flag constant for `SEND_MESSAGES_IN_THREADS`.
    pub const SEND_MESSAGES_IN_THREADS: BitField<PermissionFlags> = BitField::from_bits(1 << 38);
    /// Bit flag constant for `USE_EMBEDDED_ACTIVITIES`.
    pub const USE_EMBEDDED_ACTIVITIES: BitField<PermissionFlags> = BitField::from_bits(1 << 39);
    /// Bit flag constant for `MODERATE_MEMBERS`.
    pub const MODERATE_MEMBERS: BitField<PermissionFlags> = BitField::from_bits(1 << 40);
    /// Bit flag constant for `VIEW_CREATOR_MONETIZATION_ANALYTICS`.
    pub const VIEW_CREATOR_MONETIZATION_ANALYTICS: BitField<PermissionFlags> =
        BitField::from_bits(1 << 41);
    /// Bit flag constant for `USE_SOUNDBOARD`.
    pub const USE_SOUNDBOARD: BitField<PermissionFlags> = BitField::from_bits(1 << 42);
    /// Bit flag constant for `CREATE_GUILD_EXPRESSIONS`.
    pub const CREATE_GUILD_EXPRESSIONS: BitField<PermissionFlags> = BitField::from_bits(1 << 43);
    /// Bit flag constant for `CREATE_EVENTS`.
    pub const CREATE_EVENTS: BitField<PermissionFlags> = BitField::from_bits(1 << 44);
    /// Bit flag constant for `USE_EXTERNAL_SOUNDS`.
    pub const USE_EXTERNAL_SOUNDS: BitField<PermissionFlags> = BitField::from_bits(1 << 45);
    /// Bit flag constant for `SEND_VOICE_MESSAGES`.
    pub const SEND_VOICE_MESSAGES: BitField<PermissionFlags> = BitField::from_bits(1 << 46);
    /// Bit flag constant for `SET_VOICE_CHANNEL_STATUS`.
    pub const SET_VOICE_CHANNEL_STATUS: BitField<PermissionFlags> = BitField::from_bits(1 << 48);
    /// Bit flag constant for `SEND_POLLS` (bit 49; 2.x wrongly used bit 50).
    pub const SEND_POLLS: BitField<PermissionFlags> = BitField::from_bits(1 << 49);
    /// Bit flag constant for `USE_EXTERNAL_APPS`.
    pub const USE_EXTERNAL_APPS: BitField<PermissionFlags> = BitField::from_bits(1 << 50);
    /// Bit flag constant for `PIN_MESSAGES`.
    pub const PIN_MESSAGES: BitField<PermissionFlags> = BitField::from_bits(1 << 51);
    /// Bit flag constant for `BYPASS_SLOWMODE`.
    pub const BYPASS_SLOWMODE: BitField<PermissionFlags> = BitField::from_bits(1 << 52);
}

// Discord uses bit 5 for different meanings in each of these objects. Generate
// the names and values together, keeping the marker types deliberately distinct.
macro_rules! media_flags {
    ($module:ident, $marker:ident, $set:ident, $source:literal, {$($name:ident = $bit:literal),+ $(,)?}) => {
        #[doc = concat!("Marker for ", $source, ".")]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub struct $marker;

        impl BitFieldFlags for $marker {
            const BITS: &'static [(u64, &'static str)] = &[$((1 << $bit, stringify!($name))),+];
        }

        #[doc = concat!("Typed bitfield for ", $source, ". Unknown bits are preserved.")]
        pub type $set = BitField<$marker>;

        #[doc = concat!("Constants from ", $source, ".")]
        pub mod $module {
            use super::$set;
            $(
                #[doc = concat!("Discord's `", stringify!($name), "` flag.")]
                pub const $name: $set = $set::from_bits(1 << $bit);
            )+
        }
    };
}

media_flags!(attachment_flags, AttachmentFlagBits, AttachmentFlags, "Message / Attachment Flags", {
    IS_CLIP = 0, IS_THUMBNAIL = 1, IS_REMIX = 2, IS_SPOILER = 3,
    CONTAINS_EXPLICIT_CONTENT = 4, IS_ANIMATED = 5,
    CONTAINS_GORE_CONTENT = 6, CONTAINS_SELF_HARM_CONTENT = 7,
});
media_flags!(embed_flags, EmbedFlagBits, EmbedFlags, "Message / Embed Flags", {
    CONTAINS_EXPLICIT_CONTENT = 4, IS_CONTENT_INVENTORY_ENTRY = 5,
    CONTAINS_GORE_CONTENT = 6, CONTAINS_SELF_HARM_CONTENT = 7,
});
media_flags!(embed_media_flags, EmbedMediaFlagBits, EmbedMediaFlags, "Message / Embed Media Flags", {
    IS_ANIMATED = 5,
});
media_flags!(unfurled_media_flags, UnfurledMediaFlagBits, UnfurledMediaFlags, "Component Reference / Unfurled Media Item Flags", {
    IS_ANIMATED = 0,
});
media_flags!(content_scan_flags, ContentScanFlagBits, ContentScanFlags, "Component Reference / Content Scan Metadata Flags", {
    IS_EXPLICIT_CONTENT = 0, IS_GORE_CONTENT = 1, IS_SELF_HARM_CONTENT = 2,
});

/// Message flags, from "Message Flags" in `resources/message.mdx`
/// (discord-api-docs 3714862). 2.x had `SUPPRESS_NOTIFICATIONS` at bit 10
/// and `IS_VOICE_MESSAGE` at bit 12; Discord's values are bits 12 and 13.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct MessageFlagBits;

impl BitFieldFlags for MessageFlagBits {
    const BITS: &'static [(u64, &'static str)] = &[
        (1 << 0, "CROSSPOSTED"),
        (1 << 1, "IS_CROSSPOST"),
        (1 << 2, "SUPPRESS_EMBEDS"),
        (1 << 3, "SOURCE_MESSAGE_DELETED"),
        (1 << 4, "URGENT"),
        (1 << 5, "HAS_THREAD"),
        (1 << 6, "EPHEMERAL"),
        (1 << 7, "LOADING"),
        (1 << 8, "FAILED_TO_MENTION_SOME_ROLES_IN_THREAD"),
        (1 << 12, "SUPPRESS_NOTIFICATIONS"),
        (1 << 13, "IS_VOICE_MESSAGE"),
        (1 << 14, "HAS_SNAPSHOT"),
        (1 << 15, "IS_COMPONENTS_V2"),
    ];
}

/// MessageFlags type alias.
pub type MessageFlags = BitField<MessageFlagBits>;

/// Convenience constants for MessageFlags.
pub mod message_flags {
    use super::{BitField, MessageFlagBits};

    /// Bit flag constant for `CROSSPOSTED`.
    pub const CROSSPOSTED: BitField<MessageFlagBits> = BitField::from_bits(1 << 0);
    /// Bit flag constant for `IS_CROSSPOST`.
    pub const IS_CROSSPOST: BitField<MessageFlagBits> = BitField::from_bits(1 << 1);
    /// Bit flag constant for `SUPPRESS_EMBEDS`.
    pub const SUPPRESS_EMBEDS: BitField<MessageFlagBits> = BitField::from_bits(1 << 2);
    /// Bit flag constant for `SOURCE_MESSAGE_DELETED`.
    pub const SOURCE_MESSAGE_DELETED: BitField<MessageFlagBits> = BitField::from_bits(1 << 3);
    /// Bit flag constant for `URGENT`.
    pub const URGENT: BitField<MessageFlagBits> = BitField::from_bits(1 << 4);
    /// Bit flag constant for `HAS_THREAD`.
    pub const HAS_THREAD: BitField<MessageFlagBits> = BitField::from_bits(1 << 5);
    /// Bit flag constant for `EPHEMERAL`.
    pub const EPHEMERAL: BitField<MessageFlagBits> = BitField::from_bits(1 << 6);
    /// Bit flag constant for `LOADING`.
    pub const LOADING: BitField<MessageFlagBits> = BitField::from_bits(1 << 7);
    /// Bit flag constant for `FAILED_TO_MENTION_SOME_ROLES_IN_THREAD`.
    pub const FAILED_TO_MENTION_SOME_ROLES_IN_THREAD: BitField<MessageFlagBits> =
        BitField::from_bits(1 << 8);
    /// Bit flag constant for `SUPPRESS_NOTIFICATIONS` (bit 12; 2.x wrongly
    /// used bit 10).
    pub const SUPPRESS_NOTIFICATIONS: BitField<MessageFlagBits> = BitField::from_bits(1 << 12);
    /// Bit flag constant for `IS_VOICE_MESSAGE` (bit 13; 2.x wrongly used
    /// bit 12).
    pub const IS_VOICE_MESSAGE: BitField<MessageFlagBits> = BitField::from_bits(1 << 13);
    /// Bit flag constant for `HAS_SNAPSHOT` (a forwarded message).
    pub const HAS_SNAPSHOT: BitField<MessageFlagBits> = BitField::from_bits(1 << 14);
    /// Bit flag constant for `IS_COMPONENTS_V2`.
    pub const IS_COMPONENTS_V2: BitField<MessageFlagBits> = BitField::from_bits(1 << 15);
}

/// Channel flags (`Channel::flags`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ChannelFlagBits;

impl BitFieldFlags for ChannelFlagBits {
    const BITS: &'static [(u64, &'static str)] = &[
        (1 << 1, "PINNED"),
        (1 << 4, "REQUIRE_TAG"),
        (1 << 15, "HIDE_MEDIA_DOWNLOAD_OPTIONS"),
        (1 << 17, "CHANNEL_OBFUSCATED"),
        (1 << 21, "IS_SPOILER_CHANNEL"),
    ];
}

/// ChannelFlags type alias.
pub type ChannelFlags = BitField<ChannelFlagBits>;

/// Convenience constants for ChannelFlags.
pub mod channel_flags {
    use super::{BitField, ChannelFlagBits};

    /// Thread is pinned to the top of its parent forum or media channel.
    pub const PINNED: BitField<ChannelFlagBits> = BitField::from_bits(1 << 1);
    /// A tag is required when creating a thread in this forum or media channel.
    pub const REQUIRE_TAG: BitField<ChannelFlagBits> = BitField::from_bits(1 << 4);
    /// Media channel hides embedded media download options.
    pub const HIDE_MEDIA_DOWNLOAD_OPTIONS: BitField<ChannelFlagBits> = BitField::from_bits(1 << 15);
    /// The channel's metadata is obfuscated because the current user cannot
    /// view it. Only set on channels received over the gateway; only `id`,
    /// `type`, `position`, and `parent_id` are reliable on such a channel.
    /// Mandatory for all bots from 2026-11-16.
    pub const CHANNEL_OBFUSCATED: BitField<ChannelFlagBits> = BitField::from_bits(1 << 17);
    /// Spoiler channel: users must opt in to view its contents.
    pub const IS_SPOILER_CHANNEL: BitField<ChannelFlagBits> = BitField::from_bits(1 << 21);
}

/// Gateway capability flags sent in IDENTIFY (`capabilities`), separate from
/// intents: intents choose which events arrive, capabilities change gateway
/// behavior.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GatewayCapabilityBits;

impl BitFieldFlags for GatewayCapabilityBits {
    const BITS: &'static [(u64, &'static str)] = &[(1 << 15, "CHANNEL_OBFUSCATION")];
}

/// GatewayCapabilities type alias.
pub type GatewayCapabilities = BitField<GatewayCapabilityBits>;

/// Convenience constants for GatewayCapabilities.
pub mod gateway_capabilities {
    use super::{BitField, GatewayCapabilityBits};

    /// Historical opt-in. Since 2026-11-16, bots receive obfuscated channel
    /// metadata independently of this capability. Check the received
    /// [channel flag](super::channel_flags::CHANNEL_OBFUSCATED) instead.
    pub const CHANNEL_OBFUSCATION: BitField<GatewayCapabilityBits> = BitField::from_bits(1 << 15);
}

#[cfg(test)]
mod tests {
    use serde::de::{value::Error as ValueError, value::StringDeserializer};
    use serde::Deserialize;

    use super::{BitField, BitFieldFlags};

    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    struct TestFlags;

    impl BitFieldFlags for TestFlags {
        const BITS: &'static [(u64, &'static str)] = &[(1, "A"), (2, "B"), (8, "C")];
    }

    type TestBitField = BitField<TestFlags>;

    #[test]
    fn poll_and_expression_intents_are_defined_with_documented_bits() {
        use super::gateway_intents;

        assert_eq!(gateway_intents::GUILD_MESSAGE_POLLS.bits(), 1 << 24);
        assert_eq!(gateway_intents::DIRECT_MESSAGE_POLLS.bits(), 1 << 25);
        assert_eq!(
            gateway_intents::GUILD_EXPRESSIONS.bits(),
            gateway_intents::GUILD_EMOJIS_AND_STICKERS.bits()
        );
        assert!(gateway_intents::NON_PRIVILEGED.contains(1 << 24));
        assert!(gateway_intents::NON_PRIVILEGED.contains(1 << 25));
        assert!(!gateway_intents::PRIVILEGED.contains(1 << 24));

        let named = super::Intents::from_bits((1 << 24) | (1 << 25));
        assert_eq!(
            named.flag_names(),
            vec!["GUILD_MESSAGE_POLLS", "DIRECT_MESSAGE_POLLS"]
        );
    }

    #[test]
    fn constructors_and_basic_queries_preserve_bits() {
        let empty = TestBitField::default();
        assert!(empty.is_empty());
        assert_eq!(empty.bits(), 0);

        let field = TestBitField::from_bits(1 | 8);
        assert_eq!(field.bits(), 9);
        assert!(field.contains(1));
        assert!(field.is_set(8));
        assert!(!field.contains(2));
        assert_eq!(field.to_api_string(), "9");
        assert_eq!(field.to_string(), "9");

        let added = empty.add(2).merge(field);
        assert_eq!(added.bits(), 11);

        let removed = added.remove(2);
        assert_eq!(removed, field);

        let from_raw = TestBitField::from(11);
        assert_eq!(from_raw.bits(), 11);

        let into_raw: u64 = from_raw.into();
        assert_eq!(into_raw, 11);
    }

    #[test]
    fn helpers_only_consider_declared_bits() {
        let mixed = TestBitField::from_bits(1 | 8 | 4);
        let all = TestBitField::all();

        assert_eq!(all.bits(), 11);
        assert_eq!(mixed.flag_names(), vec!["A", "C"]);
        assert_eq!(
            TestBitField::from_bits(1 | 8).missing(TestBitField::from_bits(1 | 2)),
            TestBitField::from_bits(2)
        );
        assert!(!mixed.any(0));
        assert!(mixed.any(2 | 8));
        assert!(mixed.has_all(1 | 8));
        assert!(!mixed.has_all(1 | 2 | 8));
    }

    #[test]
    fn operator_overloads_match_raw_bit_operations() {
        let left = TestBitField::from_bits(1 | 8);
        let right = TestBitField::from_bits(2 | 8);

        assert_eq!((left | right).bits(), 11);
        assert_eq!((left | 2).bits(), 11);
        assert_eq!((left & right).bits(), 8);
        assert_eq!((left & 8).bits(), 8);
        assert_eq!((left ^ right).bits(), 3);
        assert_eq!((left - right).bits(), 1);
        assert_eq!((left - 8).bits(), 1);
        assert_eq!((!left).bits(), !9);

        let mut assign = left;
        assign |= right;
        assert_eq!(assign.bits(), 11);
        assign &= TestBitField::from_bits(9);
        assert_eq!(assign.bits(), 9);
        assign ^= TestBitField::from_bits(1);
        assert_eq!(assign.bits(), 8);
        assign |= 2;
        assert_eq!(assign.bits(), 10);
        assign &= 8;
        assert_eq!(assign.bits(), 8);
    }

    #[test]
    fn serde_accepts_numeric_and_string_shapes() {
        let field = TestBitField::from_bits(9);
        // Flags other than permissions are written as numbers.
        assert_eq!(serde_json::to_string(&field).unwrap(), "9");

        let from_number: TestBitField = serde_json::from_str("9").unwrap();
        let from_string: TestBitField = serde_json::from_str("\"9\"").unwrap();
        let from_string_deserializer =
            TestBitField::deserialize(StringDeserializer::<ValueError>::new(String::from("9")))
                .unwrap();

        assert_eq!(from_number, field);
        assert_eq!(from_string, field);
        assert_eq!(from_string_deserializer, field);
    }

    #[test]
    fn serde_rejects_invalid_and_negative_values() {
        let negative = serde_json::from_str::<TestBitField>("-1").unwrap_err();
        assert!(negative.to_string().contains("negative"));
        assert!(serde_json::from_str::<TestBitField>("\"-1\"").is_err());
        assert!(serde_json::from_str::<super::Permissions>("-8").is_err());
        assert!(serde_json::from_str::<super::Permissions>("\"-8\"").is_err());

        let invalid_value = serde_json::from_str::<TestBitField>("\"abc\"").unwrap_err();
        assert!(invalid_value.to_string().contains("invalid bitfield value"));

        let invalid_type = serde_json::from_str::<TestBitField>("true").unwrap_err();
        assert!(invalid_type
            .to_string()
            .contains("a bitfield encoded as a string or integer"));
    }

    #[test]
    fn each_kind_of_set_uses_discords_json_shape() {
        use super::{ChannelFlags, GatewayCapabilities, Intents, MessageFlags, Permissions};

        // Permissions are strings on the wire; everything else is a number.
        let permissions = Permissions::from_bits((1 << 52) | 8);
        assert_eq!(
            serde_json::to_value(permissions).unwrap(),
            serde_json::json!(((1_u64 << 52) | 8).to_string())
        );
        assert_eq!(
            serde_json::to_value(MessageFlags::from_bits(1 << 15)).unwrap(),
            serde_json::json!(1 << 15)
        );
        assert_eq!(
            serde_json::to_value(ChannelFlags::from_bits(1 << 17)).unwrap(),
            serde_json::json!(1 << 17)
        );
        assert_eq!(
            serde_json::to_value(Intents::from_bits(513)).unwrap(),
            serde_json::json!(513)
        );
        assert_eq!(
            serde_json::to_value(GatewayCapabilities::from_bits(1 << 15)).unwrap(),
            serde_json::json!(1 << 15)
        );

        // Bits this crate has no name for survive a round trip.
        let unknown = Permissions::from_bits(1 << 63 | 1 << 60);
        let wire = serde_json::to_value(unknown).unwrap();
        assert_eq!(
            serde_json::from_value::<Permissions>(wire).unwrap(),
            unknown
        );
        let unknown_flags = MessageFlags::from_bits(1 << 40);
        let wire = serde_json::to_value(unknown_flags).unwrap();
        assert_eq!(
            serde_json::from_value::<MessageFlags>(wire).unwrap(),
            unknown_flags
        );
    }

    #[test]
    fn message_flags_match_discord_documentation() {
        use super::{message_flags, BitFieldFlags, MessageFlagBits};

        // "Message Flags" in resources/message.mdx (discord-api-docs
        // 3714862), as decimal literals so a shifted constant cannot drift
        // unnoticed.
        let documented: [(u64, &str); 13] = [
            (1, "CROSSPOSTED"),
            (2, "IS_CROSSPOST"),
            (4, "SUPPRESS_EMBEDS"),
            (8, "SOURCE_MESSAGE_DELETED"),
            (16, "URGENT"),
            (32, "HAS_THREAD"),
            (64, "EPHEMERAL"),
            (128, "LOADING"),
            (256, "FAILED_TO_MENTION_SOME_ROLES_IN_THREAD"),
            (4096, "SUPPRESS_NOTIFICATIONS"),
            (8192, "IS_VOICE_MESSAGE"),
            (16384, "HAS_SNAPSHOT"),
            (32768, "IS_COMPONENTS_V2"),
        ];
        assert_eq!(MessageFlagBits::BITS, documented.as_slice());
        let constants = [
            message_flags::CROSSPOSTED,
            message_flags::IS_CROSSPOST,
            message_flags::SUPPRESS_EMBEDS,
            message_flags::SOURCE_MESSAGE_DELETED,
            message_flags::URGENT,
            message_flags::HAS_THREAD,
            message_flags::EPHEMERAL,
            message_flags::LOADING,
            message_flags::FAILED_TO_MENTION_SOME_ROLES_IN_THREAD,
            message_flags::SUPPRESS_NOTIFICATIONS,
            message_flags::IS_VOICE_MESSAGE,
            message_flags::HAS_SNAPSHOT,
            message_flags::IS_COMPONENTS_V2,
        ];
        for (constant, (bits, name)) in constants.into_iter().zip(documented) {
            assert_eq!(constant.bits(), bits, "{name}");
            assert_eq!(constant.flag_names(), vec![name]);
        }
    }

    #[test]
    fn high_permission_bits_match_discord_documentation() {
        use super::{permissions, BitFieldFlags, PermissionFlags};

        // developers/topics/permissions.mdx (discord-api-docs 3714862).
        let documented = [
            (41, "VIEW_CREATOR_MONETIZATION_ANALYTICS"),
            (42, "USE_SOUNDBOARD"),
            (43, "CREATE_GUILD_EXPRESSIONS"),
            (44, "CREATE_EVENTS"),
            (45, "USE_EXTERNAL_SOUNDS"),
            (46, "SEND_VOICE_MESSAGES"),
            (48, "SET_VOICE_CHANNEL_STATUS"),
            (49, "SEND_POLLS"),
            (50, "USE_EXTERNAL_APPS"),
            (51, "PIN_MESSAGES"),
            (52, "BYPASS_SLOWMODE"),
        ];
        for (bit, name) in documented {
            let entry = PermissionFlags::BITS
                .iter()
                .find(|(_, entry_name)| *entry_name == name)
                .unwrap_or_else(|| panic!("{name} missing from the name table"));
            assert_eq!(entry.0, 1_u64 << bit, "{name} must be bit {bit}");
        }
        assert_eq!(permissions::SEND_POLLS.bits(), 1 << 49);
        assert_eq!(permissions::USE_EXTERNAL_APPS.bits(), 1 << 50);
        assert_eq!(permissions::PIN_MESSAGES.bits(), 1 << 51);
        assert_eq!(permissions::BYPASS_SLOWMODE.bits(), 1 << 52);
        assert!(
            !PermissionFlags::BITS.iter().any(|(bit, _)| *bit == 1 << 47),
            "bit 47 (retired USE_CLYDE_AI) is no longer documented"
        );
    }
}
