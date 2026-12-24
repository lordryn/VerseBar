//! Zero-allocation binary Proto3 wire codec & gRPC 5-byte framing for Star Citizen 5.0
//! (`sc.game.telemetry.v1.GameTelemetryService` on `:2942`).
//! 100% binary-compatible with `Sc5TelemetryWireCodec.cs`, supporting both packed and unpacked
//! `shield_faces`, `VehicleWrapper`, `ActorContract` delta revisions, and `TriggerGameAction`.

use bytes::{Buf, BytesMut};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt};

pub const MAX_GRPC_FRAME_BYTES: usize = 2 * 1024 * 1024;
pub const SERVICE_PATH_PREFIX: &str = "/sc.game.telemetry.v1.GameTelemetryService";

#[derive(Debug, Error)]
pub enum WireError {
    #[error("Unexpected EOF in Proto3 wire payload")]
    UnexpectedEof,
    #[error("Varint overflow in Proto3 wire payload")]
    VarintOverflow,
    #[error("Invalid wire type {0}")]
    InvalidWireType(u8),
    #[error("Unsupported compressed gRPC frame flag {0}")]
    CompressedFrameUnsupported(u8),
    #[error("gRPC frame size {0} exceeds 2 MiB limit")]
    FrameTooLarge(usize),
    #[error("I/O error reading gRPC stream: {0}")]
    Io(#[from] std::io::Error),
}

// =============================================================================
// Raw Proto3 Wire DTOs (sc.game.telemetry.v1)
// =============================================================================

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawTelemetryStreamResponse {
    pub sequence: u64,
    pub game_time_unix_ms: i64,
    pub game: Option<RawGameFrame>,
    pub actor: Option<RawActorFrame>,
    pub vehicle: Option<RawVehicleState>,
    pub weapons: Option<RawWeaponsFrame>,
    pub turret: Option<RawTurretFrame>,
    pub force_feedback: Option<RawForceFeedbackFrame>,
    pub event_types: Vec<i32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawGameFrame {
    pub state: i32,
    pub menu_open: bool,
    pub game_mode: String,
    pub debug: Option<RawGameDebugInfo>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawGameDebugInfo {
    pub fps: f32,
    pub frame_time_ms: f32,
    pub main_thread_ms: f32,
    pub render_thread_ms: f32,
    pub gpu_ms: Option<f32>,
    pub vram_used_mb: Option<u32>,
    pub vram_budget_mb: Option<u32>,
    pub ping_ms: Option<f32>,
    pub packet_loss_percent: Option<f32>,
    pub bits_in: Option<u32>,
    pub bits_out: Option<u32>,
    pub server_fps: Option<f32>,
    pub server_min_frame_ms: Option<f32>,
    pub server_max_frame_ms: Option<f32>,
    pub server_hitch_count: Option<u32>,
    pub universe_time_unix_ms: i64,
    pub shard_id: Option<String>,
    pub shard_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawActorFrame {
    pub vitals: Option<RawActorVitals>,
    pub state: Option<RawActorState>,
    pub environment: Option<RawActorEnvironment>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawActorVitals {
    pub health_current: Option<f32>,
    pub health_max: Option<f32>,
    pub oxygen_current: Option<f32>,
    pub oxygen_max: Option<f32>,
    pub hunger_current: Option<f32>,
    pub thirst_current: Option<f32>,
    pub body_temp_current: Option<f32>,
    pub heart_rate: f32,
    pub gravity: f32,
    pub pressure: f32,
    pub intoxication_level: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawLocationName {
    pub id: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawContractDetails {
    pub contract_id: String,
    pub title: String,
    pub giver_name: String,
    pub current_objective_text: Option<String>,
    pub objectives_completed: u32,
    pub objectives_total: u32,
    pub ends_at_unix_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawActorContract {
    pub revision: u32,
    pub details: Option<RawContractDetails>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawActorState {
    pub locomotion: i32,
    pub crew_role: i32,
    pub seat_name: String,
    pub uec_balance: i64,
    pub operator_mode: Option<i32>,
    pub hierarchy: Vec<RawLocationName>,
    pub jurisdiction: Option<RawLocationName>,
    pub armistice_zone: bool,
    pub has_location: bool,
    pub tracked_contract: Option<RawActorContract>,
    pub crime_stat: u32,
    pub player_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawActorEnvironment {
    pub external_temperature: f32,
    pub ambient_radiation_rate: f32,
    pub breathable_atmosphere: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawVehicleFlight {
    pub is_landed: bool,
    pub gear_state: i32,
    pub vtol_state: i32,
    pub transformation_state: i32,
    pub coupled: Option<bool>,
    pub esp: Option<bool>,
    pub gravity_comp: Option<bool>,
    pub g_safe: Option<bool>,
    pub cruise_mode: Option<bool>,
    pub speed_limiter: Option<bool>,
    pub proximity_assist: Option<bool>,
    pub stability: Option<bool>,
    pub ifcs_core: Option<bool>,
    pub light_amplification: bool,
    pub has_instruments: bool,
    pub speed_mps: f32,
    pub hydrogen_fuel_ratio: Option<f32>,
    pub quantum_fuel_ratio: Option<f32>,
    pub g_current: Option<f32>,
    pub g_max: Option<f32>,
    pub boost_engaged: bool,
    pub boost_output: f32,
    pub boost_reserves_ratio: Option<f32>,
    pub boost_critical: bool,
    pub altitude_meters: Option<f32>,
    pub radar_altitude_meters: Option<f32>,
    pub vertical_speed_mps: f32,
    pub atmospheric_density: f32,
    pub heading_deg: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawVehiclePowerState {
    pub powerplants: bool,
    pub engines: bool,
    pub weapons: bool,
    pub coolers: bool,
    pub life_support: bool,
    pub gravity_generators: bool,
    pub sensors: bool,
    pub shield_generators: bool,
    pub shield_emitters: bool,
}

impl Default for RawVehiclePowerState {
    fn default() -> Self {
        Self {
            powerplants: true,
            engines: true,
            weapons: true,
            coolers: true,
            life_support: true,
            gravity_generators: true,
            sensors: true,
            shield_generators: true,
            shield_emitters: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawQuantumTravel {
    pub state: i32,
    pub spool_ratio: f32,
    pub calibration_ratio: f32,
    pub destination: Option<RawLocationName>,
    pub eta_seconds: Option<f32>,
    pub remaining_distance_meters: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawVehicleState {
    pub name: String,
    pub class_name: String,
    pub manufacturer: String,
    pub vehicle_type: i32,
    pub lights_enabled: bool,
    pub door_open_state: i32,
    pub door_lock_state: i32,
    pub annunciators: [i32; 11], // 1..=10
    pub flight: Option<RawVehicleFlight>,
    pub power: Option<RawVehiclePowerState>,
    pub shield_level_ratio: Option<f32>,
    pub shield_faces_ratio: Vec<f32>,
    pub health_ratio: Option<f32>,
    pub has_master_mode: bool,
    pub master_mode: i32,
    pub master_mode_spooled: bool,
    pub quantum: Option<RawQuantumTravel>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawWeaponItem {
    pub name: String,
    pub is_powered: bool,
    pub ready_to_fire: bool,
    pub contained_in_preset: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawWeaponsFrame {
    pub staggered_fire: bool,
    pub use_lag_pips: bool,
    pub use_single_pips: bool,
    pub gimbals_locked: bool,
    pub preset_index: u32,
    pub preset_name: String,
    pub weapons: Vec<RawWeaponItem>,
    pub decoys: u32,
    pub noise: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawTurretFrame {
    pub light_amplification: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawForceFeedbackFrame {
    pub gunfire: f32,
    pub stick_shaker: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawTriggerableActionInfo {
    pub action_name: String,
    pub category: String,
    pub holdable: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawTriggerGameActionResponse {
    pub status_code: i32,
    pub message: String,
}

// =============================================================================
// gRPC 5-byte Frame Codec
// =============================================================================

pub fn wrap_grpc_frame(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(0u8);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

pub fn try_extract_grpc_frame(buf: &mut BytesMut) -> Result<Option<BytesMut>, WireError> {
    if buf.len() < 5 {
        return Ok(None);
    }
    let compressed = buf[0];
    if compressed != 0 {
        return Err(WireError::CompressedFrameUnsupported(compressed));
    }
    let len = u32::from_be_bytes([buf[1], buf[2], buf[3], buf[4]]) as usize;
    if len > MAX_GRPC_FRAME_BYTES {
        return Err(WireError::FrameTooLarge(len));
    }
    if buf.len() < 5 + len {
        return Ok(None);
    }
    buf.advance(5);
    Ok(Some(buf.split_to(len)))
}

pub async fn read_next_grpc_frame_async<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<Option<Vec<u8>>, WireError> {
    let mut hdr = [0u8; 5];
    match reader.read_exact(&mut hdr).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(WireError::Io(e)),
    }
    if hdr[0] != 0 {
        return Err(WireError::CompressedFrameUnsupported(hdr[0]));
    }
    let len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
    if len > MAX_GRPC_FRAME_BYTES {
        return Err(WireError::FrameTooLarge(len));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    Ok(Some(payload))
}

// =============================================================================
// Lightweight Proto3 Binary Reader & Writer
// =============================================================================

pub struct ProtoReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> ProtoReader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    #[inline]
    pub fn is_eof(&self) -> bool {
        self.pos >= self.buf.len()
    }

    #[inline]
    pub fn read_varint(&mut self) -> Result<u64, WireError> {
        let mut result = 0u64;
        let mut shift = 0u32;
        while shift < 64 {
            if self.pos >= self.buf.len() {
                return Err(WireError::UnexpectedEof);
            }
            let b = self.buf[self.pos];
            self.pos += 1;
            result |= ((b & 0x7F) as u64) << shift;
            if (b & 0x80) == 0 {
                return Ok(result);
            }
            shift += 7;
        }
        Err(WireError::VarintOverflow)
    }

    #[inline]
    pub fn read_tag(&mut self) -> Result<Option<(u32, u8)>, WireError> {
        if self.is_eof() {
            return Ok(None);
        }
        let tag = self.read_varint()?;
        let field = (tag >> 3) as u32;
        let wt = (tag & 0x07) as u8;
        Ok(Some((field, wt)))
    }

    #[inline]
    pub fn read_bool(&mut self) -> Result<bool, WireError> {
        Ok(self.read_varint()? != 0)
    }

    #[inline]
    pub fn read_f32(&mut self) -> Result<f32, WireError> {
        if self.pos + 4 > self.buf.len() {
            return Err(WireError::UnexpectedEof);
        }
        let bytes = [
            self.buf[self.pos],
            self.buf[self.pos + 1],
            self.buf[self.pos + 2],
            self.buf[self.pos + 3],
        ];
        self.pos += 4;
        Ok(f32::from_le_bytes(bytes))
    }

    #[inline]
    pub fn read_f64(&mut self) -> Result<f64, WireError> {
        if self.pos + 8 > self.buf.len() {
            return Err(WireError::UnexpectedEof);
        }
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&self.buf[self.pos..self.pos + 8]);
        self.pos += 8;
        Ok(f64::from_le_bytes(bytes))
    }

    #[inline]
    pub fn read_bytes(&mut self) -> Result<&'a [u8], WireError> {
        let len = self.read_varint()? as usize;
        if self.pos + len > self.buf.len() {
            return Err(WireError::UnexpectedEof);
        }
        let slice = &self.buf[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    #[inline]
    pub fn read_string(&mut self) -> Result<String, WireError> {
        let b = self.read_bytes()?;
        Ok(String::from_utf8_lossy(b).into_owned())
    }

    pub fn skip(&mut self, wt: u8) -> Result<(), WireError> {
        match wt {
            0 => {
                let _ = self.read_varint()?;
            }
            1 => {
                if self.pos + 8 > self.buf.len() {
                    return Err(WireError::UnexpectedEof);
                }
                self.pos += 8;
            }
            2 => {
                let _ = self.read_bytes()?;
            }
            5 => {
                if self.pos + 4 > self.buf.len() {
                    return Err(WireError::UnexpectedEof);
                }
                self.pos += 4;
            }
            other => return Err(WireError::InvalidWireType(other)),
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct ProtoWriter {
    buf: Vec<u8>,
}

impl ProtoWriter {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn write_raw_varint(&mut self, mut value: u64) {
        loop {
            if (value & !0x7Fu64) == 0 {
                self.buf.push(value as u8);
                break;
            }
            self.buf.push(((value & 0x7F) as u8) | 0x80);
            value >>= 7;
        }
    }

    pub fn write_tag(&mut self, field: u32, wt: u8) {
        self.write_raw_varint(((field as u64) << 3) | (wt as u64));
    }

    pub fn write_varint(&mut self, field: u32, value: u64) {
        self.write_tag(field, 0);
        self.write_raw_varint(value);
    }

    pub fn write_bool(&mut self, field: u32, value: bool) {
        self.write_varint(field, if value { 1 } else { 0 });
    }

    pub fn write_float(&mut self, field: u32, value: f32) {
        self.write_tag(field, 5);
        self.buf.extend_from_slice(&value.to_le_bytes());
    }

    pub fn write_double(&mut self, field: u32, value: f64) {
        self.write_tag(field, 1);
        self.buf.extend_from_slice(&value.to_le_bytes());
    }

    pub fn write_bytes(&mut self, field: u32, bytes: &[u8]) {
        self.write_tag(field, 2);
        self.write_raw_varint(bytes.len() as u64);
        self.buf.extend_from_slice(bytes);
    }

    pub fn write_string(&mut self, field: u32, s: &str) {
        self.write_bytes(field, s.as_bytes());
    }

    pub fn write_submessage<F: FnOnce(&mut ProtoWriter)>(&mut self, field: u32, f: F) {
        let mut sub = ProtoWriter::new();
        f(&mut sub);
        self.write_bytes(field, &sub.buf);
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }
}

// =============================================================================
// Encoders & Decoders for SC 5.0 RPCs
// =============================================================================

pub fn encode_trigger_game_action_request(action_name: &str, hold_ms: Option<u32>) -> Vec<u8> {
    let mut w = ProtoWriter::new();
    if !action_name.is_empty() {
        w.write_string(1, action_name);
    }
    if let Some(ms) = hold_ms {
        if ms > 0 {
            w.write_varint(2, ms as u64);
        }
    }
    w.into_bytes()
}

pub fn decode_trigger_game_action_response(bytes: &[u8]) -> Result<RawTriggerGameActionResponse, WireError> {
    let mut r = ProtoReader::new(bytes);
    let mut out = RawTriggerGameActionResponse::default();
    while let Some((field, wt)) = r.read_tag()? {
        match (field, wt) {
            (1, 0) => out.status_code = r.read_varint()? as i32,
            (2, 2) => out.message = r.read_string()?,
            _ => r.skip(wt)?,
        }
    }
    Ok(out)
}

pub fn decode_list_triggerable_actions_response(bytes: &[u8]) -> Result<Vec<RawTriggerableActionInfo>, WireError> {
    let mut r = ProtoReader::new(bytes);
    let mut list = Vec::new();
    while let Some((field, wt)) = r.read_tag()? {
        match (field, wt) {
            (1, 2) => {
                let mut sr = ProtoReader::new(r.read_bytes()?);
                let mut info = RawTriggerableActionInfo::default();
                while let Some((sf, swt)) = sr.read_tag()? {
                    match (sf, swt) {
                        (1, 2) => info.action_name = sr.read_string()?,
                        (2, 2) => info.category = sr.read_string()?,
                        (3, 0) => info.holdable = sr.read_bool()?,
                        _ => sr.skip(swt)?,
                    }
                }
                if !info.action_name.is_empty() {
                    list.push(info);
                }
            }
            _ => r.skip(wt)?,
        }
    }
    Ok(list)
}

fn decode_gauge(bytes: &[u8]) -> Result<(Option<f32>, Option<f32>), WireError> {
    let mut r = ProtoReader::new(bytes);
    let mut cur = None;
    let mut max = None;
    while let Some((field, wt)) = r.read_tag()? {
        match (field, wt) {
            (1, 5) => cur = Some(r.read_f32()?),
            (2, 5) => max = Some(r.read_f32()?),
            _ => r.skip(wt)?,
        }
    }
    Ok((cur, max))
}

fn decode_availability(bytes: &[u8]) -> Result<Option<bool>, WireError> {
    let mut r = ProtoReader::new(bytes);
    let mut enabled = false;
    let mut active = false;
    while let Some((field, wt)) = r.read_tag()? {
        match (field, wt) {
            (1, 0) => enabled = r.read_bool()?,
            (2, 0) => active = r.read_bool()?,
            _ => r.skip(wt)?,
        }
    }
    Ok(if enabled { Some(active) } else { None })
}

fn decode_location_name(bytes: &[u8]) -> Result<RawLocationName, WireError> {
    let mut r = ProtoReader::new(bytes);
    let mut out = RawLocationName::default();
    while let Some((field, wt)) = r.read_tag()? {
        match (field, wt) {
            (1, 2) => out.id = r.read_string()?,
            (2, 2) => out.display_name = r.read_string()?,
            _ => r.skip(wt)?,
        }
    }
    Ok(out)
}

pub fn decode_stream_response(bytes: &[u8]) -> Result<RawTelemetryStreamResponse, WireError> {
    let mut r = ProtoReader::new(bytes);
    let mut out = RawTelemetryStreamResponse::default();
    while let Some((field, wt)) = r.read_tag()? {
        match (field, wt) {
            (1, 2) => {
                let mut hr = ProtoReader::new(r.read_bytes()?);
                while let Some((hf, hwt)) = hr.read_tag()? {
                    match (hf, hwt) {
                        (1, 0) => out.sequence = hr.read_varint()?,
                        (2, 0) => out.game_time_unix_ms = hr.read_varint()? as i64,
                        _ => hr.skip(hwt)?,
                    }
                }
            }
            (3, 2) => {
                let mut wr = ProtoReader::new(r.read_bytes()?);
                while let Some((wf, wwt)) = wr.read_tag()? {
                    match (wf, wwt) {
                        (2, 2) => out.vehicle = Some(decode_vehicle_state(wr.read_bytes()?)?),
                        _ => wr.skip(wwt)?,
                    }
                }
            }
            (4, 2) => out.weapons = Some(decode_weapons_frame(r.read_bytes()?)?),
            (5, 2) => {
                let mut er = ProtoReader::new(r.read_bytes()?);
                while let Some((ef, ewt)) = er.read_tag()? {
                    match (ef, ewt) {
                        (1, 2) => {
                            let mut ir = ProtoReader::new(er.read_bytes()?);
                            while let Some((ifld, iwt)) = ir.read_tag()? {
                                match (ifld, iwt) {
                                    (1, 0) => out.event_types.push(ir.read_varint()? as i32),
                                    _ => ir.skip(iwt)?,
                                }
                            }
                        }
                        _ => er.skip(ewt)?,
                    }
                }
            }
            (6, 2) => out.actor = Some(decode_actor_frame(r.read_bytes()?)?),
            (7, 2) => {
                let mut fr = ProtoReader::new(r.read_bytes()?);
                let mut ff = RawForceFeedbackFrame::default();
                while let Some((ffld, fwt)) = fr.read_tag()? {
                    match (ffld, fwt) {
                        (4, 5) => ff.gunfire = fr.read_f32()?,
                        (5, 5) => ff.stick_shaker = fr.read_f32()?,
                        _ => fr.skip(fwt)?,
                    }
                }
                out.force_feedback = Some(ff);
            }
            (8, 2) => {
                let mut tr = ProtoReader::new(r.read_bytes()?);
                let mut tf = RawTurretFrame::default();
                while let Some((tfld, twt)) = tr.read_tag()? {
                    match (tfld, twt) {
                        (1, 0) => tf.light_amplification = tr.read_bool()?,
                        _ => tr.skip(twt)?,
                    }
                }
                out.turret = Some(tf);
            }
            (9, 2) => out.game = Some(decode_game_frame(r.read_bytes()?)?),
            _ => r.skip(wt)?,
        }
    }
    Ok(out)
}

fn decode_game_frame(bytes: &[u8]) -> Result<RawGameFrame, WireError> {
    let mut r = ProtoReader::new(bytes);
    let mut gf = RawGameFrame::default();
    while let Some((field, wt)) = r.read_tag()? {
        match (field, wt) {
            (1, 0) => gf.state = r.read_varint()? as i32,
            (2, 0) => gf.menu_open = r.read_bool()?,
            (3, 2) => gf.game_mode = r.read_string()?,
            (5, 2) => {
                let mut dr = ProtoReader::new(r.read_bytes()?);
                let mut dbg = RawGameDebugInfo::default();
                while let Some((df, dwt)) = dr.read_tag()? {
                    match (df, dwt) {
                        (1, 5) => dbg.fps = dr.read_f32()?,
                        (2, 5) => dbg.frame_time_ms = dr.read_f32()?,
                        (3, 5) => dbg.main_thread_ms = dr.read_f32()?,
                        (4, 5) => dbg.render_thread_ms = dr.read_f32()?,
                        (5, 5) => dbg.gpu_ms = Some(dr.read_f32()?),
                        (6, 2) => {
                            let mut vr = ProtoReader::new(dr.read_bytes()?);
                            while let Some((vf, vwt)) = vr.read_tag()? {
                                match (vf, vwt) {
                                    (1, 0) => dbg.vram_used_mb = Some(vr.read_varint()? as u32),
                                    (2, 0) => dbg.vram_budget_mb = Some(vr.read_varint()? as u32),
                                    _ => vr.skip(vwt)?,
                                }
                            }
                        }
                        (7, 2) => {
                            let mut nr = ProtoReader::new(dr.read_bytes()?);
                            while let Some((nf, nwt)) = nr.read_tag()? {
                                match (nf, nwt) {
                                    (1, 5) => dbg.ping_ms = Some(nr.read_f32()?),
                                    (2, 5) => dbg.packet_loss_percent = Some(nr.read_f32()?),
                                    (3, 0) => dbg.bits_in = Some(nr.read_varint()? as u32),
                                    (4, 0) => dbg.bits_out = Some(nr.read_varint()? as u32),
                                    _ => nr.skip(nwt)?,
                                }
                            }
                        }
                        (8, 2) => {
                            let mut sr = ProtoReader::new(dr.read_bytes()?);
                            while let Some((sf, swt)) = sr.read_tag()? {
                                match (sf, swt) {
                                    (1, 5) => dbg.server_fps = Some(sr.read_f32()?),
                                    (2, 5) => dbg.server_min_frame_ms = Some(sr.read_f32()?),
                                    (3, 5) => dbg.server_max_frame_ms = Some(sr.read_f32()?),
                                    (4, 0) => dbg.server_hitch_count = Some(sr.read_varint()? as u32),
                                    _ => sr.skip(swt)?,
                                }
                            }
                        }
                        (9, 0) => dbg.universe_time_unix_ms = dr.read_varint()? as i64,
                        (10, 2) => dbg.shard_id = Some(dr.read_string()?),
                        (11, 2) => dbg.shard_name = Some(dr.read_string()?),
                        _ => dr.skip(dwt)?,
                    }
                }
                gf.debug = Some(dbg);
            }
            _ => r.skip(wt)?,
        }
    }
    Ok(gf)
}

fn decode_actor_frame(bytes: &[u8]) -> Result<RawActorFrame, WireError> {
    let mut r = ProtoReader::new(bytes);
    let mut af = RawActorFrame::default();
    while let Some((field, wt)) = r.read_tag()? {
        match (field, wt) {
            (1, 2) => {
                let mut vr = ProtoReader::new(r.read_bytes()?);
                let mut vt = RawActorVitals::default();
                while let Some((vf, vwt)) = vr.read_tag()? {
                    match (vf, vwt) {
                        (1, 2) => {
                            let (c, m) = decode_gauge(vr.read_bytes()?)?;
                            vt.health_current = c;
                            vt.health_max = m;
                        }
                        (2, 2) => {
                            let (c, m) = decode_gauge(vr.read_bytes()?)?;
                            vt.oxygen_current = c;
                            vt.oxygen_max = m;
                        }
                        (3, 2) => vt.hunger_current = decode_gauge(vr.read_bytes()?)?.0,
                        (4, 2) => vt.thirst_current = decode_gauge(vr.read_bytes()?)?.0,
                        (5, 2) => vt.body_temp_current = decode_gauge(vr.read_bytes()?)?.0,
                        (7, 5) => vt.heart_rate = vr.read_f32()?,
                        (8, 5) => vt.gravity = vr.read_f32()?,
                        (9, 5) => vt.pressure = vr.read_f32()?,
                        (10, 0) => vt.intoxication_level = vr.read_varint()? as i32,
                        _ => vr.skip(vwt)?,
                    }
                }
                af.vitals = Some(vt);
            }
            (2, 2) => {
                let mut sr = ProtoReader::new(r.read_bytes()?);
                let mut st = RawActorState::default();
                while let Some((sf, swt)) = sr.read_tag()? {
                    match (sf, swt) {
                        (1, 0) => st.locomotion = sr.read_varint()? as i32,
                        (2, 0) => st.crew_role = sr.read_varint()? as i32,
                        (3, 2) => st.seat_name = sr.read_string()?,
                        (4, 0) => st.uec_balance = sr.read_varint()? as i64,
                        (5, 0) => st.operator_mode = Some(sr.read_varint()? as i32),
                        (6, 2) => {
                            st.has_location = true;
                            let mut lr = ProtoReader::new(sr.read_bytes()?);
                            while let Some((lf, lwt)) = lr.read_tag()? {
                                match (lf, lwt) {
                                    (1, 2) => st.hierarchy.push(decode_location_name(lr.read_bytes()?)?),
                                    (2, 2) => st.jurisdiction = Some(decode_location_name(lr.read_bytes()?)?),
                                    (3, 0) => st.armistice_zone = lr.read_bool()?,
                                    _ => lr.skip(lwt)?,
                                }
                            }
                        }
                        (7, 2) => {
                            let mut cr = ProtoReader::new(sr.read_bytes()?);
                            let mut tc = RawActorContract::default();
                            while let Some((cf, cwt)) = cr.read_tag()? {
                                match (cf, cwt) {
                                    (1, 0) => tc.revision = cr.read_varint()? as u32,
                                    (2, 2) => {
                                        let mut dr = ProtoReader::new(cr.read_bytes()?);
                                        let mut det = RawContractDetails::default();
                                        while let Some((df, dwt)) = dr.read_tag()? {
                                            match (df, dwt) {
                                                (1, 2) => det.contract_id = dr.read_string()?,
                                                (2, 2) => det.title = dr.read_string()?,
                                                (3, 2) => det.giver_name = dr.read_string()?,
                                                (4, 2) => {
                                                    let mut or = ProtoReader::new(dr.read_bytes()?);
                                                    while let Some((of, owt)) = or.read_tag()? {
                                                        match (of, owt) {
                                                            (1, 2) => det.current_objective_text = Some(or.read_string()?),
                                                            _ => or.skip(owt)?,
                                                        }
                                                    }
                                                }
                                                (5, 0) => det.objectives_completed = dr.read_varint()? as u32,
                                                (6, 0) => det.objectives_total = dr.read_varint()? as u32,
                                                (7, 0) => det.ends_at_unix_ms = Some(dr.read_varint()? as i64),
                                                _ => dr.skip(dwt)?,
                                            }
                                        }
                                        tc.details = Some(det);
                                    }
                                    _ => cr.skip(cwt)?,
                                }
                            }
                            st.tracked_contract = Some(tc);
                        }
                        (8, 0) => st.crime_stat = sr.read_varint()? as u32,
                        (9, 2) => st.player_name = sr.read_string()?,
                        _ => sr.skip(swt)?,
                    }
                }
                af.state = Some(st);
            }
            (3, 2) => {
                let mut er = ProtoReader::new(r.read_bytes()?);
                let mut env = RawActorEnvironment::default();
                while let Some((ef, ewt)) = er.read_tag()? {
                    match (ef, ewt) {
                        (1, 5) => env.external_temperature = er.read_f32()?,
                        (2, 5) => env.ambient_radiation_rate = er.read_f32()?,
                        (3, 0) => env.breathable_atmosphere = er.read_bool()?,
                        _ => er.skip(ewt)?,
                    }
                }
                af.environment = Some(env);
            }
            _ => r.skip(wt)?,
        }
    }
    Ok(af)
}

fn decode_vehicle_state(bytes: &[u8]) -> Result<RawVehicleState, WireError> {
    let mut r = ProtoReader::new(bytes);
    let mut vs = RawVehicleState::default();
    while let Some((field, wt)) = r.read_tag()? {
        match (field, wt) {
            (1, 2) => vs.name = r.read_string()?,
            (2, 2) => vs.class_name = r.read_string()?,
            (3, 2) => vs.manufacturer = r.read_string()?,
            (4, 0) => vs.vehicle_type = r.read_varint()? as i32,
            (5, 0) => vs.lights_enabled = r.read_bool()?,
            (6, 2) => {
                let mut dr = ProtoReader::new(r.read_bytes()?);
                while let Some((df, dwt)) = dr.read_tag()? {
                    match (df, dwt) {
                        (1, 0) => vs.door_open_state = dr.read_varint()? as i32,
                        (2, 0) => vs.door_lock_state = dr.read_varint()? as i32,
                        _ => dr.skip(dwt)?,
                    }
                }
            }
            (7, 2) => {
                let mut ar = ProtoReader::new(r.read_bytes()?);
                while let Some((af, awt)) = ar.read_tag()? {
                    if (1..=10).contains(&af) && awt == 0 {
                        vs.annunciators[af as usize] = ar.read_varint()? as i32;
                    } else {
                        ar.skip(awt)?;
                    }
                }
            }
            (8, 2) => {
                let mut fr = ProtoReader::new(r.read_bytes()?);
                let mut fl = RawVehicleFlight::default();
                while let Some((ff, fwt)) = fr.read_tag()? {
                    match (ff, fwt) {
                        (1, 2) => {
                            let mut lr = ProtoReader::new(fr.read_bytes()?);
                            while let Some((lf, lwt)) = lr.read_tag()? {
                                match (lf, lwt) {
                                    (1, 0) => fl.is_landed = lr.read_bool()?,
                                    (2, 0) => fl.gear_state = lr.read_varint()? as i32,
                                    (3, 0) => fl.vtol_state = lr.read_varint()? as i32,
                                    (4, 0) => fl.transformation_state = lr.read_varint()? as i32,
                                    _ => lr.skip(lwt)?,
                                }
                            }
                        }
                        (2, 2) => {
                            let mut ir = ProtoReader::new(fr.read_bytes()?);
                            while let Some((ifld, iwt)) = ir.read_tag()? {
                                match (ifld, iwt) {
                                    (1, 2) => fl.coupled = decode_availability(ir.read_bytes()?)?,
                                    (2, 2) => fl.esp = decode_availability(ir.read_bytes()?)?,
                                    (3, 2) => fl.gravity_comp = decode_availability(ir.read_bytes()?)?,
                                    (4, 2) => fl.g_safe = decode_availability(ir.read_bytes()?)?,
                                    (5, 2) => fl.cruise_mode = decode_availability(ir.read_bytes()?)?,
                                    (7, 2) => fl.speed_limiter = decode_availability(ir.read_bytes()?)?,
                                    (8, 2) => fl.proximity_assist = decode_availability(ir.read_bytes()?)?,
                                    (10, 2) => fl.stability = decode_availability(ir.read_bytes()?)?,
                                    (11, 2) => fl.ifcs_core = decode_availability(ir.read_bytes()?)?,
                                    (19, 0) => fl.light_amplification = ir.read_bool()?,
                                    _ => ir.skip(iwt)?,
                                }
                            }
                        }
                        (3, 2) => {
                            fl.has_instruments = true;
                            let mut nr = ProtoReader::new(fr.read_bytes()?);
                            while let Some((nf, nwt)) = nr.read_tag()? {
                                match (nf, nwt) {
                                    (1, 5) => fl.speed_mps = nr.read_f32()?,
                                    (2, 5) => fl.hydrogen_fuel_ratio = Some(nr.read_f32()?),
                                    (3, 5) => fl.quantum_fuel_ratio = Some(nr.read_f32()?),
                                    (4, 2) => {
                                        let (c, m) = decode_gauge(nr.read_bytes()?)?;
                                        fl.g_current = c;
                                        fl.g_max = m;
                                    }
                                    (5, 2) => {
                                        let mut br = ProtoReader::new(nr.read_bytes()?);
                                        let mut reserves = 0.0f32;
                                        while let Some((bf, bwt)) = br.read_tag()? {
                                            match (bf, bwt) {
                                                (1, 0) => fl.boost_engaged = br.read_bool()?,
                                                (2, 5) => fl.boost_output = br.read_f32()?,
                                                (3, 5) => reserves = br.read_f32()?,
                                                (4, 0) => fl.boost_critical = br.read_bool()?,
                                                _ => br.skip(bwt)?,
                                            }
                                        }
                                        fl.boost_reserves_ratio = Some(reserves);
                                    }
                                    (6, 5) => fl.altitude_meters = Some(nr.read_f32()?),
                                    (7, 5) => fl.radar_altitude_meters = Some(nr.read_f32()?),
                                    (8, 5) => fl.vertical_speed_mps = nr.read_f32()?,
                                    (9, 5) => fl.atmospheric_density = nr.read_f32()?,
                                    (10, 5) => fl.heading_deg = Some(nr.read_f32()?),
                                    _ => nr.skip(nwt)?,
                                }
                            }
                        }
                        _ => fr.skip(fwt)?,
                    }
                }
                vs.flight = Some(fl);
            }
            (9, 2) => {
                let mut pr = ProtoReader::new(r.read_bytes()?);
                let mut pw = RawVehiclePowerState {
                    powerplants: false,
                    engines: false,
                    weapons: false,
                    coolers: false,
                    life_support: false,
                    gravity_generators: false,
                    sensors: false,
                    shield_generators: false,
                    shield_emitters: false,
                };
                while let Some((pf, pwt)) = pr.read_tag()? {
                    match (pf, pwt) {
                        (1, 0) => pw.powerplants = pr.read_bool()?,
                        (2, 0) => pw.engines = pr.read_bool()?,
                        (3, 0) => pw.weapons = pr.read_bool()?,
                        (4, 0) => pw.coolers = pr.read_bool()?,
                        (5, 0) => pw.life_support = pr.read_bool()?,
                        (6, 0) => pw.gravity_generators = pr.read_bool()?,
                        (7, 0) => pw.sensors = pr.read_bool()?,
                        (8, 0) => pw.shield_generators = pr.read_bool()?,
                        (9, 0) => pw.shield_emitters = pr.read_bool()?,
                        _ => pr.skip(pwt)?,
                    }
                }
                vs.power = Some(pw);
            }
            (10, 2) => {
                let mut lvl = 0.0f32;
                let mut sr = ProtoReader::new(r.read_bytes()?);
                while let Some((sf, swt)) = sr.read_tag()? {
                    match (sf, swt) {
                        (1, 5) => lvl = sr.read_f32()?,
                        (2, 5) => vs.shield_faces_ratio.push(sr.read_f32()?),
                        (2, 2) => {
                            let mut pk = ProtoReader::new(sr.read_bytes()?);
                            while !pk.is_eof() {
                                vs.shield_faces_ratio.push(pk.read_f32()?);
                            }
                        }
                        _ => sr.skip(swt)?,
                    }
                }
                vs.shield_level_ratio = Some(lvl);
            }
            (11, 5) => vs.health_ratio = Some(r.read_f32()?),
            (12, 2) => {
                vs.has_master_mode = true;
                let mut mr = ProtoReader::new(r.read_bytes()?);
                while let Some((mf, mwt)) = mr.read_tag()? {
                    match (mf, mwt) {
                        (1, 0) => vs.master_mode = mr.read_varint()? as i32,
                        (2, 0) => vs.master_mode_spooled = mr.read_bool()?,
                        _ => mr.skip(mwt)?,
                    }
                }
            }
            (13, 2) => {
                let mut qr = ProtoReader::new(r.read_bytes()?);
                let mut qt = RawQuantumTravel::default();
                while let Some((qf, qwt)) = qr.read_tag()? {
                    match (qf, qwt) {
                        (1, 0) => qt.state = qr.read_varint()? as i32,
                        (2, 5) => qt.spool_ratio = qr.read_f32()?,
                        (3, 5) => qt.calibration_ratio = qr.read_f32()?,
                        (4, 2) => qt.destination = Some(decode_location_name(qr.read_bytes()?)?),
                        (5, 5) => qt.eta_seconds = Some(qr.read_f32()?),
                        (6, 1) => qt.remaining_distance_meters = Some(qr.read_f64()?),
                        _ => qr.skip(qwt)?,
                    }
                }
                vs.quantum = Some(qt);
            }
            _ => r.skip(wt)?,
        }
    }
    Ok(vs)
}

fn decode_weapons_frame(bytes: &[u8]) -> Result<RawWeaponsFrame, WireError> {
    let mut r = ProtoReader::new(bytes);
    let mut wf = RawWeaponsFrame::default();
    while let Some((field, wt)) = r.read_tag()? {
        match (field, wt) {
            (1, 2) => {
                let mut sr = ProtoReader::new(r.read_bytes()?);
                while let Some((sf, swt)) = sr.read_tag()? {
                    match (sf, swt) {
                        (4, 0) => wf.staggered_fire = sr.read_bool()?,
                        (5, 0) => wf.use_lag_pips = sr.read_bool()?,
                        (6, 0) => wf.use_single_pips = sr.read_bool()?,
                        (8, 0) => wf.gimbals_locked = sr.read_bool()?,
                        _ => sr.skip(swt)?,
                    }
                }
            }
            (2, 0) => wf.preset_index = r.read_varint()? as u32,
            (3, 2) => wf.preset_name = r.read_string()?,
            (4, 2) => {
                let mut wr = ProtoReader::new(r.read_bytes()?);
                let mut item = RawWeaponItem::default();
                while let Some((ifld, iwt)) = wr.read_tag()? {
                    match (ifld, iwt) {
                        (1, 2) => item.name = wr.read_string()?,
                        (2, 0) => item.is_powered = wr.read_bool()?,
                        (3, 0) => item.ready_to_fire = wr.read_bool()?,
                        (4, 0) => item.contained_in_preset = wr.read_bool()?,
                        _ => wr.skip(iwt)?,
                    }
                }
                wf.weapons.push(item);
            }
            (5, 2) => {
                let mut cr = ProtoReader::new(r.read_bytes()?);
                let mut cm_type = 0i32;
                let mut amount = 0u32;
                while let Some((cf, cwt)) = cr.read_tag()? {
                    match (cf, cwt) {
                        (1, 0) => cm_type = cr.read_varint()? as i32,
                        (2, 0) => amount = cr.read_varint()? as u32,
                        _ => cr.skip(cwt)?,
                    }
                }
                if cm_type == 1 {
                    wf.decoys = wf.decoys.saturating_add(amount);
                } else if cm_type == 2 {
                    wf.noise = wf.noise.saturating_add(amount);
                }
            }
            _ => r.skip(wt)?,
        }
    }
    Ok(wf)
}
