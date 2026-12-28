use crate::lexer::Span;

#[derive(Debug, Clone)]
pub struct Program {
    pub items: Vec<TopItem>,
    pub item_files: Vec<Option<String>>,
}

impl Program {
    pub fn file_for_item(&self, idx: usize) -> Option<&str> {
        self.item_files.get(idx).and_then(|f| f.as_deref())
    }
}

#[derive(Debug, Clone)]
pub enum TopItem {
    Import(ImportDecl),
    World(WorldDecl),
    Part(PartDecl),
    Prefab(PrefabDecl),
    Entity(EntityDecl),
    Group(GroupDecl),
    Repeat(RepeatDecl),
    Hud(HudDecl),
    Joint(JointDecl),
    Player(PlayerDecl),
    Camera(CameraDecl),
    Light(LightDecl),
    State(StateDecl),
    Fn(FnDecl),
    Invariant(InvariantDecl),
    Event(EventDecl),
    Scenario(ScenarioDecl),
    Fuzz(FuzzDecl),
}

#[derive(Debug, Clone)]
pub struct DeclParam {
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub default: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum RepeatItem {
    Entity(EntityDecl),
    Repeat(RepeatDecl),
}

#[derive(Debug, Clone)]
pub struct RepeatDecl {
    pub var: String,
    pub start: Expr,
    pub end: Expr,
    pub items: Vec<RepeatItem>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct GroupDecl {
    pub name: String,
    pub items: Vec<RepeatItem>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HudWidgetDecl {
    pub kind: String,
    pub field: String,
    pub props: Vec<(String, Expr, Span)>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HudDecl {
    pub widgets: Vec<HudWidgetDecl>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ImportDecl {
    pub path: String,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct WorldDecl {
    pub span: Span,
    pub props: Vec<(String, PropValue, Span)>,
}

#[derive(Debug, Clone)]
pub enum PropValue {
    Expr(Expr),
    Range(f32, f32),
    RangeList(Vec<(f32, f32)>),
    StringList(Vec<String>),
    Fields(Vec<FieldInit>),
    Call { name: String, args: Vec<CallArg> },
}

#[derive(Debug, Clone)]
pub struct FieldInit {
    pub name: String,
    pub ty: TypeExpr,
    pub default: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct PartDecl {
    pub name: String,
    pub params: Vec<DeclParam>,
    pub stages: Vec<PipeCall>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct PipeCall {
    pub name: String,
    pub args: Vec<CallArg>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct CallArg {
    pub name: Option<String>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct PrefabDecl {
    pub name: String,
    pub params: Vec<DeclParam>,
    pub props: Vec<(String, PropValue, Span)>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EntityDecl {
    pub name: String,
    pub prefab: String,
    pub prefab_args: Vec<CallArg>,
    pub at: Expr,
    pub rot: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct JointDecl {
    pub name: String,
    pub kind: String,
    pub props: Vec<(String, PropValue, Span)>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct PlayerDecl {
    pub name: String,
    pub props: Vec<(String, PropValue, Span)>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct CameraDecl {
    pub name: String,
    pub props: Vec<(String, PropValue, Span)>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct LightDecl {
    pub name: String,
    pub props: Vec<(String, PropValue, Span)>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct StateDecl {
    pub fields: Vec<StateField>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct StateField {
    pub hud: bool,
    pub name: String,
    pub ty: TypeExpr,
    pub default: Expr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeExpr {
    I32,
    F32,
    Bool,
    Str,
    Vec3,
    Color,
    Entity,
    Hit,
    Opt(Box<TypeExpr>),
    List(Box<TypeExpr>, usize),
    Unit,
}

#[derive(Debug, Clone)]
pub struct FnDecl {
    pub name: String,
    pub params: Vec<(String, TypeExpr, Span)>,
    pub ret_ty: TypeExpr,
    pub requires: Option<(Expr, Span)>,
    pub ensures: Option<(Expr, Span)>,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct InvariantDecl {
    pub name: String,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum EventKind {
    Init,
    Tick(String),
    Input(String),
    Collide(String, String, String),
    Trigger(String, String),
}

#[derive(Debug, Clone)]
pub struct EventDecl {
    pub kind: EventKind,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ScenarioDecl {
    pub name: String,
    pub seed: Option<u64>,
    pub init_overrides: Vec<(String, Expr, Span)>,
    pub ticks: u32,
    pub inputs: Vec<TimedInput>,
    pub expects: Vec<ExpectClause>,
    pub captures: Vec<CaptureClause>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TimedInput {
    pub start_tick: u32,
    pub end_tick: u32,
    pub fields: Vec<(String, Expr)>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum ExpectClause {
    Within { ticks: u32, cond: Expr, span: Span },
    Always { cond: Expr, span: Span },
    NoTunneling { entity: String, span: Span },
    AllInvariantsHold { span: Span },
}

#[derive(Debug, Clone)]
pub struct CaptureClause {
    pub tick: u32,
    pub camera: String,
    pub filename: String,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FuzzDecl {
    pub name: String,
    pub runs: u32,
    pub ticks: u32,
    pub actions: Vec<String>,
    pub expects: Vec<ExpectClause>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub tail: Option<Box<Expr>>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Let {
        name: String,
        ty: Option<TypeExpr>,
        value: Expr,
        span: Span,
    },
    Assign {
        target: AssignTarget,
        value: Expr,
        span: Span,
    },
    If {
        cond: Expr,
        then_block: Block,
        else_block: Option<Block>,
        span: Span,
    },
    IfLet {
        name: String,
        value: Expr,
        then_block: Block,
        else_block: Option<Block>,
        span: Span,
    },
    ForRange {
        var: String,
        start: i32,
        end: i32,
        body: Block,
        span: Span,
    },
    ForEach {
        var: String,
        list_field: String,
        body: Block,
        span: Span,
    },
    Return {
        value: Option<Expr>,
        span: Span,
    },
    Break {
        span: Span,
    },
    Expr {
        expr: Expr,
        span: Span,
    },
}

#[derive(Debug, Clone)]
pub enum AssignTarget {
    Var(String),
    Field { object: String, field: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone)]
pub enum Expr {
    Int(i32, Span),
    Float(f32, Span),
    Bool(bool, Span),
    Str(String, Span),
    Ident(String, Span),
    EmptyList(Span),
    List(Vec<Expr>, Span),
    Vec2(Box<Expr>, Box<Expr>, Span),
    Vec3(Box<Expr>, Box<Expr>, Box<Expr>, Span),
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
        span: Span,
    },
    Binary {
        op: BinOp,
        left: Box<Expr>,
        right: Box<Expr>,
        span: Span,
    },
    Field {
        object: Box<Expr>,
        field: String,
        span: Span,
    },
    MethodCall {
        object: Box<Expr>,
        method: String,
        args: Vec<CallArg>,
        span: Span,
    },
    Call {
        name: String,
        args: Vec<CallArg>,
        span: Span,
    },
    Pipe {
        stages: Vec<PipeCall>,
        span: Span,
    },
    IfExpr {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
        span: Span,
    },
}

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Expr::Int(_, s)
            | Expr::Float(_, s)
            | Expr::Bool(_, s)
            | Expr::Str(_, s)
            | Expr::Ident(_, s)
            | Expr::EmptyList(s)
            | Expr::List(_, s)
            | Expr::Vec2(_, _, s)
            | Expr::Vec3(_, _, _, s)
            | Expr::Unary { span: s, .. }
            | Expr::Binary { span: s, .. }
            | Expr::Field { span: s, .. }
            | Expr::MethodCall { span: s, .. }
            | Expr::Call { span: s, .. }
            | Expr::Pipe { span: s, .. }
            | Expr::IfExpr { span: s, .. } => *s,
        }
    }
}
