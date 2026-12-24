use crate::ast::*;
use crate::ir::*;
use crate::lexer::Span;
use std::collections::{HashMap, HashSet};
use vsdbox_abi::{mem_layout, Diagnostic, GeomPartReport, InputFrame, Vec3};
use vsdbox_geom::{parse_hex_color, Aabb, GeomMesh, Material, SurfacePattern};

pub struct CheckedProgram {
    pub program: Program,
    pub world: WorldConfig,
    pub parts: HashMap<String, GeomMesh>,
    pub part_aabbs: HashMap<String, Aabb>,
    pub part_order: Vec<String>,
    pub geometry_reports: Vec<GeomPartReport>,
    pub spatial_warnings: Vec<String>,
    pub prefabs: Vec<PrefabConfig>,
    pub prefab_ids: HashMap<String, u32>,
    pub entities: Vec<EntityConfig>,
    pub entity_ids: HashMap<String, u32>,
    pub groups: Vec<GroupConfig>,
    pub group_ids: HashMap<String, u32>,
    pub joints: Vec<WheelJointConfig>,
    pub joint_ids: HashMap<String, u32>,
    pub player: Option<PlayerConfig>,
    pub cameras: Vec<CameraConfig>,
    pub lights: Vec<LightConfig>,
    pub state_slots: Vec<StateSlot>,
    pub state_index: HashMap<String, usize>,
    pub strings: Vec<String>,
    pub string_ids: HashMap<String, i32>,
    pub contracts: Vec<ContractMeta>,
    pub scenarios: Vec<ScenarioConfig>,
    pub fuzzes: Vec<FuzzConfig>,
    pub expect_exprs: Vec<(i32, Expr, Span)>,
    pub fn_sigs: HashMap<String, (Vec<TypeExpr>, TypeExpr)>,
    pub warnings: Vec<Diagnostic>,
}

impl CheckedProgram {
    pub fn intern_string(&mut self, s: &str) -> i32 {
        if let Some(&id) = self.string_ids.get(s) {
            id
        } else {
            let id = self.strings.len() as i32;
            self.strings.push(s.to_string());
            self.string_ids.insert(s.to_string(), id);
            id
        }
    }
}

pub fn check_program(program: Program) -> Result<CheckedProgram, Vec<Diagnostic>> {
    let mut errors = Vec::new();
    let mut checked = CheckedProgram {
        program: program.clone(),
        world: WorldConfig::default(),
        parts: HashMap::new(),
        part_aabbs: HashMap::new(),
        part_order: Vec::new(),
        geometry_reports: Vec::new(),
        spatial_warnings: Vec::new(),
        prefabs: Vec::new(),
        prefab_ids: HashMap::new(),
        entities: Vec::new(),
        entity_ids: HashMap::new(),
        groups: Vec::new(),
        group_ids: HashMap::new(),
        joints: Vec::new(),
        joint_ids: HashMap::new(),
        player: None,
        cameras: Vec::new(),
        lights: Vec::new(),
        state_slots: Vec::new(),
        state_index: HashMap::new(),
        strings: vec!["".to_string()],
        string_ids: HashMap::from([("".to_string(), 0)]),
        contracts: Vec::new(),
        scenarios: Vec::new(),
        fuzzes: Vec::new(),
        expect_exprs: Vec::new(),
        fn_sigs: HashMap::new(),
        warnings: Vec::new(),
    };

    let tag_item_file = |errs: &mut [Diagnostic], file: Option<&str>| {
        if let Some(f) = file {
            for d in errs {
                if d.file.is_none() {
                    d.file = Some(f.to_string());
                }
            }
        }
    };

    // Pass 1: World & Parts (Geometry)
    let mut seen_world = false;
    for (idx, item) in program.items.iter().enumerate() {
        let err_start = errors.len();
        match item {
            TopItem::World(w) => {
                if seen_world {
                    errors.push(Diagnostic::error(
                        "E_DUPLICATE_WORLD",
                        "duplicate `world` block (a game may only define one `world` block across all imported files)".to_string(),
                        Some(w.span.line),
                        Some(w.span.col),
                        Some("Keep `world { ... }` in your main entry file and remove it from imported modules".to_string()),
                    ));
                } else {
                    seen_world = true;
                    eval_world(w, &mut checked.world, &mut errors);
                }
            }
            TopItem::Part(p) => match eval_pipe_stages(&p.stages, &checked.parts) {
                Ok(mesh) => {
                    let report = mesh.report(&p.name);
                    if report.wt != "ok" && !mesh.is_plane {
                        errors.push(Diagnostic::error(
                            "E_GEOM_NOT_WATERTIGHT",
                            format!("part '{}' is not a watertight closed solid", p.name),
                            Some(p.span.line),
                            Some(p.span.col),
                            Some("Ensure all primitives are closed solids before exporting".to_string()),
                        ));
                    }
                    if report.vol <= 0.0 && !mesh.is_plane {
                        errors.push(Diagnostic::error(
                            "E_GEOM_ZERO_VOLUME",
                            format!("part '{}' has zero or degenerate volume", p.name),
                            Some(p.span.line),
                            Some(p.span.col),
                            Some("Use positive dimensions for box/cyl/sphere/cone".to_string()),
                        ));
                    }
                    let bb = mesh.aabb();
                    checked.part_aabbs.insert(p.name.clone(), bb);
                    checked.parts.insert(p.name.clone(), mesh);
                    checked.part_order.push(p.name.clone());
                    checked.geometry_reports.push(report);
                }
                Err(d) => errors.push(d),
            },
            _ => {}
        }
        tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
    }

    // Pass 2: Prefabs
    for (idx, item) in program.items.iter().enumerate() {
        if let TopItem::Prefab(pf) = item {
            let err_start = errors.len();
            let id = (checked.prefabs.len() + 1) as u32;
            match eval_prefab(id, pf, &mut checked) {
                Ok(cfg) => {
                    checked.prefab_ids.insert(cfg.name.clone(), id);
                    checked.prefabs.push(cfg);
                }
                Err(d) => errors.push(d),
            }
            tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
        }
    }

    // Pass 3: Entities & Player (entity IDs start at 1; 0 is reserved for `none`)
    for (idx, item) in program.items.iter().enumerate() {
        if let TopItem::Entity(e) = item {
            let err_start = errors.len();
            let id = (checked.entities.len() + 1) as u32;
            let Some(&prefab_id) = checked.prefab_ids.get(&e.prefab) else {
                errors.push(Diagnostic::error(
                    "E_UNKNOWN_PREFAB",
                    format!("entity '{}' references unknown prefab '{}'", e.name, e.prefab),
                    Some(e.span.line),
                    Some(e.span.col),
                    Some(format!("Define `prefab {} {{ ... }}` before entity '{}'", e.prefab, e.name)),
                ));
                tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
                continue;
            };
            let pos = match eval_const_vec3(&e.at) {
                Ok(v) => v,
                Err(d) => {
                    errors.push(d);
                    Vec3::ZERO
                }
            };
            let rot = match &e.rot {
                Some(r) => match eval_const_vec3(r) {
                    Ok(v) => v,
                    Err(d) => {
                        errors.push(d);
                        Vec3::ZERO
                    }
                },
                None => Vec3::ZERO,
            };
            checked.entity_ids.insert(e.name.clone(), id);
            checked.entities.push(EntityConfig {
                id,
                name: e.name.clone(),
                prefab_id,
                position: pos,
                rotation_deg: rot,
            });
            tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
        }
    }

    // Pass 3b: Declarative entity groups (loaded/unloaded on demand)
    for (idx, item) in program.items.iter().enumerate() {
        if let TopItem::Group(g) = item {
            let err_start = errors.len();
            if checked.group_ids.contains_key(&g.name) {
                errors.push(Diagnostic::error(
                    "E_DUPLICATE_GROUP",
                    format!("duplicate group '{}'", g.name),
                    Some(g.span.line),
                    Some(g.span.col),
                    Some("Give each `group` block a unique name".to_string()),
                ));
                tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
                continue;
            }
            let id = (checked.groups.len() + 1) as u32;
            let mut group_entities = Vec::new();
            for e in &g.entities {
                let Some(&prefab_id) = checked.prefab_ids.get(&e.prefab) else {
                    errors.push(Diagnostic::error(
                        "E_UNKNOWN_PREFAB",
                        format!("group '{}' entity '{}' references unknown prefab '{}'", g.name, e.name, e.prefab),
                        Some(e.span.line),
                        Some(e.span.col),
                        Some(format!("Define `prefab {} {{ ... }}` before group '{}'", e.prefab, g.name)),
                    ));
                    continue;
                };
                let pos = match eval_const_vec3(&e.at) {
                    Ok(v) => v,
                    Err(d) => {
                        errors.push(d);
                        Vec3::ZERO
                    }
                };
                let rot = match &e.rot {
                    Some(r) => match eval_const_vec3(r) {
                        Ok(v) => v,
                        Err(d) => {
                            errors.push(d);
                            Vec3::ZERO
                        }
                    },
                    None => Vec3::ZERO,
                };
                group_entities.push(GroupEntityConfig {
                    name: e.name.clone(),
                    prefab_id,
                    position: pos,
                    rotation_deg: rot,
                });
            }
            checked.group_ids.insert(g.name.clone(), id);
            checked.groups.push(GroupConfig {
                id,
                name: g.name.clone(),
                entities: group_entities,
            });
            tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
        }
    }

    // Player gets its own entity ID (for FPS/TPS) or binds to vehicle target
    for (idx, item) in program.items.iter().enumerate() {
        if let TopItem::Player(pl) = item {
            let err_start = errors.len();
            let entity_id = (checked.entities.len() + 1) as u32;
            match eval_player(entity_id, pl, &checked.entity_ids, &checked.parts) {
                Ok(cfg) => {
                    checked.entity_ids.insert(cfg.name.clone(), cfg.entity_id);
                    checked.player = Some(cfg);
                }
                Err(d) => errors.push(d),
            }
            tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
        }
    }

    // Pass 4: Joints & Cameras & Lights & State & Function Signatures
    let mut state_offset = mem_layout::STATE_BASE;
    let mut fn_locs: HashMap<String, (Option<String>, Span)> = HashMap::new();
    for (idx, item) in program.items.iter().enumerate() {
        let err_start = errors.len();
        match item {
            TopItem::Joint(j) => {
                let id = (checked.joints.len() + 1) as u32;
                match eval_joint(id, j, &checked.entity_ids) {
                    Ok(cfg) => {
                        checked.joint_ids.insert(cfg.name.clone(), id);
                        checked.joints.push(cfg);
                    }
                    Err(d) => errors.push(d),
                }
            }
            TopItem::Camera(c) => match eval_camera(c) {
                Ok(cfg) => checked.cameras.push(cfg),
                Err(d) => errors.push(d),
            },
            TopItem::Light(l) => match eval_light(l) {
                Ok(cfg) => checked.lights.push(cfg),
                Err(d) => errors.push(d),
            },
            TopItem::State(st) => {
                for f in &st.fields {
                    if checked.state_index.contains_key(&f.name) {
                        errors.push(Diagnostic::error(
                            "E_DUPLICATE_STATE_FIELD",
                            format!("duplicate state field '{}'", f.name),
                            Some(f.span.line),
                            Some(f.span.col),
                            Some("Each state field name must be unique across all imported files".to_string()),
                        ));
                        continue;
                    }
                    let Some(slot_ty) = slot_type_from_ast(&f.ty) else {
                        errors.push(Diagnostic::error(
                            "E_UNSUPPORTED_STATE_TYPE",
                            format!("unsupported state type for '{}'", f.name),
                            Some(f.span.line),
                            Some(f.span.col),
                            Some("Supported state types: i32, f32, bool, str, vec3, entity, list<T, N>".to_string()),
                        ));
                        continue;
                    };
                    let default = match eval_state_default(&f.default, slot_ty, &mut checked) {
                        Ok(v) => v,
                        Err(d) => {
                            errors.push(d);
                            StateDefault::I32(0)
                        }
                    };
                    let size = slot_ty.byte_size();
                    let slot_idx = checked.state_slots.len();
                    checked.state_index.insert(f.name.clone(), slot_idx);
                    checked.state_slots.push(StateSlot {
                        name: f.name.clone(),
                        hud: f.hud,
                        ty: slot_ty,
                        offset: state_offset,
                        default,
                    });
                    state_offset += size;
                }
            }
            TopItem::Fn(f) => {
                let params: Vec<TypeExpr> = f.params.iter().map(|(_, t, _)| t.clone()).collect();
                checked.fn_sigs.insert(f.name.clone(), (params, f.ret_ty.clone()));
                fn_locs.insert(
                    f.name.clone(),
                    (program.file_for_item(idx).map(|s| s.to_string()), f.span),
                );
            }
            _ => {}
        }
        tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
    }

    // Pass 5: Static spatial checks (detect near-touch gaps & heavy overlaps between initial entities)
    check_initial_spatial_layout(&mut checked);

    // Pass 6: Type-check functions, enforce totality (no recursion), check contract purity, events, invariants
    let mut call_graph: HashMap<String, HashSet<String>> = HashMap::new();
    for (idx, item) in program.items.iter().enumerate() {
        let err_start = errors.len();
        match item {
            TopItem::Fn(f) => {
                let mut env = HashMap::new();
                for (pname, pty, _) in &f.params {
                    env.insert(pname.clone(), pty.clone());
                }
                if let Some((req, rspan)) = &f.requires {
                    if let Err(d) = check_pure_expr(req, *rspan) {
                        errors.push(d);
                    }
                    match check_expr(req, &env, &mut checked, &mut None) {
                        Ok(TypeExpr::Bool) => {}
                        Ok(other) => errors.push(Diagnostic::error(
                            "E_CONTRACT_TYPE",
                            format!("`requires` clause must return bool, found {:?}", other),
                            Some(rspan.line),
                            Some(rspan.col),
                            None,
                        )),
                        Err(d) => errors.push(d),
                    }
                }
                if let Some((ens, espan)) = &f.ensures {
                    if let Err(d) = check_pure_expr(ens, *espan) {
                        errors.push(d);
                    }
                    let mut ens_env = env.clone();
                    ens_env.insert("result".to_string(), f.ret_ty.clone());
                    match check_expr(ens, &ens_env, &mut checked, &mut None) {
                        Ok(TypeExpr::Bool) => {}
                        Ok(other) => errors.push(Diagnostic::error(
                            "E_CONTRACT_TYPE",
                            format!("`ensures` clause must return bool, found {:?}", other),
                            Some(espan.line),
                            Some(espan.col),
                            None,
                        )),
                        Err(d) => errors.push(d),
                    }
                }
                let mut callees = HashSet::new();
                match check_block(&f.body, &mut env, &mut checked, &mut Some(&mut callees)) {
                    Ok(ty) => {
                        if f.ret_ty != TypeExpr::Unit && ty != f.ret_ty {
                            errors.push(Diagnostic::error(
                                "E_RETURN_TYPE",
                                format!("function '{}' expects return {:?}, got {:?}", f.name, f.ret_ty, ty),
                                Some(f.span.line),
                                Some(f.span.col),
                                None,
                            ));
                        }
                    }
                    Err(d) => errors.push(d),
                }
                call_graph.insert(f.name.clone(), callees);
            }
            TopItem::Invariant(inv) => {
                if let Err(d) = check_pure_block(&inv.body, inv.span) {
                    errors.push(d);
                }
                let mut env = HashMap::new();
                match check_block(&inv.body, &mut env, &mut checked, &mut None) {
                    Ok(TypeExpr::Bool) => {}
                    Ok(other) => errors.push(Diagnostic::error(
                        "E_INVARIANT_TYPE",
                        format!("invariant '{}' must evaluate to bool, got {:?}", inv.name, other),
                        Some(inv.span.line),
                        Some(inv.span.col),
                        None,
                    )),
                    Err(d) => errors.push(d),
                }
            }
            TopItem::Event(ev) => {
                let mut env = HashMap::new();
                match &ev.kind {
                    EventKind::Init => {}
                    EventKind::Tick(dt) => {
                        env.insert(dt.clone(), TypeExpr::F32);
                    }
                    EventKind::Input(inp) => {
                        env.insert(inp.clone(), TypeExpr::Unit); // special input object
                    }
                    EventKind::Collide(a, b, imp) => {
                        env.insert(a.clone(), TypeExpr::Entity);
                        env.insert(b.clone(), TypeExpr::Entity);
                        env.insert(imp.clone(), TypeExpr::F32);
                    }
                    EventKind::Trigger(z, o) => {
                        env.insert(z.clone(), TypeExpr::Entity);
                        env.insert(o.clone(), TypeExpr::Entity);
                    }
                }
                if let Err(d) = check_block(&ev.body, &mut env, &mut checked, &mut None) {
                    errors.push(d);
                }
            }
            TopItem::Scenario(sc) => {
                match eval_scenario(sc, &mut checked) {
                    Ok(cfg) => checked.scenarios.push(cfg),
                    Err(d) => errors.push(d),
                }
            }
            TopItem::Fuzz(fz) => {
                match eval_fuzz(fz, &mut checked) {
                    Ok(cfg) => checked.fuzzes.push(cfg),
                    Err(d) => errors.push(d),
                }
            }
            _ => {}
        }
        tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
    }

    // Recursion detection (totality check)
    if let Some(cycle_fn) = find_recursion(&call_graph) {
        let (file, line, col) = match fn_locs.get(&cycle_fn) {
            Some((f, sp)) => (f.clone(), Some(sp.line), Some(sp.col)),
            None => (None, None, None),
        };
        let mut diag = Diagnostic::error(
            "E_RECURSION_FORBIDDEN",
            format!("recursive call cycle involving function '{}' is forbidden for deterministic termination", cycle_fn),
            line,
            col,
            Some("Replace recursion with a bounded `for i in 0..N` loop".to_string()),
        );
        diag.file = file;
        errors.push(diag);
    }

    if errors.is_empty() {
        Ok(checked)
    } else {
        Err(errors)
    }
}

fn find_recursion(graph: &HashMap<String, HashSet<String>>) -> Option<String> {
    fn dfs(
        node: &str,
        graph: &HashMap<String, HashSet<String>>,
        visiting: &mut HashSet<String>,
        visited: &mut HashSet<String>,
    ) -> Option<String> {
        if visiting.contains(node) {
            return Some(node.to_string());
        }
        if visited.contains(node) {
            return None;
        }
        visiting.insert(node.to_string());
        if let Some(neighbors) = graph.get(node) {
            for next in neighbors {
                if let Some(c) = dfs(next, graph, visiting, visited) {
                    return Some(c);
                }
            }
        }
        visiting.remove(node);
        visited.insert(node.to_string());
        None
    }
    let mut visited = HashSet::new();
    let mut visiting = HashSet::new();
    for node in graph.keys() {
        if let Some(c) = dfs(node, graph, &mut visiting, &mut visited) {
            return Some(c);
        }
    }
    None
}

fn check_pure_block(block: &Block, span: Span) -> Result<(), Diagnostic> {
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let { value, span: s, .. } => check_pure_expr(value, *s)?,
            Stmt::Assign { target, value, span: s } => {
                if let AssignTarget::Field { object, .. } = target {
                    if object == "state" {
                        return Err(Diagnostic::error(
                            "E_IMPURE_CONTRACT",
                            "invariant block cannot mutate `state`",
                            Some(s.line),
                            Some(s.col),
                            Some("Use only read-only expressions and local `let` bindings in invariants".to_string()),
                        ));
                    }
                }
                check_pure_expr(value, *s)?;
            }
            Stmt::Expr { expr: e, span: s } => check_pure_expr(e, *s)?,
            Stmt::If { cond, then_block, else_block, span: s } => {
                check_pure_expr(cond, *s)?;
                check_pure_block(then_block, *s)?;
                if let Some(eb) = else_block {
                    check_pure_block(eb, *s)?;
                }
            }
            Stmt::IfLet { value, then_block, else_block, span: s, .. } => {
                check_pure_expr(value, *s)?;
                check_pure_block(then_block, *s)?;
                if let Some(eb) = else_block {
                    check_pure_block(eb, *s)?;
                }
            }
            Stmt::ForRange { body, span: s, .. } => {
                check_pure_block(body, *s)?;
            }
            Stmt::ForEach { body, span: s, .. } => {
                check_pure_block(body, *s)?;
            }
            Stmt::Return { value: opt, span: s } => {
                if let Some(e) = opt {
                    check_pure_expr(e, *s)?;
                }
            }
            Stmt::Break { .. } => {}
        }
    }
    if let Some(tail) = &block.tail {
        check_pure_expr(tail, span)?;
    }
    Ok(())
}

fn check_pure_expr(expr: &Expr, span: Span) -> Result<(), Diagnostic> {
    match expr {
        Expr::Call { name, args, .. } => {
            let impure = matches!(
                name.as_str(),
                "set_pos" | "set_rot" | "set_vel" | "apply_force" | "apply_impulse" | "set_gravity" | "set_wheel_drive" | "spawn" | "despawn" | "load_group" | "unload_group" | "unload_groups" | "rand_f32" | "rand_range"
            );
            if impure {
                return Err(Diagnostic::error(
                    "E_IMPURE_CONTRACT",
                    format!("contract clause cannot call side-effecting function '{}'", name),
                    Some(span.line),
                    Some(span.col),
                    Some("Use only pure math, comparisons, parameters, and state reads in requires/ensures".to_string()),
                ));
            }
            for a in args {
                check_pure_expr(&a.value, span)?;
            }
        }
        Expr::Binary { left, right, .. } => {
            check_pure_expr(left, span)?;
            check_pure_expr(right, span)?;
        }
        Expr::Unary { expr, .. } => check_pure_expr(expr, span)?,
        Expr::Field { object, .. } => check_pure_expr(object, span)?,
        Expr::MethodCall { object, method, args, .. } => {
            if matches!(method.as_str(), "push" | "set" | "remove_swap" | "clear") {
                return Err(Diagnostic::error(
                    "E_IMPURE_CONTRACT",
                    format!("contract clause cannot call mutating method '.{}()'", method),
                    Some(span.line),
                    Some(span.col),
                    Some("Only read-only methods (.len(), .get()) are allowed in contracts".to_string()),
                ));
            }
            check_pure_expr(object, span)?;
            for a in args {
                check_pure_expr(&a.value, span)?;
            }
        }
        Expr::Vec3(x, y, z, _) => {
            check_pure_expr(x, span)?;
            check_pure_expr(y, span)?;
            check_pure_expr(z, span)?;
        }
        Expr::IfExpr { cond, then_expr, else_expr, .. } => {
            check_pure_expr(cond, span)?;
            check_pure_expr(then_expr, span)?;
            check_pure_expr(else_expr, span)?;
        }
        _ => {}
    }
    Ok(())
}

fn check_initial_spatial_layout(checked: &mut CheckedProgram) {
    let mut boxes: Vec<(String, bool, bool, Aabb)> = Vec::new();
    for ent in &checked.entities {
        let Some(prefab) = checked.prefabs.iter().find(|p| p.id == ent.prefab_id) else {
            continue;
        };
        if matches!(prefab.body, BodyKind::Decorative) {
            continue;
        }
        let Some(part_bb) = checked.part_aabbs.get(&prefab.part_name) else {
            continue;
        };
        let world_bb = part_bb.translated(ent.position.to_array());
        let is_dynamic = matches!(prefab.body, BodyKind::Dynamic { .. });
        boxes.push((ent.name.clone(), is_dynamic, prefab.trigger, world_bb));
    }
    for i in 0..boxes.len() {
        for j in (i + 1)..boxes.len() {
            let (ref na, dyn_a, trig_a, ref bba) = boxes[i];
            let (ref nb, dyn_b, trig_b, ref bbb) = boxes[j];
            if trig_a || trig_b {
                continue;
            }
            // Check near-touch gap between static pieces (like Bob's gap warning)
            if !dyn_a && !dyn_b {
                let gap = bba.gap_to(bbb);
                if gap > 1e-4 && gap < 0.02 {
                    checked.spatial_warnings.push(format!(
                        "static entities '{}' and '{}' almost touch (gap {:.4}m); align coordinates if they should connect",
                        na, nb, gap
                    ));
                }
            }
        }
    }
}

fn eval_world(w: &WorldDecl, out: &mut WorldConfig, errors: &mut Vec<Diagnostic>) {
    for (k, v, span) in &w.props {
        match k.as_str() {
            "title" => {
                if let PropValue::Expr(Expr::Str(s, _)) = v {
                    out.title = s.clone();
                }
            }
            "gravity" => {
                if let PropValue::Expr(e) = v {
                    match eval_const_vec3(e) {
                        Ok(g) => out.gravity = g,
                        Err(d) => errors.push(d),
                    }
                }
            }
            "tick_hz" => {
                if let PropValue::Expr(Expr::Int(hz, _)) = v {
                    if matches!(hz, 30 | 60 | 120) {
                        out.tick_hz = *hz as u32;
                    } else {
                        errors.push(Diagnostic::error(
                            "E_WORLD_TICK_HZ",
                            format!("tick_hz must be 30, 60, or 120 (found {})", hz),
                            Some(span.line),
                            Some(span.col),
                            Some("Set `tick_hz: 60`".to_string()),
                        ));
                    }
                }
            }
            "bounds" => {
                if let PropValue::RangeList(r) = v {
                    if r.len() == 3 {
                        out.bounds = [r[0], r[1], r[2]];
                    }
                }
            }
            "sky" => {
                if let PropValue::Expr(Expr::Str(s, _)) = v {
                    out.sky = s.clone();
                }
            }
            "seed" => {
                if let PropValue::Expr(Expr::Int(s, _)) = v {
                    out.seed = (*s).max(0) as u64;
                }
            }
            "fuel_per_tick" => {
                if let PropValue::Expr(Expr::Int(f, _)) = v {
                    out.fuel_per_tick = (*f).max(1_000) as u64;
                }
            }
            other => {
                errors.push(Diagnostic::error(
                    "E_WORLD_PROP",
                    format!("unknown world property '{}'", other),
                    Some(span.line),
                    Some(span.col),
                    Some("Valid world properties: title, gravity, tick_hz, bounds, sky, seed, fuel_per_tick".to_string()),
                ));
            }
        }
    }
}

fn eval_pipe_stages(
    stages: &[PipeCall],
    existing_parts: &HashMap<String, GeomMesh>,
) -> Result<GeomMesh, Diagnostic> {
    if stages.is_empty() {
        return Err(Diagnostic::error("E_EMPTY_PART", "part has no geometry expression", None, None, None));
    }
    let mut mesh = eval_primitive(&stages[0], existing_parts)?;
    for stage in &stages[1..] {
        apply_pipe_op(&mut mesh, stage, existing_parts)?;
    }
    Ok(mesh)
}

fn eval_primitive(
    call: &PipeCall,
    existing_parts: &HashMap<String, GeomMesh>,
) -> Result<GeomMesh, Diagnostic> {
    match call.name.as_str() {
        "box" => {
            let w = arg_f32(&call.args, 0, None, call.span)?;
            let h = arg_f32(&call.args, 1, None, call.span)?;
            let d = arg_f32(&call.args, 2, None, call.span)?;
            Ok(GeomMesh::make_box(w, h, d))
        }
        "cyl" => {
            let r = arg_f32(&call.args, 0, None, call.span)?;
            let h = arg_f32(&call.args, 1, None, call.span)?;
            let segs = opt_arg_f32(&call.args, 2, Some("segs")).unwrap_or(24.0) as u32;
            Ok(GeomMesh::make_cylinder(r, h, segs))
        }
        "sphere" => {
            let r = arg_f32(&call.args, 0, None, call.span)?;
            let segs = opt_arg_f32(&call.args, 1, Some("segs")).unwrap_or(24.0) as u32;
            Ok(GeomMesh::make_sphere(r, segs))
        }
        "cone" => {
            let r = arg_f32(&call.args, 0, None, call.span)?;
            let h = arg_f32(&call.args, 1, None, call.span)?;
            let segs = opt_arg_f32(&call.args, 2, Some("segs")).unwrap_or(24.0) as u32;
            Ok(GeomMesh::make_cone(r, h, segs))
        }
        "plane" => {
            let w = arg_f32(&call.args, 0, None, call.span)?;
            let d = arg_f32(&call.args, 1, None, call.span)?;
            Ok(GeomMesh::make_plane(w, d))
        }
        "torus" => {
            let major_r = arg_f32(&call.args, 0, Some("major"), call.span)?;
            let minor_r = arg_f32(&call.args, 1, Some("minor"), call.span)?;
            let segs = opt_arg_f32(&call.args, 2, Some("segs")).unwrap_or(24.0) as u32;
            let tube_segs = opt_arg_f32(&call.args, 3, Some("tube_segs")).unwrap_or(14.0) as u32;
            Ok(GeomMesh::make_torus(major_r, minor_r, segs, tube_segs))
        }
        "extrude" => {
            let pts_arg = call.args.first().ok_or_else(|| {
                Diagnostic::error("E_GEOM_ARG", "extrude([(x,z), ...], height) requires a 2D point list", Some(call.span.line), Some(call.span.col), None)
            })?;
            let pts = eval_const_vec2_list(&pts_arg.value)?;
            let h = arg_f32(&call.args, 1, Some("height"), call.span)?;
            Ok(GeomMesh::make_extrude(&pts, h))
        }
        "revolve" => {
            let pts_arg = call.args.first().ok_or_else(|| {
                Diagnostic::error("E_GEOM_ARG", "revolve([(r,y), ...], segs=24) requires a 2D profile list", Some(call.span.line), Some(call.span.col), None)
            })?;
            let pts = eval_const_vec2_list(&pts_arg.value)?;
            let segs = opt_arg_f32(&call.args, 1, Some("segs")).unwrap_or(24.0) as u32;
            Ok(GeomMesh::make_revolve(&pts, segs))
        }
        "tube" => {
            let pts_arg = call.args.first().ok_or_else(|| {
                Diagnostic::error("E_GEOM_ARG", "tube([(x,y,z), ...], radius, segs=12) requires a 3D point list", Some(call.span.line), Some(call.span.col), None)
            })?;
            let pts = eval_const_vec3_list(&pts_arg.value)?;
            let radius = arg_f32(&call.args, 1, Some("radius"), call.span)?;
            let segs = opt_arg_f32(&call.args, 2, Some("segs")).unwrap_or(12.0) as u32;
            Ok(GeomMesh::make_tube(&pts, radius, segs))
        }
        other => {
            if let Some(m) = existing_parts.get(other) {
                Ok(m.clone())
            } else {
                Err(Diagnostic::error(
                    "E_UNKNOWN_PRIM",
                    format!("unknown geometry primitive '{}'", other),
                    Some(call.span.line),
                    Some(call.span.col),
                    Some("Valid primitives: box, cyl, sphere, cone, plane, torus, extrude, revolve, tube".to_string()),
                ))
            }
        }
    }
}

fn eval_mesh_expr(
    expr: &Expr,
    existing_parts: &HashMap<String, GeomMesh>,
) -> Result<GeomMesh, Diagnostic> {
    match expr {
        Expr::Pipe { stages, .. } => eval_pipe_stages(stages, existing_parts),
        Expr::Call { name, args, span } => eval_primitive(
            &PipeCall {
                name: name.clone(),
                args: args.clone(),
                span: *span,
            },
            existing_parts,
        ),
        Expr::Ident(name, span) => existing_parts.get(name).cloned().ok_or_else(|| {
            Diagnostic::error(
                "E_UNKNOWN_PART",
                format!("unknown part '{}'", name),
                Some(span.line),
                Some(span.col),
                None,
            )
        }),
        other => Err(Diagnostic::error(
            "E_BAD_GEOM_ARG",
            "expected a geometry expression (box/cyl/sphere/cone/torus/extrude/revolve/tube/part)",
            Some(other.span().line),
            Some(other.span().col),
            None,
        )),
    }
}

fn apply_pipe_op(
    mesh: &mut GeomMesh,
    op: &PipeCall,
    existing_parts: &HashMap<String, GeomMesh>,
) -> Result<(), Diagnostic> {
    match op.name.as_str() {
        "at" => {
            let x = arg_f32(&op.args, 0, None, op.span)?;
            let y = arg_f32(&op.args, 1, None, op.span)?;
            let z = arg_f32(&op.args, 2, None, op.span)?;
            mesh.translate(x, y, z);
        }
        "rot" => {
            let rx = arg_f32(&op.args, 0, None, op.span)?;
            let ry = arg_f32(&op.args, 1, None, op.span)?;
            let rz = arg_f32(&op.args, 2, None, op.span)?;
            mesh.rotate_deg(rx, ry, rz);
        }
        "scale" => {
            let sx = arg_f32(&op.args, 0, None, op.span)?;
            let sy = opt_arg_f32(&op.args, 1, None).unwrap_or(sx);
            let sz = opt_arg_f32(&op.args, 2, None).unwrap_or(sx);
            mesh.scale(sx, sy, sz);
        }
        "bevel" => {
            let mode = match op.args.first().map(|a| &a.value) {
                Some(Expr::Ident(s, _)) => s.as_str(),
                _ => "all",
            };
            let r = arg_f32(&op.args, 1, Some("r"), op.span).unwrap_or(0.05);
            let segs = opt_arg_f32(&op.args, 2, Some("segs")).unwrap_or(4.0) as u32;
            mesh.bevel(mode, r, segs);
        }
        "add" | "join" => {
            let first = op.args.first().ok_or_else(|| {
                Diagnostic::error("E_PIPE_ARG", format!("{}() requires a part argument", op.name), Some(op.span.line), Some(op.span.col), None)
            })?;
            let other = eval_mesh_expr(&first.value, existing_parts)?;
            mesh.merge_with(&other, &op.name);
        }
        "cut" => {
            let first = op.args.first().ok_or_else(|| {
                Diagnostic::error("E_PIPE_ARG", "cut() requires a tool part argument", Some(op.span.line), Some(op.span.col), None)
            })?;
            let tool = eval_mesh_expr(&first.value, existing_parts)?;
            mesh.csg_subtract(&tool);
        }
        "intersect" => {
            let first = op.args.first().ok_or_else(|| {
                Diagnostic::error("E_PIPE_ARG", "intersect() requires a tool part argument", Some(op.span.line), Some(op.span.col), None)
            })?;
            let tool = eval_mesh_expr(&first.value, existing_parts)?;
            mesh.csg_intersect(&tool);
        }
        "mirror" => {
            let axis = match op.args.first().map(|a| &a.value) {
                Some(Expr::Ident(s, _)) => s.as_str(),
                _ => "x",
            };
            mesh.mirror(axis);
        }
        "array" => {
            let n = arg_f32(&op.args, 0, None, op.span)? as u32;
            let step = op
                .args
                .iter()
                .find(|a| a.name.as_deref() == Some("step"))
                .map(|a| eval_const_vec3(&a.value))
                .transpose()?
                .unwrap_or(Vec3::new(1.0, 0.0, 0.0));
            mesh.array(n, step.to_array());
        }
        "mat" => {
            let mut mat = if mesh.has_explicit_mat {
                mesh.material.clone()
            } else {
                Material::default()
            };
            if let Some(first) = op.args.first() {
                if first.name.is_none() {
                    if let Expr::Str(hex, sp) = &first.value {
                        mat.color = parse_hex_color(hex).map_err(|msg| {
                            Diagnostic::error("E_BAD_COLOR", msg, Some(sp.line), Some(sp.col), Some("Use hex format \"#rrggbb\"".to_string()))
                        })?;
                    } else if let Ok(v) = eval_const_vec3(&first.value) {
                        mat.color = v.to_array();
                    }
                }
            }
            if let Some(v) = opt_arg_f32(&op.args, 99, Some("metallic")) {
                mat.metallic = v;
            }
            if let Some(v) = opt_arg_f32(&op.args, 99, Some("roughness")) {
                mat.roughness = v;
            }
            if let Some(v) = opt_arg_f32(&op.args, 99, Some("emissive")) {
                mat.emissive = v;
            }
            if let Some(v) = opt_arg_f32(&op.args, 99, Some("opacity")) {
                mat.opacity = v;
            }
            if let Some(p_arg) = op.args.iter().find(|a| a.name.as_deref() == Some("pattern")) {
                let name = match &p_arg.value {
                    Expr::Str(s, _) | Expr::Ident(s, _) => s.as_str(),
                    _ => "",
                };
                mat.pattern = SurfacePattern::parse(name).ok_or_else(|| {
                    Diagnostic::error(
                        "E_BAD_PATTERN",
                        format!("unknown surface pattern '{}'", name),
                        Some(p_arg.span.line),
                        Some(p_arg.span.col),
                        Some("Valid patterns: solid, asphalt, grid, windows, metal, carbon, checker, concrete, hex".to_string()),
                    )
                })?;
            }
            if let Some(v) = opt_arg_f32(&op.args, 99, Some("scale")) {
                mat.pattern_scale = v.max(0.05);
            }
            mesh.apply_material(mat);
        }
        other => {
            return Err(Diagnostic::error(
                "E_UNKNOWN_PIPE_OP",
                format!("unknown pipe operation '{}'", other),
                Some(op.span.line),
                Some(op.span.col),
                Some("Valid ops: at, rot, scale, bevel, add, cut, intersect, join, mirror, array, mat".to_string()),
            ));
        }
    }
    Ok(())
}

fn eval_prefab(
    id: u32,
    pf: &PrefabDecl,
    checked: &mut CheckedProgram,
) -> Result<PrefabConfig, Diagnostic> {
    let mut part_name = String::new();
    let mut body = BodyKind::Static;
    let mut collider = ColliderKind::Auto;
    let mut trigger = false;
    let mut friction = 0.7;
    let mut restitution = 0.1;
    let mut linear_damping = 0.05;
    let mut angular_damping = 0.1;
    let mut tags = Vec::new();

    for (k, v, span) in &pf.props {
        match k.as_str() {
            "mesh" => {
                if let PropValue::Expr(Expr::Ident(n, _)) = v {
                    if !checked.parts.contains_key(n) {
                        return Err(Diagnostic::error(
                            "E_UNKNOWN_PART",
                            format!("prefab '{}' references unknown part '{}'", pf.name, n),
                            Some(span.line),
                            Some(span.col),
                            Some(format!("Define `part {} = ...` before prefab '{}'", n, pf.name)),
                        ));
                    }
                    part_name = n.clone();
                }
            }
            "body" => match v {
                PropValue::Expr(Expr::Ident(s, _)) if s == "static" => body = BodyKind::Static,
                PropValue::Expr(Expr::Ident(s, _)) if s == "kinematic" => body = BodyKind::Kinematic,
                PropValue::Expr(Expr::Ident(s, _)) if s == "decorative" => body = BodyKind::Decorative,
                PropValue::Call { name, args } if name == "dynamic" => {
                    let mass = opt_arg_f32(args, 0, Some("mass")).unwrap_or(10.0);
                    if mass <= 0.0 {
                        return Err(Diagnostic::error(
                            "E_BAD_MASS",
                            format!("dynamic prefab '{}' must have mass > 0", pf.name),
                            Some(span.line),
                            Some(span.col),
                            None,
                        ));
                    }
                    body = BodyKind::Dynamic { mass };
                }
                _ => {
                    return Err(Diagnostic::error(
                        "E_BAD_BODY",
                        "body must be `static`, `kinematic`, `decorative`, or `dynamic(mass=...)`",
                        Some(span.line),
                        Some(span.col),
                        None,
                    ));
                }
            },
            "collider" => {
                if let PropValue::Expr(Expr::Ident(s, _)) = v {
                    collider = match s.as_str() {
                        "auto" => ColliderKind::Auto,
                        "box" => ColliderKind::Box,
                        "sphere" => ColliderKind::Sphere,
                        "capsule" => ColliderKind::Capsule,
                        "convex" => ColliderKind::Convex,
                        "trimesh" => ColliderKind::Trimesh,
                        other => {
                            return Err(Diagnostic::error(
                                "E_BAD_COLLIDER",
                                format!("unknown collider '{}'", other),
                                Some(span.line),
                                Some(span.col),
                                Some("Valid colliders: auto, box, sphere, capsule, convex, trimesh".to_string()),
                            ));
                        }
                    };
                }
            }
            "trigger" => {
                if let PropValue::Expr(Expr::Bool(b, _)) = v {
                    trigger = *b;
                }
            }
            "friction" => {
                if let PropValue::Expr(e) = v {
                    friction = eval_const_f32(e)?;
                }
            }
            "restitution" => {
                if let PropValue::Expr(e) = v {
                    restitution = eval_const_f32(e)?;
                }
            }
            "linear_damping" => {
                if let PropValue::Expr(e) = v {
                    linear_damping = eval_const_f32(e)?;
                }
            }
            "angular_damping" => {
                if let PropValue::Expr(e) = v {
                    angular_damping = eval_const_f32(e)?;
                }
            }
            "tags" => {
                if let PropValue::StringList(list) = v {
                    for t in list {
                        checked.intern_string(t);
                    }
                    tags = list.clone();
                }
            }
            "fields" => {
                // Parsed & accepted in v0.1
            }
            other => {
                return Err(Diagnostic::error(
                    "E_PREFAB_PROP",
                    format!("unknown prefab property '{}'", other),
                    Some(span.line),
                    Some(span.col),
                    None,
                ));
            }
        }
    }

    if part_name.is_empty() {
        return Err(Diagnostic::error(
            "E_PREFAB_NO_MESH",
            format!("prefab '{}' is missing required `mesh:` property", pf.name),
            Some(pf.span.line),
            Some(pf.span.col),
            None,
        ));
    }

    Ok(PrefabConfig {
        id,
        name: pf.name.clone(),
        part_name,
        body,
        collider,
        trigger,
        friction,
        restitution,
        linear_damping,
        angular_damping,
        tags,
    })
}

fn eval_player(
    entity_id: u32,
    pl: &PlayerDecl,
    entity_ids: &HashMap<String, u32>,
    parts: &HashMap<String, GeomMesh>,
) -> Result<PlayerConfig, Diagnostic> {
    let mut mode = PlayerMode::Fps;
    let mut spawn = Vec3::new(0.0, 1.1, 0.0);
    let mut speed = 7.0;
    let mut jump = 6.5;
    let mut height = 1.8;
    let mut radius = 0.35;
    let mut mesh_part: Option<String> = None;

    for (k, v, span) in &pl.props {
        match k.as_str() {
            "mode" => match v {
                PropValue::Expr(Expr::Ident(s, _)) if s == "fps" => mode = PlayerMode::Fps,
                PropValue::Expr(Expr::Ident(s, _)) if s == "tps" => mode = PlayerMode::Tps,
                PropValue::Call { name, args } if name == "vehicle" => {
                    let target_name = args
                        .iter()
                        .find(|a| a.name.as_deref() == Some("target") || a.name.is_none())
                        .and_then(|a| match &a.value {
                            Expr::Ident(n, _) => Some(n.clone()),
                            _ => None,
                        })
                        .ok_or_else(|| {
                            Diagnostic::error("E_PLAYER_VEHICLE", "vehicle() requires target=<entity>", Some(span.line), Some(span.col), None)
                        })?;
                    let Some(&tid) = entity_ids.get(&target_name) else {
                        return Err(Diagnostic::error(
                            "E_UNKNOWN_ENTITY",
                            format!("player vehicle target '{}' does not exist", target_name),
                            Some(span.line),
                            Some(span.col),
                            None,
                        ));
                    };
                    mode = PlayerMode::Vehicle { target_entity_id: tid };
                }
                _ => {
                    return Err(Diagnostic::error("E_PLAYER_MODE", "mode must be fps, tps, or vehicle(target=...)", Some(span.line), Some(span.col), None));
                }
            },
            "mesh" => {
                if let PropValue::Expr(Expr::Ident(n, _)) = v {
                    if !parts.contains_key(n) {
                        return Err(Diagnostic::error(
                            "E_UNKNOWN_PART",
                            format!("player '{}' references unknown part '{}'", pl.name, n),
                            Some(span.line),
                            Some(span.col),
                            Some(format!("Define `part {} = ...` before player '{}'", n, pl.name)),
                        ));
                    }
                    mesh_part = Some(n.clone());
                }
            }
            "spawn" => {
                if let PropValue::Expr(e) = v {
                    spawn = eval_const_vec3(e)?;
                }
            }
            "speed" => {
                if let PropValue::Expr(e) = v {
                    speed = eval_const_f32(e)?;
                }
            }
            "jump" => {
                if let PropValue::Expr(e) = v {
                    jump = eval_const_f32(e)?;
                }
            }
            "height" => {
                if let PropValue::Expr(e) = v {
                    height = eval_const_f32(e)?;
                }
            }
            "radius" => {
                if let PropValue::Expr(e) = v {
                    radius = eval_const_f32(e)?;
                }
            }
            _ => {}
        }
    }

    let bound_id = match mode {
        PlayerMode::Vehicle { target_entity_id } => target_entity_id,
        _ => entity_id,
    };

    Ok(PlayerConfig {
        entity_id: bound_id,
        name: pl.name.clone(),
        mode,
        spawn,
        speed,
        jump,
        height,
        radius,
        mesh_part,
    })
}

fn eval_joint(
    id: u32,
    j: &JointDecl,
    entity_ids: &HashMap<String, u32>,
) -> Result<WheelJointConfig, Diagnostic> {
    let mut chassis_id = 0u32;
    let mut wheel_id = 0u32;
    let mut anchor = Vec3::ZERO;
    let mut axis = Vec3::new(1.0, 0.0, 0.0);
    let mut suspension_rest = 0.3;
    let mut stiffness = 25000.0;
    let mut damping = 3000.0;
    let mut steerable = false;
    let mut driven = false;

    for (k, v, span) in &j.props {
        match k.as_str() {
            "chassis" => {
                if let PropValue::Expr(Expr::Ident(n, _)) = v {
                    chassis_id = *entity_ids.get(n).ok_or_else(|| {
                        Diagnostic::error("E_UNKNOWN_ENTITY", format!("joint '{}' references unknown chassis '{}'", j.name, n), Some(span.line), Some(span.col), None)
                    })?;
                }
            }
            "wheel" => {
                if let PropValue::Expr(Expr::Ident(n, _)) = v {
                    wheel_id = *entity_ids.get(n).ok_or_else(|| {
                        Diagnostic::error("E_UNKNOWN_ENTITY", format!("joint '{}' references unknown wheel '{}'", j.name, n), Some(span.line), Some(span.col), None)
                    })?;
                }
            }
            "anchor" => {
                if let PropValue::Expr(e) = v {
                    anchor = eval_const_vec3(e)?;
                }
            }
            "axis" => {
                if let PropValue::Expr(e) = v {
                    axis = eval_const_vec3(e)?;
                }
            }
            "suspension_rest" => {
                if let PropValue::Expr(e) = v {
                    suspension_rest = eval_const_f32(e)?;
                }
            }
            "stiffness" => {
                if let PropValue::Expr(e) = v {
                    stiffness = eval_const_f32(e)?;
                }
            }
            "damping" => {
                if let PropValue::Expr(e) = v {
                    damping = eval_const_f32(e)?;
                }
            }
            "steerable" => {
                if let PropValue::Expr(Expr::Bool(b, _)) = v {
                    steerable = *b;
                }
            }
            "driven" => {
                if let PropValue::Expr(Expr::Bool(b, _)) = v {
                    driven = *b;
                }
            }
            _ => {}
        }
    }

    Ok(WheelJointConfig {
        id,
        name: j.name.clone(),
        chassis_entity_id: chassis_id,
        wheel_entity_id: wheel_id,
        anchor,
        axis,
        suspension_rest,
        stiffness,
        damping,
        steerable,
        driven,
    })
}

fn eval_camera(c: &CameraDecl) -> Result<CameraConfig, Diagnostic> {
    let mut at = Vec3::new(10.0, 10.0, 10.0);
    let mut look = Vec3::ZERO;
    let mut fov = 55.0;
    for (k, v, _) in &c.props {
        match k.as_str() {
            "at" => {
                if let PropValue::Expr(e) = v {
                    at = eval_const_vec3(e)?;
                }
            }
            "look" => {
                if let PropValue::Expr(e) = v {
                    look = eval_const_vec3(e)?;
                }
            }
            "fov" => {
                if let PropValue::Expr(e) = v {
                    fov = eval_const_f32(e)?;
                }
            }
            _ => {}
        }
    }
    Ok(CameraConfig {
        name: c.name.clone(),
        at,
        look,
        fov,
    })
}

fn eval_light(l: &LightDecl) -> Result<LightConfig, Diagnostic> {
    let mut at = Vec3::new(0.0, 5.0, 0.0);
    let mut color = [1.0f32, 1.0, 1.0];
    let mut intensity = 12.0f32;
    let mut radius = 24.0f32;
    for (k, v, span) in &l.props {
        match k.as_str() {
            "at" => {
                if let PropValue::Expr(e) = v {
                    at = eval_const_vec3(e)?;
                }
            }
            "color" => {
                if let PropValue::Expr(Expr::Str(hex, sp)) = v {
                    color = parse_hex_color(hex).map_err(|msg| {
                        Diagnostic::error("E_BAD_COLOR", msg, Some(sp.line), Some(sp.col), None)
                    })?;
                } else if let PropValue::Expr(e) = v {
                    color = eval_const_vec3(e)?.to_array();
                }
            }
            "intensity" => {
                if let PropValue::Expr(e) = v {
                    intensity = eval_const_f32(e)?.max(0.0);
                }
            }
            "radius" | "range" => {
                if let PropValue::Expr(e) = v {
                    radius = eval_const_f32(e)?.max(0.5);
                }
            }
            other => {
                return Err(Diagnostic::error(
                    "E_LIGHT_PROP",
                    format!("unknown light property '{}'", other),
                    Some(span.line),
                    Some(span.col),
                    Some("Valid light properties: at, color, intensity, radius".to_string()),
                ));
            }
        }
    }
    Ok(LightConfig {
        name: l.name.clone(),
        at,
        color,
        intensity,
        radius,
    })
}

fn eval_const_vec2_list(expr: &Expr) -> Result<Vec<[f32; 2]>, Diagnostic> {
    let Expr::List(items, span) = expr else {
        let sp = expr.span();
        return Err(Diagnostic::error(
            "E_BAD_POINT_LIST",
            "expected list of 2D points `[(x0, y0), (x1, y1), ...]`",
            Some(sp.line),
            Some(sp.col),
            None,
        ));
    };
    if items.len() < 2 {
        return Err(Diagnostic::error(
            "E_BAD_POINT_LIST",
            "point list must contain at least 2 points",
            Some(span.line),
            Some(span.col),
            None,
        ));
    }
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        match it {
            Expr::Vec2(x, y, _) => {
                out.push([eval_const_f32(x)?, eval_const_f32(y)?]);
            }
            other => {
                let sp = other.span();
                return Err(Diagnostic::error(
                    "E_BAD_POINT_LIST",
                    "expected 2D tuple `(x, y)` in point list",
                    Some(sp.line),
                    Some(sp.col),
                    None,
                ));
            }
        }
    }
    Ok(out)
}

fn eval_const_vec3_list(expr: &Expr) -> Result<Vec<[f32; 3]>, Diagnostic> {
    let Expr::List(items, span) = expr else {
        let sp = expr.span();
        return Err(Diagnostic::error(
            "E_BAD_POINT_LIST",
            "expected list of 3D points `[(x0, y0, z0), ...]`",
            Some(sp.line),
            Some(sp.col),
            None,
        ));
    };
    if items.len() < 2 {
        return Err(Diagnostic::error(
            "E_BAD_POINT_LIST",
            "3D path must contain at least 2 points",
            Some(span.line),
            Some(span.col),
            None,
        ));
    }
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        out.push(eval_const_vec3(it)?.to_array());
    }
    Ok(out)
}

fn eval_state_default(
    expr: &Expr,
    ty: StateSlotType,
    checked: &mut CheckedProgram,
) -> Result<StateDefault, Diagnostic> {
    match ty {
        StateSlotType::I32 => Ok(StateDefault::I32(eval_const_i32(expr)?)),
        StateSlotType::F32 => Ok(StateDefault::F32(eval_const_f32(expr)?)),
        StateSlotType::Bool => match expr {
            Expr::Bool(b, _) => Ok(StateDefault::Bool(*b)),
            _ => Err(Diagnostic::error("E_TYPE_MISMATCH", "expected bool literal", Some(expr.span().line), Some(expr.span().col), None)),
        },
        StateSlotType::Str => match expr {
            Expr::Str(s, _) => Ok(StateDefault::Str(checked.intern_string(s))),
            _ => Err(Diagnostic::error("E_TYPE_MISMATCH", "expected string literal", Some(expr.span().line), Some(expr.span().col), None)),
        },
        StateSlotType::Vec3 => Ok(StateDefault::Vec3(eval_const_vec3(expr)?.to_array())),
        StateSlotType::Entity => match expr {
            Expr::Ident(n, sp) => {
                let id = *checked.entity_ids.get(n).ok_or_else(|| {
                    Diagnostic::error("E_UNKNOWN_ENTITY", format!("unknown entity '{}'", n), Some(sp.line), Some(sp.col), None)
                })?;
                Ok(StateDefault::Entity(id))
            }
            _ => Err(Diagnostic::error("E_TYPE_MISMATCH", "expected entity identifier", Some(expr.span().line), Some(expr.span().col), None)),
        },
        StateSlotType::List(_, _) => match expr {
            Expr::EmptyList(_) => Ok(StateDefault::EmptyList),
            _ => Err(Diagnostic::error(
                "E_TYPE_MISMATCH",
                "list<T, N> state field must be initialized with `[]`",
                Some(expr.span().line),
                Some(expr.span().col),
                Some("Example: `hazards: list<entity, 16> = []`".to_string()),
            )),
        },
    }
}

fn eval_scenario(sc: &ScenarioDecl, checked: &mut CheckedProgram) -> Result<ScenarioConfig, Diagnostic> {
    let mut init_overrides = Vec::new();
    for (fname, fexpr, fspan) in &sc.init_overrides {
        let Some(&slot_idx) = checked.state_index.get(fname) else {
            return Err(Diagnostic::error(
                "E_UNKNOWN_STATE_FIELD",
                format!("scenario '{}' init references unknown state field '{}'", sc.name, fname),
                Some(fspan.line),
                Some(fspan.col),
                Some(format!("Declare `{}` inside `state {{ ... }}`", fname)),
            ));
        };
        let slot_ty = checked.state_slots[slot_idx].ty;
        let val = eval_state_default(fexpr, slot_ty, checked)?;
        init_overrides.push((slot_idx, val));
    }

    let mut inputs = Vec::new();
    for ti in &sc.inputs {
        let mut frame = InputFrame::default();
        for (fk, fv) in &ti.fields {
            match fk.as_str() {
                "move" => {
                    let v = eval_const_vec3(fv)?;
                    frame.move_x = v.x;
                    frame.move_y = v.y;
                    frame.move_z = v.z;
                }
                "jump" => if let Expr::Bool(b, _) = fv { frame.jump = *b; },
                "fire" => if let Expr::Bool(b, _) = fv { frame.fire = *b; },
                "use" => if let Expr::Bool(b, _) = fv { frame.use_btn = *b; },
                "alt" => if let Expr::Bool(b, _) = fv { frame.alt = *b; },
                _ => {}
            }
        }
        inputs.push(TimedInputConfig {
            start_tick: ti.start_tick,
            end_tick: ti.end_tick,
            frame,
        });
    }
    let expects = eval_expects(&sc.expects, checked)?;
    let captures = sc
        .captures
        .iter()
        .map(|c| CaptureConfig {
            tick: c.tick,
            camera: c.camera.clone(),
            filename: c.filename.clone(),
        })
        .collect();
    Ok(ScenarioConfig {
        name: sc.name.clone(),
        seed: sc.seed.unwrap_or(checked.world.seed),
        init_overrides,
        ticks: sc.ticks,
        inputs,
        expects,
        captures,
    })
}

fn eval_fuzz(fz: &FuzzDecl, checked: &mut CheckedProgram) -> Result<FuzzConfig, Diagnostic> {
    let expects = eval_expects(&fz.expects, checked)?;
    Ok(FuzzConfig {
        name: fz.name.clone(),
        runs: fz.runs,
        ticks: fz.ticks,
        actions: fz.actions.clone(),
        expects,
    })
}

fn eval_expects(clauses: &[ExpectClause], checked: &mut CheckedProgram) -> Result<Vec<ExpectKind>, Diagnostic> {
    let mut out = Vec::new();
    let empty_env = HashMap::new();
    for cl in clauses {
        match cl {
            ExpectClause::Within { ticks, cond, span } => {
                let ty = check_expr(cond, &empty_env, checked, &mut None)?;
                if ty != TypeExpr::Bool {
                    return Err(Diagnostic::error("E_EXPECT_TYPE", "expect `within` condition must be bool", Some(span.line), Some(span.col), None));
                }
                let expect_id = checked.expect_exprs.len() as i32;
                checked.expect_exprs.push((expect_id, cond.clone(), *span));
                out.push(ExpectKind::Within {
                    ticks: *ticks,
                    expect_id,
                    line: span.line,
                    label: format!("within {} (line {})", ticks, span.line),
                });
            }
            ExpectClause::Always { cond, span } => {
                let ty = check_expr(cond, &empty_env, checked, &mut None)?;
                if ty != TypeExpr::Bool {
                    return Err(Diagnostic::error("E_EXPECT_TYPE", "expect `always` condition must be bool", Some(span.line), Some(span.col), None));
                }
                let expect_id = checked.expect_exprs.len() as i32;
                checked.expect_exprs.push((expect_id, cond.clone(), *span));
                out.push(ExpectKind::Always {
                    expect_id,
                    line: span.line,
                    label: format!("always (line {})", span.line),
                });
            }
            ExpectClause::NoTunneling { entity, span } => {
                let &eid = checked.entity_ids.get(entity).ok_or_else(|| {
                    Diagnostic::error("E_UNKNOWN_ENTITY", format!("no_tunneling references unknown entity '{}'", entity), Some(span.line), Some(span.col), None)
                })?;
                out.push(ExpectKind::NoTunneling {
                    entity_id: eid,
                    entity_name: entity.clone(),
                    line: span.line,
                });
            }
            ExpectClause::AllInvariantsHold { span } => {
                out.push(ExpectKind::AllInvariantsHold { line: span.line });
            }
        }
    }
    Ok(out)
}

fn check_block(
    block: &Block,
    env: &mut HashMap<String, TypeExpr>,
    checked: &mut CheckedProgram,
    callees: &mut Option<&mut HashSet<String>>,
) -> Result<TypeExpr, Diagnostic> {
    let mut local_env = env.clone();
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let { name, ty, value, span } => {
                let val_ty = check_expr(value, &local_env, checked, callees)?;
                if let Some(expected) = ty {
                    if *expected != val_ty {
                        return Err(Diagnostic::error(
                            "E_TYPE_MISMATCH",
                            format!("variable '{}' declared as {:?} but initialized with {:?}", name, expected, val_ty),
                            Some(span.line),
                            Some(span.col),
                            None,
                        ));
                    }
                }
                local_env.insert(name.clone(), val_ty);
            }
            Stmt::Assign { target, value, span } => {
                let val_ty = check_expr(value, &local_env, checked, callees)?;
                match target {
                    AssignTarget::Var(v) => {
                        let Some(var_ty) = local_env.get(v) else {
                            return Err(Diagnostic::error("E_UNKNOWN_VAR", format!("unknown variable '{}'", v), Some(span.line), Some(span.col), None));
                        };
                        if *var_ty != val_ty {
                            return Err(Diagnostic::error("E_TYPE_MISMATCH", format!("cannot assign {:?} to variable '{}' of type {:?}", val_ty, v, var_ty), Some(span.line), Some(span.col), None));
                        }
                    }
                    AssignTarget::Field { object, field } => {
                        if object == "state" {
                            let Some(&idx) = checked.state_index.get(field) else {
                                return Err(Diagnostic::error("E_UNKNOWN_STATE_FIELD", format!("unknown state field '{}'", field), Some(span.line), Some(span.col), None));
                            };
                            let slot_ty = ast_type_of_slot(checked.state_slots[idx].ty);
                            if slot_ty != val_ty {
                                return Err(Diagnostic::error("E_TYPE_MISMATCH", format!("state.{} expects {:?}, got {:?}", field, slot_ty, val_ty), Some(span.line), Some(span.col), None));
                            }
                        } else {
                            return Err(Diagnostic::error("E_BAD_ASSIGN", format!("only `state.<field>` can be assigned, not `{}.{}`", object, field), Some(span.line), Some(span.col), None));
                        }
                    }
                }
            }
            Stmt::If { cond, then_block, else_block, span } => {
                let ct = check_expr(cond, &local_env, checked, callees)?;
                if ct != TypeExpr::Bool {
                    return Err(Diagnostic::error("E_IF_COND", format!("if condition must be bool, got {:?}", ct), Some(span.line), Some(span.col), None));
                }
                check_block(then_block, &mut local_env, checked, callees)?;
                if let Some(eb) = else_block {
                    check_block(eb, &mut local_env, checked, callees)?;
                }
            }
            Stmt::IfLet { name, value, then_block, else_block, span } => {
                let vt = check_expr(value, &local_env, checked, callees)?;
                let inner = match vt {
                    TypeExpr::Opt(inner) => *inner,
                    other => {
                        return Err(Diagnostic::error("E_IF_LET_TYPE", format!("`if let` requires opt<T>, got {:?}", other), Some(span.line), Some(span.col), None));
                    }
                };
                let mut inner_env = local_env.clone();
                inner_env.insert(name.clone(), inner);
                check_block(then_block, &mut inner_env, checked, callees)?;
                if let Some(eb) = else_block {
                    check_block(eb, &mut local_env, checked, callees)?;
                }
            }
            Stmt::ForRange { var, start, end, body, span } => {
                if end - start > 10_000 {
                    return Err(Diagnostic::error(
                        "E_LOOP_TOO_LARGE",
                        format!("loop bound {}..{} exceeds static limit (10000)", start, end),
                        Some(span.line),
                        Some(span.col),
                        None,
                    ));
                }
                let mut loop_env = local_env.clone();
                loop_env.insert(var.clone(), TypeExpr::I32);
                check_block(body, &mut loop_env, checked, callees)?;
            }
            Stmt::ForEach { var, list_field, body, span } => {
                let Some(&idx) = checked.state_index.get(list_field) else {
                    return Err(Diagnostic::error(
                        "E_UNKNOWN_STATE_FIELD",
                        format!("unknown state list field '{}'", list_field),
                        Some(span.line),
                        Some(span.col),
                        None,
                    ));
                };
                let elem_ty = match checked.state_slots[idx].ty {
                    StateSlotType::List(elem, _) => ast_type_of_list_elem(elem),
                    other => {
                        return Err(Diagnostic::error(
                            "E_NOT_A_LIST",
                            format!("`for {} in state.{}` requires a `list<T, N>` field, found {:?}", var, list_field, other),
                            Some(span.line),
                            Some(span.col),
                            None,
                        ));
                    }
                };
                let mut loop_env = local_env.clone();
                loop_env.insert(var.clone(), elem_ty);
                check_block(body, &mut loop_env, checked, callees)?;
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    check_expr(v, &local_env, checked, callees)?;
                }
            }
            Stmt::Break { .. } => {}
            Stmt::Expr { expr, .. } => {
                check_expr(expr, &local_env, checked, callees)?;
            }
        }
    }
    if let Some(tail) = &block.tail {
        check_expr(tail, &local_env, checked, callees)
    } else {
        Ok(TypeExpr::Unit)
    }
}

fn check_expr(
    expr: &Expr,
    env: &HashMap<String, TypeExpr>,
    checked: &mut CheckedProgram,
    callees: &mut Option<&mut HashSet<String>>,
) -> Result<TypeExpr, Diagnostic> {
    match expr {
        Expr::Int(_, _) => Ok(TypeExpr::I32),
        Expr::Float(_, _) => Ok(TypeExpr::F32),
        Expr::Bool(_, _) => Ok(TypeExpr::Bool),
        Expr::Str(s, _) => {
            checked.intern_string(s);
            Ok(TypeExpr::Str)
        }
        Expr::EmptyList(span) => Err(Diagnostic::error(
            "E_EMPTY_LIST_CONTEXT",
            "`[]` is only valid as a default initializer for `state` `list<T, N>` fields",
            Some(span.line),
            Some(span.col),
            None,
        )),
        Expr::Vec3(x, y, z, _) => {
            check_numeric(x, env, checked, callees)?;
            check_numeric(y, env, checked, callees)?;
            check_numeric(z, env, checked, callees)?;
            Ok(TypeExpr::Vec3)
        }
        Expr::Ident(name, span) => {
            if let Some(ty) = env.get(name) {
                return Ok(ty.clone());
            }
            if checked.entity_ids.contains_key(name)
                || checked.joint_ids.contains_key(name)
                || checked.prefab_ids.contains_key(name)
            {
                return Ok(TypeExpr::Entity);
            }
            if name == "state" {
                return Ok(TypeExpr::Unit);
            }
            Err(Diagnostic::error(
                "E_UNKNOWN_IDENT",
                format!("unknown identifier '{}'", name),
                Some(span.line),
                Some(span.col),
                None,
            ))
        }
        Expr::Unary { op, expr, span } => {
            let t = check_expr(expr, env, checked, callees)?;
            match (op, &t) {
                (UnaryOp::Neg, TypeExpr::I32 | TypeExpr::F32 | TypeExpr::Vec3) => Ok(t),
                (UnaryOp::Not, TypeExpr::Bool) => Ok(TypeExpr::Bool),
                _ => Err(Diagnostic::error("E_BAD_UNARY", format!("invalid unary {:?} on {:?}", op, t), Some(span.line), Some(span.col), None)),
            }
        }
        Expr::Binary { op, left, right, span } => {
            let lt = check_expr(left, env, checked, callees)?;
            let rt = check_expr(right, env, checked, callees)?;
            match op {
                BinOp::And | BinOp::Or => {
                    if lt == TypeExpr::Bool && rt == TypeExpr::Bool {
                        Ok(TypeExpr::Bool)
                    } else {
                        Err(Diagnostic::error("E_TYPE_MISMATCH", "logical ops require bool operands", Some(span.line), Some(span.col), None))
                    }
                }
                BinOp::Eq | BinOp::NotEq => {
                    if lt == rt {
                        Ok(TypeExpr::Bool)
                    } else {
                        Err(Diagnostic::error("E_TYPE_MISMATCH", format!("cannot compare {:?} and {:?}", lt, rt), Some(span.line), Some(span.col), None))
                    }
                }
                BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
                    if (lt == TypeExpr::I32 || lt == TypeExpr::F32) && lt == rt {
                        Ok(TypeExpr::Bool)
                    } else {
                        Err(Diagnostic::error("E_TYPE_MISMATCH", format!("ordered comparison requires matching numbers, got {:?} and {:?}", lt, rt), Some(span.line), Some(span.col), None))
                    }
                }
                BinOp::Add | BinOp::Sub => {
                    if lt == rt && matches!(lt, TypeExpr::I32 | TypeExpr::F32 | TypeExpr::Vec3) {
                        Ok(lt)
                    } else {
                        Err(Diagnostic::error("E_TYPE_MISMATCH", format!("cannot apply {:?} to {:?} and {:?}", op, lt, rt), Some(span.line), Some(span.col), None))
                    }
                }
                BinOp::Mul | BinOp::Div | BinOp::Rem => {
                    if lt == rt && matches!(lt, TypeExpr::I32 | TypeExpr::F32) {
                        Ok(lt)
                    } else if matches!(op, BinOp::Mul) && ((lt == TypeExpr::Vec3 && rt == TypeExpr::F32) || (lt == TypeExpr::F32 && rt == TypeExpr::Vec3)) {
                        Ok(TypeExpr::Vec3)
                    } else {
                        Err(Diagnostic::error("E_TYPE_MISMATCH", format!("cannot apply {:?} to {:?} and {:?}", op, lt, rt), Some(span.line), Some(span.col), None))
                    }
                }
            }
        }
        Expr::Field { object, field, span } => {
            if let Expr::Ident(obj_name, _) = object.as_ref() {
                if obj_name == "state" {
                    let Some(&idx) = checked.state_index.get(field) else {
                        return Err(Diagnostic::error("E_UNKNOWN_STATE_FIELD", format!("unknown state field '{}'", field), Some(span.line), Some(span.col), None));
                    };
                    return Ok(ast_type_of_slot(checked.state_slots[idx].ty));
                }
                if env.get(obj_name) == Some(&TypeExpr::Unit) {
                    // Input struct fields
                    return match field.as_str() {
                        "move" => Ok(TypeExpr::Vec3),
                        "look_yaw" | "look_pitch" => Ok(TypeExpr::F32),
                        "jump" | "fire" | "use" | "alt" => Ok(TypeExpr::Bool),
                        _ => Err(Diagnostic::error("E_UNKNOWN_INPUT_FIELD", format!("unknown input field '{}'", field), Some(span.line), Some(span.col), None)),
                    };
                }
            }
            let obj_ty = check_expr(object, env, checked, callees)?;
            if obj_ty == TypeExpr::Vec3 && matches!(field.as_str(), "x" | "y" | "z") {
                return Ok(TypeExpr::F32);
            }
            if obj_ty == TypeExpr::Hit {
                return match field.as_str() {
                    "entity" => Ok(TypeExpr::Entity),
                    "dist" => Ok(TypeExpr::F32),
                    "point" | "normal" => Ok(TypeExpr::Vec3),
                    _ => Err(Diagnostic::error("E_UNKNOWN_FIELD", format!("Hit has no field '{}'", field), Some(span.line), Some(span.col), Some("Valid Hit fields: entity, dist, point, normal".to_string()))),
                };
            }
            Err(Diagnostic::error(
                "E_UNKNOWN_FIELD",
                format!("type {:?} has no field '{}'", obj_ty, field),
                Some(span.line),
                Some(span.col),
                None,
            ))
        }
        Expr::MethodCall { object, method, args, span } => {
            let obj_ty = check_expr(object, env, checked, callees)?;
            let mut arg_tys = Vec::new();
            for a in args {
                arg_tys.push(check_expr(&a.value, env, checked, callees)?);
            }
            if obj_ty == TypeExpr::Vec3 {
                return match method.as_str() {
                    "len" => Ok(TypeExpr::F32),
                    "norm" => Ok(TypeExpr::Vec3),
                    "dot" | "dist" => Ok(TypeExpr::F32),
                    "cross" => Ok(TypeExpr::Vec3),
                    _ => Err(Diagnostic::error("E_UNKNOWN_METHOD", format!("vec3 has no method '{}'", method), Some(span.line), Some(span.col), None)),
                };
            }
            if let TypeExpr::List(inner, _) = obj_ty {
                return match method.as_str() {
                    "len" => Ok(TypeExpr::I32),
                    "clear" => Ok(TypeExpr::Unit),
                    "push" => {
                        if arg_tys.first() != Some(inner.as_ref()) {
                            return Err(Diagnostic::error("E_ARG_TYPE", format!("list.push() expects {:?}, got {:?}", inner, arg_tys.first()), Some(span.line), Some(span.col), None));
                        }
                        Ok(TypeExpr::Bool)
                    }
                    "get" => {
                        if arg_tys.first() != Some(&TypeExpr::I32) {
                            return Err(Diagnostic::error("E_ARG_TYPE", "list.get(idx) requires i32 index", Some(span.line), Some(span.col), None));
                        }
                        Ok(*inner)
                    }
                    "set" => {
                        if arg_tys.len() != 2 || arg_tys[0] != TypeExpr::I32 || arg_tys[1] != *inner {
                            return Err(Diagnostic::error("E_ARG_TYPE", format!("list.set(idx, val) expects (i32, {:?})", inner), Some(span.line), Some(span.col), None));
                        }
                        Ok(TypeExpr::Unit)
                    }
                    "remove_swap" => {
                        if arg_tys.first() != Some(&TypeExpr::I32) {
                            return Err(Diagnostic::error("E_ARG_TYPE", "list.remove_swap(idx) requires i32 index", Some(span.line), Some(span.col), None));
                        }
                        Ok(TypeExpr::Unit)
                    }
                    _ => Err(Diagnostic::error(
                        "E_UNKNOWN_METHOD",
                        format!("list has no method '{}'", method),
                        Some(span.line),
                        Some(span.col),
                        Some("Valid list methods: len(), push(v), get(i), set(i, v), remove_swap(i), clear()".to_string()),
                    )),
                };
            }
            Err(Diagnostic::error("E_UNKNOWN_METHOD", format!("type {:?} has no method '{}'", obj_ty, method), Some(span.line), Some(span.col), None))
        }
        Expr::Call { name, args, span } => {
            if matches!(name.as_str(), "load_group" | "unload_group") {
                let Some(arg0) = args.first() else {
                    return Err(Diagnostic::error(
                        "E_ARG_COUNT",
                        format!("{}() requires a group name argument", name),
                        Some(span.line),
                        Some(span.col),
                        None,
                    ));
                };
                match &arg0.value {
                    Expr::Ident(gname, gspan) => {
                        if !checked.group_ids.contains_key(gname) {
                            return Err(Diagnostic::error(
                                "E_UNKNOWN_GROUP",
                                format!("unknown group '{}'", gname),
                                Some(gspan.line),
                                Some(gspan.col),
                                Some(format!("Define `group {} {{ ... }}` at top level", gname)),
                            ));
                        }
                        return Ok(TypeExpr::Unit);
                    }
                    _ => {
                        return Err(Diagnostic::error(
                            "E_ARG_TYPE",
                            format!("{}() expects a group identifier", name),
                            Some(arg0.span.line),
                            Some(arg0.span.col),
                            None,
                        ));
                    }
                }
            }
            if name == "unload_groups" {
                if !args.is_empty() {
                    return Err(Diagnostic::error(
                        "E_ARG_COUNT",
                        "unload_groups() takes no arguments".to_string(),
                        Some(span.line),
                        Some(span.col),
                        None,
                    ));
                }
                return Ok(TypeExpr::Unit);
            }
            let mut arg_tys = Vec::new();
            for a in args {
                arg_tys.push(check_expr(&a.value, env, checked, callees)?);
            }
            // Builtins
            match name.as_str() {
                "pos" | "vel" | "rot" => Ok(TypeExpr::Vec3),
                "set_pos" | "set_rot" | "set_vel" | "apply_force" | "apply_impulse" | "set_gravity" | "set_wheel_drive" | "despawn" => Ok(TypeExpr::Unit),
                "spawn" => Ok(TypeExpr::Opt(Box::new(TypeExpr::Entity))),
                "raycast" => Ok(TypeExpr::Opt(Box::new(TypeExpr::Hit))),
                "has_tag" => Ok(TypeExpr::Bool),
                "f32" => {
                    if !matches!(arg_tys.first(), Some(TypeExpr::I32 | TypeExpr::F32)) {
                        return Err(Diagnostic::error("E_CAST_TYPE", "f32(x) expects i32 or f32", Some(span.line), Some(span.col), None));
                    }
                    Ok(TypeExpr::F32)
                }
                "i32" => {
                    if !matches!(arg_tys.first(), Some(TypeExpr::I32 | TypeExpr::F32)) {
                        return Err(Diagnostic::error("E_CAST_TYPE", "i32(x) expects f32 or i32", Some(span.line), Some(span.col), None));
                    }
                    Ok(TypeExpr::I32)
                }
                "sin" | "cos" | "atan2" | "sqrt" | "floor" | "ceil" | "dot" => Ok(TypeExpr::F32),
                "cross" | "norm" => Ok(TypeExpr::Vec3),
                "len" | "dist" | "abs" | "min" | "max" | "clamp" | "rand_f32" | "rand_range" => {
                    if arg_tys.first() == Some(&TypeExpr::I32) && matches!(name.as_str(), "abs" | "min" | "max" | "clamp") {
                        Ok(TypeExpr::I32)
                    } else {
                        Ok(TypeExpr::F32)
                    }
                }
                other => {
                    if let Some((params, ret)) = checked.fn_sigs.get(other).cloned() {
                        if let Some(set) = callees.as_mut() {
                            set.insert(other.to_string());
                        }
                        if params.len() != arg_tys.len() {
                            return Err(Diagnostic::error(
                                "E_ARG_COUNT",
                                format!("function '{}' expects {} args, got {}", other, params.len(), arg_tys.len()),
                                Some(span.line),
                                Some(span.col),
                                None,
                            ));
                        }
                        for (idx, (p, a)) in params.iter().zip(arg_tys.iter()).enumerate() {
                            if p != a {
                                return Err(Diagnostic::error(
                                    "E_ARG_TYPE",
                                    format!("argument {} of '{}' expects {:?}, got {:?}", idx + 1, other, p, a),
                                    Some(span.line),
                                    Some(span.col),
                                    None,
                                ));
                            }
                        }
                        Ok(ret)
                    } else {
                        Err(Diagnostic::error(
                            "E_UNKNOWN_FN",
                            format!("unknown function '{}'", other),
                            Some(span.line),
                            Some(span.col),
                            None,
                        ))
                    }
                }
            }
        }
        Expr::IfExpr { cond, then_expr, else_expr, span } => {
            let ct = check_expr(cond, env, checked, callees)?;
            if ct != TypeExpr::Bool {
                return Err(Diagnostic::error("E_IF_COND", "if expression condition must be bool", Some(span.line), Some(span.col), None));
            }
            let tt = check_expr(then_expr, env, checked, callees)?;
            let et = check_expr(else_expr, env, checked, callees)?;
            if tt != et {
                return Err(Diagnostic::error("E_IF_BRANCH_TYPE", format!("if branches must have same type, got {:?} and {:?}", tt, et), Some(span.line), Some(span.col), None));
            }
            Ok(tt)
        }
        Expr::Pipe { span, .. } => Err(Diagnostic::error(
            "E_PIPE_IN_LOGIC",
            "geometry pipe expressions are only allowed inside `part` declarations",
            Some(span.line),
            Some(span.col),
            None,
        )),
        Expr::List(_, span) | Expr::Vec2(_, _, span) => Err(Diagnostic::error(
            "E_GEOM_LITERAL_IN_LOGIC",
            "2D tuples and non-empty list literals are only supported in geometry expressions (extrude/revolve/tube)",
            Some(span.line),
            Some(span.col),
            Some("For runtime lists, declare `list<T, N> = []` in `state` and use `.push()`".to_string()),
        )),
    }
}

fn check_numeric(
    expr: &Expr,
    env: &HashMap<String, TypeExpr>,
    checked: &mut CheckedProgram,
    callees: &mut Option<&mut HashSet<String>>,
) -> Result<(), Diagnostic> {
    let t = check_expr(expr, env, checked, callees)?;
    if matches!(t, TypeExpr::F32 | TypeExpr::I32) {
        Ok(())
    } else {
        Err(Diagnostic::error("E_VEC3_COMP", format!("vec3 component must be numeric, got {:?}", t), Some(expr.span().line), Some(expr.span().col), None))
    }
}

pub fn ast_type_of_list_elem(elem: ListElemType) -> TypeExpr {
    match elem {
        ListElemType::I32 => TypeExpr::I32,
        ListElemType::F32 => TypeExpr::F32,
        ListElemType::Bool => TypeExpr::Bool,
        ListElemType::Str => TypeExpr::Str,
        ListElemType::Vec3 => TypeExpr::Vec3,
        ListElemType::Entity => TypeExpr::Entity,
    }
}

pub fn ast_type_of_slot(ty: StateSlotType) -> TypeExpr {
    match ty {
        StateSlotType::I32 => TypeExpr::I32,
        StateSlotType::F32 => TypeExpr::F32,
        StateSlotType::Bool => TypeExpr::Bool,
        StateSlotType::Str => TypeExpr::Str,
        StateSlotType::Vec3 => TypeExpr::Vec3,
        StateSlotType::Entity => TypeExpr::Entity,
        StateSlotType::List(elem, cap) => TypeExpr::List(Box::new(ast_type_of_list_elem(elem)), cap),
    }
}

fn eval_const_i32(expr: &Expr) -> Result<i32, Diagnostic> {
    match expr {
        Expr::Int(v, _) => Ok(*v),
        Expr::Unary { op: UnaryOp::Neg, expr, .. } => Ok(-eval_const_i32(expr)?),
        other => Err(Diagnostic::error("E_CONST_INT", "expected constant integer", Some(other.span().line), Some(other.span().col), None)),
    }
}

fn eval_const_f32(expr: &Expr) -> Result<f32, Diagnostic> {
    match expr {
        Expr::Float(v, _) => Ok(*v),
        Expr::Int(v, _) => Ok(*v as f32),
        Expr::Unary { op: UnaryOp::Neg, expr, .. } => Ok(-eval_const_f32(expr)?),
        other => Err(Diagnostic::error("E_CONST_FLOAT", "expected constant number", Some(other.span().line), Some(other.span().col), None)),
    }
}

fn eval_const_vec3(expr: &Expr) -> Result<Vec3, Diagnostic> {
    match expr {
        Expr::Vec3(x, y, z, _) => Ok(Vec3::new(eval_const_f32(x)?, eval_const_f32(y)?, eval_const_f32(z)?)),
        other => Err(Diagnostic::error("E_CONST_VEC3", "expected constant vec3 `(x, y, z)`", Some(other.span().line), Some(other.span().col), None)),
    }
}

fn arg_f32(args: &[CallArg], pos: usize, name: Option<&str>, span: Span) -> Result<f32, Diagnostic> {
    opt_arg_f32(args, pos, name).ok_or_else(|| {
        Diagnostic::error("E_MISSING_ARG", "missing required numeric argument", Some(span.line), Some(span.col), None)
    })
}

fn opt_arg_f32(args: &[CallArg], pos: usize, name: Option<&str>) -> Option<f32> {
    if let Some(n) = name {
        if let Some(a) = args.iter().find(|a| a.name.as_deref() == Some(n)) {
            return eval_const_f32(&a.value).ok();
        }
    }
    args.get(pos).filter(|a| a.name.is_none()).and_then(|a| eval_const_f32(&a.value).ok())
}
