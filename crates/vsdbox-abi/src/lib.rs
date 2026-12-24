use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Shared deterministic 3D vector (right-handed Y-up, meters).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0, z: 0.0 };

    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    pub fn from_array(a: [f32; 3]) -> Self {
        Self { x: a[0], y: a[1], z: a[2] }
    }

    pub fn len_sq(self) -> f32 {
        self.x * self.x + self.y * self.y + self.z * self.z
    }

    pub fn len(self) -> f32 {
        self.len_sq().sqrt()
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

/// Canonical per-tick input frame passed into deterministic WASM simulation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct InputFrame {
    pub move_x: f32,
    pub move_y: f32,
    pub move_z: f32,
    pub look_yaw: f32,
    pub look_pitch: f32,
    pub jump: bool,
    pub fire: bool,
    pub use_btn: bool,
    pub alt: bool,
}

/// Runtime / contract status codes returned by WASM exports (`vsdbox-abi-v1`).
pub mod abi_codes {
    pub const OK: i32 = 0;
    pub const ERR_REQUIRES_FAILED: i32 = 1;
    pub const ERR_ENSURES_FAILED: i32 = 2;
    pub const ERR_INVARIANT_FAILED: i32 = 3;
    pub const ERR_DIV_BY_ZERO: i32 = 4;
    pub const ERR_NAN_DETECTED: i32 = 5;
    pub const ERR_BOUNDS_EXCEEDED: i32 = 6;
}

/// Memory layout constants for `vsdbox-abi-v1` linear memory.
///
/// - `0x0000..0x0040`: InputFrame staging area (9 x 4 bytes = 36 bytes)
/// - `0x0040..0x0050`: Return scratch buffer (Vec3 `[f32; 3]` from host)
/// - `0x0050..0x0070`: Raycast hit staging buffer (`entity: i32, dist: f32, point: [f32; 3], normal: [f32; 3]`)
/// - `0x0080..0x00C0`: Contract failure info (`code: i32`, `id: i32`, `line: i32`)
/// - `0x0100..`: Global `state { ... }` fields and bounded `list<T, N>` buffers (4-byte aligned)
pub mod mem_layout {
    pub const INPUT_BASE: u32 = 0x0000;
    pub const SCRATCH_BASE: u32 = 0x0040;
    pub const RAY_HIT_BASE: u32 = 0x0050;
    /// Non-zero when the host pre-populated state slots (e.g. `scenario { init: { ... } }`) before `vsd_init`.
    pub const STATE_INIT_FLAG: u32 = 0x007C;
    pub const FAILURE_BASE: u32 = 0x0080;
    pub const STATE_BASE: u32 = 0x0100;
}

/// Severity of compiler, geometry, or runtime diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// Structured agent-readable diagnostic with exact source location and fix hint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub col: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix_hint: Option<String>,
}

impl Diagnostic {
    pub fn error(
        code: impl Into<String>,
        message: impl Into<String>,
        line: Option<usize>,
        col: Option<usize>,
        fix_hint: Option<String>,
    ) -> Self {
        Self {
            severity: Severity::Error,
            code: code.into(),
            message: message.into(),
            file: None,
            line,
            col,
            fix_hint,
        }
    }

    pub fn warning(
        code: impl Into<String>,
        message: impl Into<String>,
        line: Option<usize>,
        col: Option<usize>,
        fix_hint: Option<String>,
    ) -> Self {
        Self {
            severity: Severity::Warning,
            code: code.into(),
            message: message.into(),
            file: None,
            line,
            col,
            fix_hint,
        }
    }
}

/// Compact geometric verification report per `part` (inspired by Bndrwe/bob).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeomPartReport {
    pub part: String,
    pub wt: String,
    pub faces: usize,
    pub verts: usize,
    pub vol: f32,
    pub bbox: [[f32; 3]; 2],
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub warnings: Vec<String>,
}

/// Value representation for HUD snapshots and diagnostic telemetry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TelemetryValue {
    I32(i32),
    F32(f32),
    Bool(bool),
    Str(String),
    Vec3([f32; 3]),
    List(Vec<TelemetryValue>),
}

/// Report produced by `vsdbox check`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckReport {
    pub verdict: String,
    pub compile_ms: u64,
    pub wasm_bytes: usize,
    pub geometry: Vec<GeomPartReport>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub spatial_warnings: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub diagnostics: Vec<Diagnostic>,
}

/// Failure detail for a scenario or fuzz run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimFailure {
    pub code: String,
    pub details: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix_hint: Option<String>,
}

/// Result of one deterministic `scenario` block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScenarioReport {
    pub name: String,
    pub status: String,
    pub ticks_run: u32,
    pub seed: u64,
    pub max_fuel_used: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fail_tick: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<SimFailure>,
    pub hud: BTreeMap<String, TelemetryValue>,
    pub state_hash: String,
}

/// Result of one `fuzz` block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FuzzReport {
    pub name: String,
    pub status: String,
    pub runs: u32,
    pub passed: u32,
    pub max_fuel_used: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_failure: Option<ScenarioReport>,
}

/// Full report produced by `vsdbox verify`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerifyReport {
    pub verdict: String,
    pub compile_ms: u64,
    pub sim_ms: u64,
    pub wasm_bytes: usize,
    pub geometry: Vec<GeomPartReport>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub spatial_warnings: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub diagnostics: Vec<Diagnostic>,
    pub scenarios: Vec<ScenarioReport>,
    pub fuzz: Vec<FuzzReport>,
}
