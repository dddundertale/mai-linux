//! Pure ADX3 / Noron wire protocol definitions, encoders, decoders, and file/sharecode codecs.

use base64::engine::general_purpose::STANDARD as BASE64_STD;
use base64::Engine as _;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use thiserror::Error;

/// Upper nibble mask for player in `GET_MODE` / `SET_MODE`.
pub const PLAYER_MASK: u8 = 0xF0;
/// Lower nibble mask for mode in `GET_MODE` / `SET_MODE`.
pub const MODE_MASK: u8 = 0x0F;

/// Bootloader / DFU VID:PID (detection only; OTA flashing is intentionally disabled).
pub const DFU_VID_PID: (u16, u16) = (0x0E8F, 0x8901);

pub const TOUCH_BAUDRATE: u32 = 9600;
pub const LED_BAUDRATE: u32 = 115_200;

const LED_SYNC: u8 = 0xE0;
const LED_ESCAPE: u8 = 0xD0;
const LED_DST: u8 = 0x11;
const LED_SRC: u8 = 0x01;
const LED_CMD_SET_ALL: u8 = 0x32;
const LED_CMD_COMMIT: u8 = 0x3C;

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("{context}: response too short ({len} bytes)")]
    TooShort { context: &'static str, len: usize },
    #[error("{context}: byte {index} expected 0x{expected:02x}, got 0x{actual:02x}")]
    UnexpectedByte {
        context: &'static str,
        index: usize,
        expected: u8,
        actual: u8,
    },
    #[error("GET_MODE: unknown player nibble 0x{0:02x}")]
    UnknownPlayer(u8),
    #[error("GET_MODE: unknown mode nibble 0x{0:02x}")]
    UnknownMode(u8),
    #[error("Invalid sensitivity chunk index {0} (expected 0..=2)")]
    InvalidChunk(u8),
    #[error("Invalid sensitivity length {0} (expected 34)")]
    InvalidSensitivityLength(usize),
    #[error("Unknown touch zone '{0}' (expected a1..e8)")]
    UnknownZone(String),
    #[error("Invalid .cfg sensitivity format: {0}")]
    InvalidCfg(String),
    #[error("Invalid sharecode format: {0}")]
    InvalidSharecode(String),
    #[error("Touch frame payload must be 7 bytes, got {0}")]
    InvalidTouchFrameLength(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum Player {
    P1 = 0x00,
    P2 = 0x80,
}

impl Player {
    pub fn from_nibble(val: u8) -> Result<Self, ProtocolError> {
        match val & PLAYER_MASK {
            0x00 => Ok(Self::P1),
            0x80 => Ok(Self::P2),
            other => Err(ProtocolError::UnknownPlayer(other)),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::P1 => "1P",
            Self::P2 => "2P",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum DeviceMode {
    Keyboard = 0,
    Hid = 1,
    Io4 = 2,
}

impl DeviceMode {
    pub fn from_nibble(val: u8) -> Result<Self, ProtocolError> {
        match val & MODE_MASK {
            0 => Ok(Self::Keyboard),
            1 => Ok(Self::Hid),
            2 => Ok(Self::Io4),
            other => Err(ProtocolError::UnknownMode(other)),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Keyboard => "Keyboard",
            Self::Hid => "HID",
            Self::Io4 => "IO4",
        }
    }
}

/// USB descriptor & Linux raw USB HID report framing parameters for a known ADX3 PID.
///
/// On Windows, `HidD_SetOutputReport` / `HidD_GetInputReport` always include a leading
/// Report ID byte (which is why Noron.exe sets `inOffset = 1` for HID/Keyboard).
/// On Linux raw USB (`rusb`), `HID` (`2e3c:5750`) and `Keyboard` (`2e3c:5767`) descriptors
/// have no Report ID, so payloads start directly at byte 0 (`wire_prepend_out_id = false`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DeviceModel {
    pub vid: u16,
    pub pid: u16,
    pub player: Player,
    pub mode: DeviceMode,
    pub out_id: u8,
    pub in_id: u8,
    pub wire_prepend_out_id: bool,
    pub usb_interface: Option<u8>,
    pub report_len: usize,
    pub label: &'static str,
}

pub const SUPPORTED_MODELS: &[DeviceModel] = &[
    DeviceModel {
        vid: 0x0CA3,
        pid: 0x0021,
        player: Player::P1,
        mode: DeviceMode::Io4,
        out_id: 0x10,
        in_id: 0x01,
        wire_prepend_out_id: true,
        usb_interface: Some(4),
        report_len: 64,
        label: "ADX3 1P (IO4)",
    },
    DeviceModel {
        vid: 0x0CA3,
        pid: 0x0022,
        player: Player::P2,
        mode: DeviceMode::Io4,
        out_id: 0x10,
        in_id: 0x01,
        wire_prepend_out_id: true,
        usb_interface: Some(4),
        report_len: 64,
        label: "ADX3 2P (IO4)",
    },
    DeviceModel {
        vid: 0x2E3C,
        pid: 0x5750,
        player: Player::P1,
        mode: DeviceMode::Hid,
        out_id: 0x00,
        in_id: 0x00,
        wire_prepend_out_id: false,
        usb_interface: Some(3),
        report_len: 32,
        label: "ADX3 1P (HID)",
    },
    DeviceModel {
        vid: 0x2E4C,
        pid: 0x5750,
        player: Player::P2,
        mode: DeviceMode::Hid,
        out_id: 0x00,
        in_id: 0x00,
        wire_prepend_out_id: false,
        usb_interface: Some(3),
        report_len: 32,
        label: "ADX3 2P (HID)",
    },
    DeviceModel {
        vid: 0x2E3C,
        pid: 0x5767,
        player: Player::P1,
        mode: DeviceMode::Keyboard,
        out_id: 0x00,
        in_id: 0x00,
        wire_prepend_out_id: false,
        usb_interface: None,
        report_len: 32,
        label: "ADX3 1P (Keyboard)",
    },
    DeviceModel {
        vid: 0x2E3C,
        pid: 0x5768,
        player: Player::P2,
        mode: DeviceMode::Keyboard,
        out_id: 0x00,
        in_id: 0x00,
        wire_prepend_out_id: false,
        usb_interface: None,
        report_len: 32,
        label: "ADX3 2P (Keyboard)",
    },
];

pub fn find_model(vid: u16, pid: u16) -> Option<&'static DeviceModel> {
    SUPPORTED_MODELS
        .iter()
        .find(|m| m.vid == vid && m.pid == pid)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSet {
    pub get_mode: u8,
    pub set_mode: u8,
    pub get_sens: u8,
    pub set_sens: u8,
    pub get_tpds: u8,
    pub set_tpds: u8,
    pub get_rgbt: u8,
    pub set_rgbt: u8,
}

pub const LEGACY_COMMANDS: CommandSet = CommandSet {
    get_mode: 71,  // 0x47 'G'
    set_mode: 77,  // 0x4D 'M'
    get_sens: 82,  // 0x52 'R'
    set_sens: 87,  // 0x57 'W'
    get_tpds: 69,  // 0x45 'E'
    set_tpds: 68,  // 0x44 'D'
    get_rgbt: 72,  // 0x48 'H'
    set_rgbt: 73,  // 0x49 'I'
};

pub const V100_COMMANDS: CommandSet = CommandSet {
    get_mode: 71,   // 0x47 'G'
    set_mode: 112,  // 0x70 'p'
    get_sens: 113,  // 0x71 'q'
    set_sens: 114,  // 0x72 'r'
    get_tpds: 115,  // 0x73 's'
    set_tpds: 116,  // 0x74 't'
    get_rgbt: 118,  // 0x76 'v'
    set_rgbt: 117,  // 0x75 'u'
};

pub fn commands_for_version(ver_num: u8) -> CommandSet {
    if ver_num >= 100 {
        V100_COMMANDS
    } else {
        LEGACY_COMMANDS
    }
}

/// Exact 34-zone wire order matching `Ee.objectToArray` in Noron.exe.
pub const SENSITIVITY_ZONES: [&str; 34] = [
    "d1", "a8", "d8", "a7", "d7", "a6", "d6", "a5", "d5", "a4", "d4", "a3", "d3", "a2", "d2", "a1",
    "e1", "e8", "e7", "e6", "e5", "e4", "e3", "e2", "b8", "b7", "b6", "b5", "b4", "b3", "b2", "b1",
    "c2", "c1",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensitivityPreset {
    VeryLow,
    Low,
    Medium,
    High,
    VeryHigh,
}

impl SensitivityPreset {
    pub fn values(self) -> [u16; 34] {
        match self {
            Self::VeryLow => [
                390, 705, 209, 705, 209, 705, 209, 705, 209, 705, 209, 705, 209, 705, 209, 705,
                509, 509, 509, 509, 509, 509, 509, 509, 550, 550, 520, 520, 520, 520, 550, 550,
                500, 500,
            ],
            Self::Low => [
                390, 655, 209, 655, 209, 655, 209, 655, 209, 655, 209, 655, 209, 655, 209, 655,
                459, 459, 459, 459, 459, 459, 459, 459, 500, 500, 470, 470, 470, 470, 500, 500,
                450, 450,
            ],
            Self::Medium => [
                390, 605, 209, 605, 209, 605, 209, 605, 209, 605, 209, 605, 209, 605, 209, 605,
                409, 409, 409, 409, 409, 409, 409, 409, 450, 450, 420, 420, 420, 420, 450, 450,
                400, 400,
            ],
            Self::High => [
                390, 505, 209, 505, 209, 505, 209, 505, 209, 505, 209, 505, 209, 505, 209, 505,
                309, 309, 309, 309, 309, 309, 309, 309, 350, 350, 320, 320, 320, 320, 350, 350,
                300, 300,
            ],
            Self::VeryHigh => [
                390, 418, 209, 418, 209, 418, 209, 418, 209, 418, 209, 418, 209, 418, 209, 418,
                187, 187, 187, 187, 187, 187, 187, 187, 209, 209, 209, 209, 209, 209, 209, 209,
                203, 203,
            ],
        }
    }
}

/// Touch zone bit positions `(zone, byte_idx, bit_pos)` in the 7-byte `(...)` serial payload.
pub const TOUCH_ZONE_BITS: [(&str, usize, u8); 34] = [
    ("a1", 0, 0), ("a2", 0, 1), ("a3", 0, 2), ("a4", 0, 3), ("a5", 0, 4),
    ("a6", 1, 0), ("a7", 1, 1), ("a8", 1, 2),
    ("b1", 1, 3), ("b2", 1, 4), ("b3", 2, 0), ("b4", 2, 1), ("b5", 2, 2),
    ("b6", 2, 3), ("b7", 2, 4), ("b8", 3, 0),
    ("c1", 3, 1), ("c2", 3, 2),
    ("d1", 3, 3), ("d2", 3, 4), ("d3", 4, 0), ("d4", 4, 1), ("d5", 4, 2),
    ("d6", 4, 3), ("d7", 4, 4), ("d8", 5, 0),
    ("e1", 5, 1), ("e2", 5, 2), ("e3", 5, 3), ("e4", 5, 4), ("e5", 6, 0),
    ("e6", 6, 1), ("e7", 6, 2), ("e8", 6, 3),
];

pub const KEY_NAMES: [&str; 12] = [
    "BTN1",
    "BTN2",
    "BTN3",
    "BTN4",
    "BTN5",
    "BTN6",
    "BTN7",
    "BTN8",
    "SYS_SERVICE",
    "SYS_TEST",
    "SYS_LEFT",
    "SYS_RIGHT",
];

const HID_KEY_INDICES: [usize; 12] = [4, 3, 2, 1, 8, 7, 6, 5, 12, 10, 9, 11];
const IO4_KEY_BITS: [(usize, u8, u8); 12] = [
    (29, 2, 1),
    (29, 3, 1),
    (29, 0, 1),
    (30, 7, 1),
    (30, 6, 1),
    (30, 5, 1),
    (30, 4, 1),
    (30, 3, 1),
    (25, 0, 0),
    (29, 1, 0),
    (28, 1, 0),
    (28, 6, 0),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModeInfo {
    pub player: Player,
    pub mode: DeviceMode,
    pub uuid: String,
    pub hw_ver: String,
    pub fw_ver: String,
    pub ver_num: u8,
}

impl ModeInfo {
    pub fn commands(&self) -> CommandSet {
        commands_for_version(self.ver_num)
    }

    pub fn supports_queue_delay(&self) -> bool {
        self.ver_num >= 110 && matches!(self.mode, DeviceMode::Hid | DeviceMode::Keyboard)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TouchDelay {
    pub sleep: u8,
    pub queue_raw: u8,
}

impl TouchDelay {
    pub fn queue_ms(self) -> f32 {
        self.queue_raw as f32 * 0.25
    }

    pub fn queue_raw_from_ms(ms: f32) -> u8 {
        (ms.clamp(0.0, 63.75) * 4.0).round() as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LightConfig {
    pub brightness: u8,
    pub color: [u8; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct KeyState {
    pub buttons: [bool; 8],
    pub system: [bool; 4],
}

impl KeyState {
    pub fn all_keys(self) -> [bool; 12] {
        let mut all = [false; 12];
        all[..8].copy_from_slice(&self.buttons);
        all[8..].copy_from_slice(&self.system);
        all
    }

    pub fn pressed_names(self) -> Vec<&'static str> {
        KEY_NAMES
            .iter()
            .zip(self.all_keys())
            .filter_map(|(&name, pressed)| if pressed { Some(name) } else { None })
            .collect()
    }
}

/// Reflected CRC-8/MAXIM (poly `0x8C`, init `0x00`) matching Noron `zr`.
pub fn crc8_maxim(data: &[u8]) -> u8 {
    let mut crc: u8 = 0;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0x8C;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

fn check_header(payload: &[u8], expected: &[i16], context: &'static str) -> Result<(), ProtocolError> {
    if payload.len() < expected.len() {
        return Err(ProtocolError::TooShort {
            context,
            len: payload.len(),
        });
    }
    for (idx, &exp) in expected.iter().enumerate() {
        if exp >= 0 && payload[idx] != exp as u8 {
            return Err(ProtocolError::UnexpectedByte {
                context,
                index: idx,
                expected: exp as u8,
                actual: payload[idx],
            });
        }
    }
    Ok(())
}

pub fn encode_get_mode() -> Vec<u8> {
    vec![LEGACY_COMMANDS.get_mode]
}

pub fn decode_mode_info(payload: &[u8]) -> Result<ModeInfo, ProtocolError> {
    check_header(payload, &[LEGACY_COMMANDS.get_mode as i16], "GET_MODE")?;
    if payload.len() < 6 {
        return Err(ProtocolError::TooShort {
            context: "GET_MODE",
            len: payload.len(),
        });
    }
    let player = Player::from_nibble(payload[1])?;
    let mode = DeviceMode::from_nibble(payload[1])?;
    let ver_num = payload[5];
    Ok(ModeInfo {
        player,
        mode,
        uuid: format!("{:02X}", payload[2]),
        hw_ver: format!("{:02X}", payload[3]),
        fw_ver: format!("{}.{:02}", payload[4], ver_num),
        ver_num,
    })
}

pub fn encode_set_mode(cmd_set: CommandSet, player: Player, mode: DeviceMode) -> Vec<u8> {
    vec![cmd_set.set_mode, (player as u8) | (mode as u8)]
}

pub fn encode_get_sensitivity_chunk(cmd_set: CommandSet, chunk: u8) -> Result<Vec<u8>, ProtocolError> {
    if chunk > 2 {
        return Err(ProtocolError::InvalidChunk(chunk));
    }
    Ok(vec![cmd_set.get_sens, b'E', b'A', b'D', chunk])
}

pub fn decode_sensitivity_chunk(payload: &[u8], chunk: u8) -> Result<[u16; 12], ProtocolError> {
    if chunk > 2 {
        return Err(ProtocolError::InvalidChunk(chunk));
    }
    check_header(
        payload,
        &[
            LEGACY_COMMANDS.get_sens as i16,
            b'R' as i16,
            b'S' as i16,
            b'P' as i16,
            chunk as i16,
        ],
        "GET_SENS",
    )?;
    if payload.len() < 5 + 24 {
        return Err(ProtocolError::TooShort {
            context: "GET_SENS",
            len: payload.len(),
        });
    }
    let mut out = [0u16; 12];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u16::from_be_bytes([payload[5 + i * 2], payload[5 + i * 2 + 1]]);
    }
    Ok(out)
}

pub fn merge_sensitivity_chunks(chunks: &[[u16; 12]; 3]) -> [u16; 34] {
    let mut out = [0u16; 34];
    out[0..12].copy_from_slice(&chunks[0]);
    out[12..24].copy_from_slice(&chunks[1]);
    out[24..34].copy_from_slice(&chunks[2][..10]);
    out
}

pub fn encode_set_sensitivity_chunks(cmd_set: CommandSet, values: &[u16; 34]) -> [Vec<u8>; 3] {
    let mut padded = [0u16; 36];
    padded[..34].copy_from_slice(values);
    let mut packets: [Vec<u8>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for (chunk, pkt) in packets.iter_mut().enumerate() {
        pkt.extend_from_slice(&[cmd_set.set_sens, b'R', b'I', b'T', chunk as u8]);
        for i in 0..12 {
            pkt.extend_from_slice(&padded[chunk * 12 + i].to_be_bytes());
        }
        let crc = crc8_maxim(pkt);
        pkt.push(crc);
    }
    packets
}

pub fn verify_set_sensitivity_ack(payload: &[u8], chunk: u8) -> Result<(), ProtocolError> {
    if chunk > 2 {
        return Err(ProtocolError::InvalidChunk(chunk));
    }
    check_header(
        payload,
        &[
            LEGACY_COMMANDS.set_sens as i16,
            b'O' as i16,
            b'K' as i16,
            -1,
            chunk as i16,
        ],
        "SET_SENS",
    )
}

pub fn encode_get_touch_delay(cmd_set: CommandSet) -> Vec<u8> {
    vec![cmd_set.get_tpds]
}

pub fn decode_touch_delay(cmd_set: CommandSet, payload: &[u8]) -> Result<TouchDelay, ProtocolError> {
    check_header(payload, &[cmd_set.get_tpds as i16], "GET_TPDS")?;
    if payload.len() < 3 {
        return Err(ProtocolError::TooShort {
            context: "GET_TPDS",
            len: payload.len(),
        });
    }
    Ok(TouchDelay {
        sleep: payload[1],
        queue_raw: payload[2],
    })
}

pub fn encode_set_touch_delay(cmd_set: CommandSet, sleep: u8, queue_raw: u8) -> Vec<u8> {
    vec![cmd_set.set_tpds, sleep, queue_raw]
}

pub fn encode_get_light(cmd_set: CommandSet) -> Vec<u8> {
    vec![cmd_set.get_rgbt]
}

pub fn decode_light_config(payload: &[u8]) -> Result<LightConfig, ProtocolError> {
    check_header(payload, &[LEGACY_COMMANDS.get_rgbt as i16], "GET_RGBT")?;
    if payload.len() < 9 {
        return Err(ProtocolError::TooShort {
            context: "GET_RGBT",
            len: payload.len(),
        });
    }
    Ok(LightConfig {
        brightness: payload[1],
        color: [payload[6], payload[7], payload[8]],
    })
}

pub fn encode_set_light(cmd_set: CommandSet, brightness: u8, color: [u8; 3]) -> Vec<u8> {
    vec![cmd_set.set_rgbt, brightness, color[0], color[1], color[2]]
}

pub fn decode_keys(report: &[u8]) -> Option<KeyState> {
    let kind = *report.first()?;
    match kind {
        0x02 => {
            if report.len() < 13 {
                return None;
            }
            let mut buttons = [false; 8];
            let mut system = [false; 4];
            for (i, &idx) in HID_KEY_INDICES[..8].iter().enumerate() {
                buttons[i] = report[idx] == 1;
            }
            for (i, &idx) in HID_KEY_INDICES[8..].iter().enumerate() {
                system[i] = report[idx] == 1;
            }
            Some(KeyState { buttons, system })
        }
        0x01 => {
            if report.len() < 31 {
                return None;
            }
            let mut buttons = [false; 8];
            let mut system = [false; 4];
            for (i, &(byte_idx, bit_pos, idle)) in IO4_KEY_BITS[..8].iter().enumerate() {
                buttons[i] = ((report[byte_idx] >> bit_pos) & 1) != idle;
            }
            for (i, &(byte_idx, bit_pos, idle)) in IO4_KEY_BITS[8..].iter().enumerate() {
                system[i] = ((report[byte_idx] >> bit_pos) & 1) != idle;
            }
            Some(KeyState { buttons, system })
        }
        _ => None,
    }
}

/// Decode standard 8-byte USB HID Boot Keyboard report (`[mod, reserved, k0..k5]`)
/// for ADX3 Keyboard mode (`1P: wedcxzaq`, `2P: numpad 89632147`, `SYS: 973*`).
pub fn decode_keyboard_keys(report: &[u8], player: Player) -> Option<KeyState> {
    if report.len() < 8 {
        return None;
    }
    let modifier = report[0];
    let keys = &report[2..report.len().min(8)];
    let has = |code: u8| keys.contains(&code);

    let buttons = match player {
        Player::P1 => [
            has(0x1A), // BTN1: w
            has(0x08), // BTN2: e
            has(0x07), // BTN3: d
            has(0x06), // BTN4: c
            has(0x1B), // BTN5: x
            has(0x1D), // BTN6: z
            has(0x04), // BTN7: a
            has(0x14), // BTN8: q
        ],
        Player::P2 => [
            has(0x60), // BTN1: KP_8
            has(0x61), // BTN2: KP_9
            has(0x5E), // BTN3: KP_6
            has(0x5B), // BTN4: KP_3
            has(0x5A), // BTN5: KP_2
            has(0x59), // BTN6: KP_1
            has(0x5C), // BTN7: KP_4
            has(0x5F), // BTN8: KP_7
        ],
    };

    let shift = (modifier & 0x22) != 0;
    let system = match player {
        Player::P1 => [
            has(0x26) || has(0x61),              // SYS_SERVICE: 9 / KP_9
            has(0x24) || has(0x5F),              // SYS_TEST: 7 / KP_7
            has(0x20) || has(0x5B),              // SYS_LEFT: 3 / KP_3
            has(0x55) || (shift && has(0x25)),   // SYS_RIGHT: KP_* / Shift+8
        ],
        Player::P2 => [
            has(0x26),                           // SYS_SERVICE: 9
            has(0x24),                           // SYS_TEST: 7
            has(0x20),                           // SYS_LEFT: 3
            has(0x55) || (shift && has(0x25)),   // SYS_RIGHT: KP_* / Shift+8
        ],
    };

    Some(KeyState { buttons, system })
}

pub fn sensitivity_to_map(values: &[u16; 34]) -> BTreeMap<String, u16> {
    SENSITIVITY_ZONES
        .iter()
        .zip(values.iter())
        .map(|(&z, &v)| (z.to_string(), v))
        .collect()
}

pub fn sensitivity_zone_index(zone: &str) -> Result<usize, ProtocolError> {
    let lower = zone.trim().to_ascii_lowercase();
    SENSITIVITY_ZONES
        .iter()
        .position(|&z| z == lower)
        .ok_or_else(|| ProtocolError::UnknownZone(zone.to_string()))
}

pub fn resolve_zone_spec(spec: &str) -> Result<Vec<usize>, ProtocolError> {
    let mut indices = Vec::new();
    for token in spec.split(',').map(|s| s.trim().to_ascii_lowercase()) {
        if token.is_empty() {
            continue;
        }
        if token == "all" {
            return Ok((0..34).collect());
        }
        if matches!(token.as_str(), "a" | "b" | "c" | "d" | "e") {
            let prefix = token.as_bytes()[0];
            for (i, &z) in SENSITIVITY_ZONES.iter().enumerate() {
                if z.as_bytes()[0] == prefix {
                    indices.push(i);
                }
            }
        } else {
            indices.push(sensitivity_zone_index(&token)?);
        }
    }
    Ok(indices)
}

pub fn encode_sensitivity_cfg(values: &[u16; 34]) -> String {
    let joined: Vec<String> = values.iter().map(|v| v.to_string()).collect();
    format!("Sens:{}:\n", joined.join(":"))
}

pub fn decode_sensitivity_cfg(text: &str) -> Result<[u16; 34], ProtocolError> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    if parts.len() != 36 || parts[0] != "Sens" {
        return Err(ProtocolError::InvalidCfg(
            "expected 'Sens:v1:...:v34:'".to_string(),
        ));
    }
    let mut out = [0u16; 34];
    for (i, p) in parts[1..35].iter().enumerate() {
        out[i] = p
            .parse::<u16>()
            .map_err(|_| ProtocolError::InvalidCfg(format!("invalid integer '{p}'")))?;
    }
    Ok(out)
}

/// Encode sensitivity + metadata into Noron's clipboard sharecode format (`Hl.encode` + `Ld`).
pub fn encode_sharecode(
    values: &[u16; 34],
    fw_ver: &str,
    delay: TouchDelay,
    timestamp: &str,
) -> Result<String, ProtocolError> {
    let cfg = encode_sensitivity_cfg(values);
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(cfg.as_bytes())
        .map_err(|e| ProtocolError::InvalidSharecode(e.to_string()))?;
    let deflated = encoder
        .finish()
        .map_err(|e| ProtocolError::InvalidSharecode(e.to_string()))?;
    let b64 = BASE64_STD.encode(&deflated);
    Ok(format!(
        "### ADX 灵敏度 ###\n# 固件版本 {fw_ver}\n# 触屏延迟（滞留） {}\n# 触屏延迟（队列） {:.2}\n# {timestamp}\n======\n{b64}\n======",
        delay.sleep,
        delay.queue_ms()
    ))
}

/// Decode either a full `======...======` Noron sharecode, raw base64-deflate token, or plain `Sens:...` text (`Nd` / `Ca`).
pub fn decode_sharecode(input: &str) -> Result<[u16; 34], ProtocolError> {
    let sections: Vec<&str> = input.split("======").collect();
    let candidate = if sections.len() == 3 {
        sections[1].trim()
    } else {
        input.trim()
    };

    if candidate.starts_with("Sens:") {
        return decode_sensitivity_cfg(candidate);
    }

    let compact: String = candidate.chars().filter(|c| !c.is_whitespace()).collect();
    if let Ok(compressed) = BASE64_STD.decode(compact.as_bytes()) {
        let mut decoder = DeflateDecoder::new(&compressed[..]);
        let mut inflated = String::new();
        if decoder.read_to_string(&mut inflated).is_ok() {
            if let Ok(vals) = decode_sensitivity_cfg(&inflated) {
                return Ok(vals);
            }
        }
    }

    decode_sensitivity_cfg(input)
        .map_err(|_| ProtocolError::InvalidSharecode("unrecognized sharecode or Sens cfg".into()))
}

pub fn decode_touch_frame(payload: &[u8]) -> Result<Vec<&'static str>, ProtocolError> {
    if payload.len() != 7 {
        return Err(ProtocolError::InvalidTouchFrameLength(payload.len()));
    }
    Ok(TOUCH_ZONE_BITS
        .iter()
        .filter_map(|&(zone, byte_idx, bit_pos)| {
            if ((payload[byte_idx] >> bit_pos) & 1) != 0 {
                Some(zone)
            } else {
                None
            }
        })
        .collect())
}

#[derive(Debug, Default)]
pub struct TouchStreamParser {
    buf: Vec<u8>,
    in_frame: bool,
}

impl TouchStreamParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, data: &[u8]) -> Vec<Vec<&'static str>> {
        let mut frames = Vec::new();
        for &b in data {
            if b == b'(' {
                self.buf.clear();
                self.in_frame = true;
            } else if b == b')' {
                if self.in_frame && self.buf.len() == 7 {
                    if let Ok(zones) = decode_touch_frame(&self.buf) {
                        frames.push(zones);
                    }
                }
                self.buf.clear();
                self.in_frame = false;
            } else if self.in_frame {
                self.buf.push(b);
                if self.buf.len() > 7 {
                    self.buf.clear();
                    self.in_frame = false;
                }
            }
        }
        frames
    }
}

pub fn encode_led_packet(cmd: u8, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + payload.len());
    body.push(LED_DST);
    body.push(LED_SRC);
    body.push((1 + payload.len()) as u8);
    body.push(cmd);
    body.extend_from_slice(payload);

    let checksum: u8 = body.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));

    let mut out = Vec::with_capacity(2 + body.len() * 2);
    out.push(LED_SYNC);
    for &b in body.iter().chain(std::iter::once(&checksum)) {
        if b == LED_SYNC || b == LED_ESCAPE {
            out.push(LED_ESCAPE);
            out.push(b - 1);
        } else {
            out.push(b);
        }
    }
    out
}

pub fn encode_led_set_all_packets(r: u8, g: u8, b: u8) -> (Vec<u8>, Vec<u8>) {
    let set_pkt = encode_led_packet(LED_CMD_SET_ALL, &[0, 32, 0, r, g, b, 0]);
    let commit_pkt = encode_led_packet(LED_CMD_COMMIT, &[]);
    (set_pkt, commit_pkt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_log_get_mode_v113() {
        // Captured from noron_bridge.log: 47 02 a1 04 04 71 ...
        let pkt = [0x47, 0x02, 0xA1, 0x04, 0x04, 0x71, 0x00, 0x01];
        let info = decode_mode_info(&pkt).unwrap();
        assert_eq!(info.player, Player::P1);
        assert_eq!(info.mode, DeviceMode::Io4);
        assert_eq!(info.uuid, "A1");
        assert_eq!(info.hw_ver, "04");
        assert_eq!(info.fw_ver, "4.113");
        assert_eq!(info.ver_num, 113);
        assert_eq!(info.commands(), V100_COMMANDS);
        assert!(!info.supports_queue_delay());

        let hid_info = ModeInfo {
            mode: DeviceMode::Hid,
            ..info
        };
        assert!(hid_info.supports_queue_delay());
    }

    #[test]
    fn real_log_get_tpds_and_rgbt() {
        let tpds = [0x73, 0x05, 0x08];
        let td = decode_touch_delay(V100_COMMANDS, &tpds).unwrap();
        assert_eq!(td.sleep, 5);
        assert_eq!(td.queue_raw, 8);
        assert!((td.queue_ms() - 2.0).abs() < f32::EPSILON);
        assert_eq!(TouchDelay::queue_raw_from_ms(2.25), 9);

        // Captured from noron_bridge.log: 48 ff a1 04 04 71 ff ff ff ...
        let rgbt = [0x48, 0xFF, 0xA1, 0x04, 0x04, 0x71, 0xFF, 0x80, 0x10];
        let light = decode_light_config(&rgbt).unwrap();
        assert_eq!(light.brightness, 255);
        assert_eq!(light.color, [255, 128, 16]);
    }

    #[test]
    fn sensitivity_chunks_crc_and_merge() {
        let values = SensitivityPreset::High.values();
        let pkts = encode_set_sensitivity_chunks(V100_COMMANDS, &values);
        assert_eq!(pkts.len(), 3);
        for (chunk, pkt) in pkts.iter().enumerate() {
            assert_eq!(pkt.len(), 30);
            assert_eq!(&pkt[0..5], &[114, b'R', b'I', b'T', chunk as u8]);
            assert_eq!(pkt[29], crc8_maxim(&pkt[..29]));
        }

        // Convert SET_SENS chunks back into simulated GET_SENS RSP chunks.
        let mut decoded_chunks = [[0u16; 12]; 3];
        for (chunk, pkt) in pkts.iter().enumerate() {
            let mut rsp = vec![LEGACY_COMMANDS.get_sens, b'R', b'S', b'P', chunk as u8];
            rsp.extend_from_slice(&pkt[5..29]);
            decoded_chunks[chunk] = decode_sensitivity_chunk(&rsp, chunk as u8).unwrap();

            let ack = [LEGACY_COMMANDS.set_sens, b'O', b'K', 0x00, chunk as u8];
            verify_set_sensitivity_ack(&ack, chunk as u8).unwrap();
        }
        assert_eq!(merge_sensitivity_chunks(&decoded_chunks), values);
    }

    #[test]
    fn cfg_and_sharecode_roundtrip() {
        let values = SensitivityPreset::Medium.values();
        let cfg = encode_sensitivity_cfg(&values);
        assert_eq!(decode_sensitivity_cfg(&cfg).unwrap(), values);

        let code = encode_sharecode(
            &values,
            "4.113",
            TouchDelay {
                sleep: 2,
                queue_raw: 6,
            },
            "2026-12-06 16-30-00",
        )
        .unwrap();
        assert!(code.contains("======"));
        assert_eq!(decode_sharecode(&code).unwrap(), values);
    }

    #[test]
    fn decode_hid_and_io4_keys() {
        // HID frame (0x02): BTN1 (idx 4), BTN8 (idx 5), SYS_SERVICE (idx 12), SYS_RIGHT (idx 11)
        let mut hid = [0u8; 32];
        hid[0] = 0x02;
        hid[4] = 1;
        hid[5] = 1;
        hid[12] = 1;
        hid[11] = 1;
        let ks = decode_keys(&hid).unwrap();
        assert_eq!(ks.pressed_names(), vec!["BTN1", "BTN8", "SYS_SERVICE", "SYS_RIGHT"]);

        // IO4 frame (0x01): buttons active-low (bit==0 means pressed), system active-high
        let mut io4 = [0u8; 64];
        io4[0] = 0x01;
        io4[29] = 0xFF & !(1 << 2); // BTN1 active-low -> bit 2 = 0
        io4[30] = 0xFF & !(1 << 7); // BTN4 active-low -> bit 7 = 0
        io4[29] |= 1 << 1;          // SYS_TEST active-high -> bit 1 = 1
        let ks2 = decode_keys(&io4).unwrap();
        assert_eq!(ks2.pressed_names(), vec!["BTN1", "BTN4", "SYS_TEST"]);

        let kbd_1p = [0x00, 0x00, 0x1A, 0x14, 0x55, 0x00, 0x00, 0x00]; // w, q, KP_*
        let ks3 = decode_keyboard_keys(&kbd_1p, Player::P1).unwrap();
        assert_eq!(ks3.pressed_names(), vec!["BTN1", "BTN8", "SYS_RIGHT"]);
    }

    #[test]
    fn touch_stream_parser_decodes_frames() {
        let mut parser = TouchStreamParser::new();
        // Set a1 (byte 0 bit 0) and c1 (byte 3 bit 1) and e8 (byte 6 bit 3)
        let stream = [
            b'x', b'(', 0x01, 0x00, 0x00, 0x02, 0x00, 0x00, 0x08, b')', b'(', 0x00, 0x00,
        ];
        let frames = parser.feed(&stream);
        assert_eq!(frames, vec![vec!["a1", "c1", "e8"]]);
    }

    #[test]
    fn led_packet_escaping_handles_sync_and_escape() {
        // body = [0x11, 0x01, 0x08, 0x32, 0x00, 0x20, 0x00, 0xE0, 0xD0, 0x00]
        // sum = 0x11+0x01+0x08+0x32+0x20+0xE0+0xD0 = 0x21C -> 0x1C
        let (set_pkt, commit_pkt) = encode_led_set_all_packets(0xE0, 0xD0, 0x00);
        assert_eq!(set_pkt[0], 0xE0);
        // 0xE0 escaped as [0xD0, 0xDF], 0xD0 escaped as [0xD0, 0xCF]
        assert!(set_pkt.windows(2).any(|w| w == [0xD0, 0xDF]));
        assert!(set_pkt.windows(2).any(|w| w == [0xD0, 0xCF]));
        assert_eq!(*set_pkt.last().unwrap(), 0x1C);
        // Commit: [0xE0, 0x11, 0x01, 0x01, 0x3C, sum=0x4F]
        assert_eq!(commit_pkt, vec![0xE0, 0x11, 0x01, 0x01, 0x3C, 0x4F]);
    }

    #[test]
    fn wire_framing_and_hid_mode_get_mode() {
        let io4 = find_model(0x0CA3, 0x0021).unwrap();
        assert!(io4.wire_prepend_out_id);
        assert_eq!(io4.report_len, 64);
        assert_eq!(io4.out_id, 0x10);
        assert_eq!(io4.in_id, 0x01);

        let hid = find_model(0x2E3C, 0x5750).unwrap();
        assert!(!hid.wire_prepend_out_id);
        assert_eq!(hid.report_len, 32);
        assert_eq!(hid.out_id, 0x00);
        assert_eq!(hid.in_id, 0x00);

        let kbd = find_model(0x2E3C, 0x5767).unwrap();
        assert!(!kbd.wire_prepend_out_id);
        assert_eq!(kbd.report_len, 32);
        assert_eq!(kbd.usb_interface, None);

        // Live-captured 2e3c:5750 GET_MODE response: 47 01 a1 04 04 71 ...
        let pkt = [0x47, 0x01, 0xA1, 0x04, 0x04, 0x71, 0x00, 0x01];
        let info = decode_mode_info(&pkt).unwrap();
        assert_eq!(info.player, Player::P1);
        assert_eq!(info.mode, DeviceMode::Hid);
        assert_eq!(info.fw_ver, "4.113");
        assert!(info.supports_queue_delay());
    }
}
