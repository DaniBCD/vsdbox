use crate::ast::TypeExpr;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use vsdbox_abi::{GeomPartReport, InputFrame, Vec3};
use vsdbox_geom::{Aabb, GeomMesh};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WorldSpace {
    #[default]
    ThreeD,
    TwoD,
}

fn default_weather() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorldConfig {
    pub title: String,
    pub gravity: Vec3,
    pub tick_hz: u32,
    pub bounds: [(f32, f32); 3],
    pub sky: String,
    #[serde(default = "default_weather")]
    pub weather: String,
    pub seed: u64,
    pub fuel_per_tick: u64,
    #[serde(default)]
    pub space: WorldSpace,
}

impl Default for WorldConfig {
    fn default() -> Self {
        Self {
            title: "Untitled vsdbox".to_string(),
            gravity: Vec3::new(0.0, -9.81, 0.0),
            tick_hz: 60,
            bounds: [(-150.0, 150.0), (-20.0, 150.0), (-150.0, 150.0)],
            sky: "day".to_string(),
            weather: "auto".to_string(),
            seed: 42,
            fuel_per_tick: 50_000,
            space: WorldSpace::ThreeD,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum BodyKind {
    Static,
    Dynamic { mass: f32 },
    Kinematic,
    Decorative,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColliderKind {
    Auto,
    Box,
    Sphere,
    Capsule,
    Convex,
    Trimesh,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum VisualAnim {
    #[default]
    None,
    Spin { deg_per_sec: f32 },
    Bob { amp: f32, hz: f32 },
    SpinBob { deg_per_sec: f32, amp: f32, hz: f32 },
    Pulse { amp: f32, hz: f32 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrefabConfig {
    pub id: u32,
    pub name: String,
    pub part_name: String,
    #[serde(default)]
    pub rig_name: Option<String>,
    pub body: BodyKind,
    pub collider: ColliderKind,
    pub trigger: bool,
    #[serde(default)]
    pub destructible: bool,
    #[serde(default)]
    pub anim: VisualAnim,
    #[serde(default)]
    pub trail_color: Option<[f32; 3]>,
    pub friction: f32,
    pub restitution: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityConfig {
    pub id: u32,
    pub name: String,
    pub prefab_id: u32,
    pub position: Vec3,
    pub rotation_deg: Vec3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WheelJointConfig {
    pub id: u32,
    pub name: String,
    pub chassis_entity_id: u32,
    pub wheel_entity_id: u32,
    pub anchor: Vec3,
    pub axis: Vec3,
    pub suspension_rest: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub steerable: bool,
    pub driven: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayerMode {
    Fps,
    Tps,
    Vehicle { target_entity_id: u32 },
    Side2D,
    TopDown2D,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerConfig {
    pub entity_id: u32,
    pub name: String,
    pub mode: PlayerMode,
    pub spawn: Vec3,
    pub speed: f32,
    pub jump: f32,
    pub height: f32,
    pub radius: f32,
    #[serde(default)]
    pub mesh_part: Option<String>,
    #[serde(default)]
    pub rig_name: Option<String>,
    #[serde(default)]
    pub crosshair: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraConfig {
    pub name: String,
    pub at: Vec3,
    pub look: Vec3,
    pub fov: f32,
    #[serde(default)]
    pub ortho: Option<f32>,
    #[serde(default)]
    pub follow: Option<u32>,
    #[serde(default)]
    pub offset: Option<Vec3>,
    #[serde(default)]
    pub smooth: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LightConfig {
    pub name: String,
    pub at: Vec3,
    pub color: [f32; 3],
    pub intensity: f32,
    pub radius: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ListElemType {
    I32,
    F32,
    Bool,
    Str,
    Vec3,
    Entity,
}

impl ListElemType {
    pub fn byte_size(self) -> u32 {
        match self {
            ListElemType::Vec3 => 12,
            _ => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StateSlotType {
    I32,
    F32,
    Bool,
    Str,
    Vec3,
    Entity,
    List(ListElemType, usize),
}

impl StateSlotType {
    pub fn byte_size(self) -> u32 {
        match self {
            StateSlotType::Vec3 => 12,
            StateSlotType::List(elem, cap) => 4 + (cap as u32) * elem.byte_size(),
            _ => 4,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum StateDefault {
    I32(i32),
    F32(f32),
    Bool(bool),
    Str(i32),
    Vec3([f32; 3]),
    Entity(u32),
    EmptyList,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StateSlot {
    pub name: String,
    pub hud: bool,
    pub ty: StateSlotType,
    pub offset: u32,
    pub default: StateDefault,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContractMeta {
    pub id: i32,
    pub kind: String,
    pub name: String,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimedInputConfig {
    pub start_tick: u32,
    pub end_tick: u32,
    pub frame: InputFrame,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ExpectKind {
    Within { ticks: u32, expect_id: i32, line: usize, label: String },
    Always { expect_id: i32, line: usize, label: String },
    NoTunneling { entity_id: u32, entity_name: String, line: usize },
    AllInvariantsHold { line: usize },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureConfig {
    pub tick: u32,
    pub camera: String,
    pub filename: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupEntityConfig {
    pub name: String,
    pub prefab_id: u32,
    pub position: Vec3,
    pub rotation_deg: Vec3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupConfig {
    pub id: u32,
    pub name: String,
    pub entities: Vec<GroupEntityConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScenarioConfig {
    pub name: String,
    pub seed: u64,
    #[serde(default)]
    pub init_overrides: Vec<(usize, StateDefault)>,
    pub ticks: u32,
    pub inputs: Vec<TimedInputConfig>,
    pub expects: Vec<ExpectKind>,
    pub captures: Vec<CaptureConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FuzzConfig {
    pub name: String,
    pub runs: u32,
    pub ticks: u32,
    pub actions: Vec<String>,
    pub expects: Vec<ExpectKind>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum HudWidgetKind {
    Bar { max: f32 },
    Text,
    Table,
    Banner {
        #[serde(default)]
        when_eq: Option<String>,
        #[serde(default)]
        unless_eq: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HudWidgetConfig {
    pub field: String,
    pub label: String,
    pub color: [f32; 3],
    pub kind: HudWidgetKind,
}

/// Complete Layer-1 compiled output ready for `vsdbox-sim` + `vsdbox-vm`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiledGame {
    pub world: WorldConfig,
    pub parts: HashMap<String, GeomMesh>,
    #[serde(default)]
    pub rigs: HashMap<String, vsdbox_geom::rig::CharacterRig>,
    #[serde(default)]
    pub textures: Vec<vsdbox_geom::texture::TextureAsset>,
    pub part_aabbs: HashMap<String, Aabb>,
    pub part_order: Vec<String>,
    pub geometry_reports: Vec<GeomPartReport>,
    pub spatial_warnings: Vec<String>,
    pub prefabs: Vec<PrefabConfig>,
    pub entities: Vec<EntityConfig>,
    #[serde(default)]
    pub groups: Vec<GroupConfig>,
    #[serde(default)]
    pub hud_widgets: Vec<HudWidgetConfig>,
    pub joints: Vec<WheelJointConfig>,
    pub player: Option<PlayerConfig>,
    pub cameras: Vec<CameraConfig>,
    #[serde(default)]
    pub lights: Vec<LightConfig>,
    pub state_slots: Vec<StateSlot>,
    pub strings: Vec<String>,
    pub contracts: Vec<ContractMeta>,
    pub scenarios: Vec<ScenarioConfig>,
    pub fuzzes: Vec<FuzzConfig>,
    #[serde(skip)]
    pub wasm: Vec<u8>,
}

impl CompiledGame {
    pub fn string_by_id(&self, id: i32) -> &str {
        self.strings
            .get(id as usize)
            .map(|s| s.as_str())
            .unwrap_or("")
    }

    pub fn part_for_prefab(&self, prefab_id: u32) -> Option<&GeomMesh> {
        let p = self.prefabs.iter().find(|p| p.id == prefab_id)?;
        self.parts.get(&p.part_name)
    }

    pub fn state_byte_len(&self) -> usize {
        self.state_slots
            .iter()
            .map(|s| s.ty.byte_size() as usize)
            .sum::<usize>()
            + 64
    }
}

pub fn slot_type_from_ast(ty: &TypeExpr) -> Option<StateSlotType> {
    match ty {
        TypeExpr::I32 => Some(StateSlotType::I32),
        TypeExpr::F32 => Some(StateSlotType::F32),
        TypeExpr::Bool => Some(StateSlotType::Bool),
        TypeExpr::Str => Some(StateSlotType::Str),
        TypeExpr::Vec3 => Some(StateSlotType::Vec3),
        TypeExpr::Entity => Some(StateSlotType::Entity),
        TypeExpr::List(inner, cap) if *cap > 0 && *cap <= 1024 => {
            let elem = match inner.as_ref() {
                TypeExpr::I32 => ListElemType::I32,
                TypeExpr::F32 => ListElemType::F32,
                TypeExpr::Bool => ListElemType::Bool,
                TypeExpr::Str => ListElemType::Str,
                TypeExpr::Vec3 => ListElemType::Vec3,
                TypeExpr::Entity => ListElemType::Entity,
                _ => return None,
            };
            Some(StateSlotType::List(elem, *cap))
        }
        _ => None,
    }
}
