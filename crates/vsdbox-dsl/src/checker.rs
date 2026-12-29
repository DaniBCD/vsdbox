use crate::ast::*;
use crate::ir::*;
use crate::lexer::Span;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use vsdbox_abi::{mem_layout, Diagnostic, GeomPartReport, InputFrame, Vec3};
use vsdbox_geom::rig::{CharacterRig, CharacterRigConfig};
use vsdbox_geom::{parse_hex_color, Aabb, GeomMesh, Material, SurfacePattern};

pub struct CheckedProgram {
    pub program: Program,
    pub world: WorldConfig,
    pub parts: HashMap<String, GeomMesh>,
    pub rigs: HashMap<String, CharacterRig>,
    pub textures: Vec<vsdbox_geom::texture::TextureAsset>,
    pub texture_ids: HashMap<PathBuf, u16>,
    pub asset_deps: Vec<PathBuf>,
    pub current_base_dir: Option<PathBuf>,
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
    pub hud_widgets: Vec<HudWidgetConfig>,
    pub part_templates: HashMap<String, PartDecl>,
    pub prefab_templates: HashMap<String, PrefabDecl>,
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

    pub fn load_texture_asset(&mut self, raw_path: &str, span: Span) -> Result<u16, Diagnostic> {
        let candidate = Path::new(raw_path);
        let resolved = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else if let Some(base) = &self.current_base_dir {
            base.join(candidate)
        } else {
            candidate.to_path_buf()
        };
        let canonical = std::fs::canonicalize(&resolved).unwrap_or_else(|_| resolved.clone());
        if let Some(&existing_id) = self.texture_ids.get(&canonical) {
            return Ok(existing_id);
        }
        let asset = vsdbox_geom::texture::TextureAsset::from_png_file(&resolved).map_err(|msg| {
            Diagnostic::error(
                "E_TEXTURE_LOAD",
                format!("texture \"{}\": {}", raw_path, msg),
                Some(span.line),
                Some(span.col),
                Some("Ensure the PNG path exists relative to this `.vsd` file".to_string()),
            )
        })?;
        let id = self.textures.len() as u16;
        self.textures.push(asset);
        self.texture_ids.insert(canonical.clone(), id);
        if !self.asset_deps.contains(&canonical) {
            self.asset_deps.push(canonical);
        }
        Ok(id)
    }
}

pub fn check_program(program: Program) -> Result<CheckedProgram, Vec<Diagnostic>> {
    let mut errors = Vec::new();
    let mut checked = CheckedProgram {
        program: program.clone(),
        world: WorldConfig::default(),
        parts: HashMap::new(),
        rigs: HashMap::new(),
        textures: Vec::new(),
        texture_ids: HashMap::new(),
        asset_deps: Vec::new(),
        current_base_dir: None,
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
        hud_widgets: Vec::new(),
        part_templates: HashMap::new(),
        prefab_templates: HashMap::new(),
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

    let empty_env: ConstEnv = HashMap::new();

    // Pass 1: World & Parts (Geometry + parameterized part templates)
    let mut seen_world = false;
    for (idx, item) in program.items.iter().enumerate() {
        let err_start = errors.len();
        checked.current_base_dir = program
            .file_for_item(idx)
            .and_then(|f| Path::new(f).parent().map(|p| p.to_path_buf()));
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
            TopItem::Part(p) => {
                if !p.params.is_empty() {
                    checked.part_templates.insert(p.name.clone(), p.clone());
                } else {
                    match eval_pipe_stages_env(&p.stages, &empty_env, &mut checked) {
                        Ok(mesh) => register_concrete_part(&p.name, p.span, mesh, &mut checked, &mut errors),
                        Err(d) => errors.push(d),
                    }
                }
            }
            _ => {}
        }
        tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
    }

    // Pass 2: Prefabs (concrete + parameterized prefab templates)
    for (idx, item) in program.items.iter().enumerate() {
        if let TopItem::Prefab(pf) = item {
            let err_start = errors.len();
            if !pf.params.is_empty() {
                checked.prefab_templates.insert(pf.name.clone(), pf.clone());
            } else {
                let id = (checked.prefabs.len() + 1) as u32;
                match eval_prefab_with_env(id, &pf.name, pf, &empty_env, &mut checked, &mut errors) {
                    Ok(cfg) => {
                        checked.prefab_ids.insert(cfg.name.clone(), id);
                        checked.prefabs.push(cfg);
                    }
                    Err(d) => errors.push(d),
                }
            }
            tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
        }
    }

    // Pass 3: Entities & Top-Level `repeat` blocks (entity IDs start at 1; 0 is reserved for `none`)
    for (idx, item) in program.items.iter().enumerate() {
        match item {
            TopItem::Entity(e) => {
                let err_start = errors.len();
                add_entity_with_env(e, "", &empty_env, &mut checked, &mut errors);
                tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
            }
            TopItem::Repeat(r) => {
                let err_start = errors.len();
                let mut env = HashMap::new();
                let mut budget = 512usize;
                expand_repeat_to_world(r, &mut env, "", &mut budget, &mut checked, &mut errors);
                tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
            }
            _ => {}
        }
    }

    // Pass 3b: Declarative entity groups (loaded/unloaded on demand, supporting `repeat`)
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
            let mut env = HashMap::new();
            let mut budget = 512usize;
            expand_repeat_items_to_group(
                &g.name,
                &g.items,
                &mut env,
                "",
                &mut budget,
                &mut group_entities,
                &mut checked,
                &mut errors,
            );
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
            match eval_player(entity_id, pl, &mut checked, &mut errors) {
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
            TopItem::Camera(c) => match eval_camera(c, &checked.entity_ids) {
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

    // Pass 4b: Declarative unified HUD (`hud { bar/text/table/banner ... }`)
    for (idx, item) in program.items.iter().enumerate() {
        if let TopItem::Hud(h) = item {
            let err_start = errors.len();
            eval_hud_block(h, &mut checked, &mut errors);
            tag_item_file(&mut errors[err_start..], program.file_for_item(idx));
        }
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
                "set_pos" | "set_rot" | "set_vel" | "apply_force" | "apply_impulse" | "set_gravity" | "set_wheel_drive" | "spawn" | "despawn" | "load_group" | "unload_group" | "unload_groups" | "explode" | "vfx" | "camera_shake" | "floating_text" | "hitstop" | "sfx" | "play_anim" | "set_healthbar" | "move_towards" | "steer_avoid" | "set_sky" | "set_weather" | "music" | "dialogue" | "toast" | "rand_f32" | "rand_range"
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
            "weather" => {
                if let PropValue::Expr(Expr::Str(s, _)) | PropValue::Expr(Expr::Ident(s, _)) = v {
                    let w = s.to_ascii_lowercase();
                    if matches!(w.as_str(), "auto" | "none" | "rain" | "snow" | "fireflies" | "ash") {
                        out.weather = w;
                    } else {
                        errors.push(Diagnostic::error(
                            "E_WORLD_WEATHER",
                            format!("unknown world weather '{}'", s),
                            Some(span.line),
                            Some(span.col),
                            Some("Valid weather values: auto, none, rain, snow, fireflies, ash".to_string()),
                        ));
                    }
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
            "space" => match v {
                PropValue::Expr(Expr::Str(s, _)) if s == "2d" => out.space = WorldSpace::TwoD,
                PropValue::Expr(Expr::Str(s, _)) if s == "3d" => out.space = WorldSpace::ThreeD,
                _ => errors.push(Diagnostic::error(
                    "E_WORLD_SPACE",
                    "world `space` must be \"3d\" or \"2d\"",
                    Some(span.line),
                    Some(span.col),
                    Some("Set `space: \"2d\"` for 2D XY-plane physics or omit for 3D".to_string()),
                )),
            },
            other => {
                errors.push(Diagnostic::error(
                    "E_WORLD_PROP",
                    format!("unknown world property '{}'", other),
                    Some(span.line),
                    Some(span.col),
                    Some("Valid world properties: title, gravity, tick_hz, bounds, sky, seed, fuel_per_tick, space".to_string()),
                ));
            }
        }
    }
}

#[derive(Debug, Clone)]
enum ConstVal {
    I32(i32),
    F32(f32),
    Bool(bool),
    Str(String),
    Vec3(Vec3),
}

impl ConstVal {
    fn as_f32(&self) -> Option<f32> {
        match self {
            ConstVal::F32(v) => Some(*v),
            ConstVal::I32(v) => Some(*v as f32),
            _ => None,
        }
    }

    fn as_i32(&self) -> Option<i32> {
        match self {
            ConstVal::I32(v) => Some(*v),
            ConstVal::F32(v) => Some(*v as i32),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            ConstVal::Bool(b) => Some(*b),
            _ => None,
        }
    }

    fn key_part(&self) -> String {
        match self {
            ConstVal::I32(v) => format!("i{}", v),
            ConstVal::F32(v) => format!("f{:08x}", v.to_bits()),
            ConstVal::Bool(b) => format!("b{}", if *b { 1 } else { 0 }),
            ConstVal::Str(s) => format!("s{}", s),
            ConstVal::Vec3(v) => format!(
                "v{:08x}_{:08x}_{:08x}",
                v.x.to_bits(),
                v.y.to_bits(),
                v.z.to_bits()
            ),
        }
    }
}

type ConstEnv = HashMap<String, ConstVal>;

fn fnv1a_32_str(s: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in s.as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

fn eval_const_val(expr: &Expr, env: &ConstEnv) -> Result<ConstVal, Diagnostic> {
    match expr {
        Expr::Int(v, _) => Ok(ConstVal::I32(*v)),
        Expr::Float(v, _) => Ok(ConstVal::F32(*v)),
        Expr::Bool(b, _) => Ok(ConstVal::Bool(*b)),
        Expr::Str(s, _) => Ok(ConstVal::Str(s.clone())),
        Expr::Ident(name, sp) => env.get(name).cloned().ok_or_else(|| {
            Diagnostic::error(
                "E_CONST_IDENT",
                format!("unknown compile-time parameter '{}'", name),
                Some(sp.line),
                Some(sp.col),
                None,
            )
        }),
        Expr::Vec3(x, y, z, _) => Ok(ConstVal::Vec3(Vec3::new(
            eval_const_f32_env(x, env)?,
            eval_const_f32_env(y, env)?,
            eval_const_f32_env(z, env)?,
        ))),
        Expr::Unary { op, expr, span } => match op {
            UnaryOp::Neg => match eval_const_val(expr, env)? {
                ConstVal::I32(v) => Ok(ConstVal::I32(-v)),
                ConstVal::F32(v) => Ok(ConstVal::F32(-v)),
                ConstVal::Vec3(v) => Ok(ConstVal::Vec3(Vec3::new(-v.x, -v.y, -v.z))),
                _ => Err(Diagnostic::error("E_CONST_OP", "cannot negate non-numeric value", Some(span.line), Some(span.col), None)),
            },
            UnaryOp::Not => match eval_const_val(expr, env)? {
                ConstVal::Bool(b) => Ok(ConstVal::Bool(!b)),
                _ => Err(Diagnostic::error("E_CONST_OP", "cannot apply `!` to non-bool", Some(span.line), Some(span.col), None)),
            },
        },
        Expr::Binary { op, left, right, span } => {
            let lv = eval_const_val(left, env)?;
            let rv = eval_const_val(right, env)?;
            match (&lv, &rv) {
                (ConstVal::I32(a), ConstVal::I32(b)) => match op {
                    BinOp::Add => Ok(ConstVal::I32(a.wrapping_add(*b))),
                    BinOp::Sub => Ok(ConstVal::I32(a.wrapping_sub(*b))),
                    BinOp::Mul => Ok(ConstVal::I32(a.wrapping_mul(*b))),
                    BinOp::Div if *b != 0 => Ok(ConstVal::I32(a / b)),
                    BinOp::Rem if *b != 0 => Ok(ConstVal::I32(a % b)),
                    BinOp::Eq => Ok(ConstVal::Bool(a == b)),
                    BinOp::NotEq => Ok(ConstVal::Bool(a != b)),
                    BinOp::Lt => Ok(ConstVal::Bool(a < b)),
                    BinOp::LtEq => Ok(ConstVal::Bool(a <= b)),
                    BinOp::Gt => Ok(ConstVal::Bool(a > b)),
                    BinOp::GtEq => Ok(ConstVal::Bool(a >= b)),
                    _ => Err(Diagnostic::error("E_CONST_OP", "unsupported integer binary op", Some(span.line), Some(span.col), None)),
                },
                (ConstVal::Vec3(a), ConstVal::Vec3(b)) => match op {
                    BinOp::Add => Ok(ConstVal::Vec3(Vec3::new(a.x + b.x, a.y + b.y, a.z + b.z))),
                    BinOp::Sub => Ok(ConstVal::Vec3(Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z))),
                    _ => Err(Diagnostic::error("E_CONST_OP", "unsupported vec3 op", Some(span.line), Some(span.col), None)),
                },
                (ConstVal::Vec3(a), _) if rv.as_f32().is_some() => {
                    let s = rv.as_f32().unwrap();
                    match op {
                        BinOp::Mul => Ok(ConstVal::Vec3(Vec3::new(a.x * s, a.y * s, a.z * s))),
                        _ => Err(Diagnostic::error("E_CONST_OP", "unsupported vec3 scalar op", Some(span.line), Some(span.col), None)),
                    }
                }
                _ if lv.as_f32().is_some() && rv.as_f32().is_some() => {
                    let a = lv.as_f32().unwrap();
                    let b = rv.as_f32().unwrap();
                    match op {
                        BinOp::Add => Ok(ConstVal::F32(a + b)),
                        BinOp::Sub => Ok(ConstVal::F32(a - b)),
                        BinOp::Mul => Ok(ConstVal::F32(a * b)),
                        BinOp::Div if b != 0.0 => Ok(ConstVal::F32(a / b)),
                        BinOp::Rem if b != 0.0 => Ok(ConstVal::F32(a % b)),
                        BinOp::Eq => Ok(ConstVal::Bool(a == b)),
                        BinOp::NotEq => Ok(ConstVal::Bool(a != b)),
                        BinOp::Lt => Ok(ConstVal::Bool(a < b)),
                        BinOp::LtEq => Ok(ConstVal::Bool(a <= b)),
                        BinOp::Gt => Ok(ConstVal::Bool(a > b)),
                        BinOp::GtEq => Ok(ConstVal::Bool(a >= b)),
                        _ => Err(Diagnostic::error("E_CONST_OP", "unsupported float binary op", Some(span.line), Some(span.col), None)),
                    }
                }
                _ => Err(Diagnostic::error("E_CONST_OP", "incompatible types in constant expression", Some(span.line), Some(span.col), None)),
            }
        }
        Expr::Call { name, args, span } => match name.as_str() {
            "f32" if args.len() == 1 => Ok(ConstVal::F32(eval_const_f32_env(&args[0].value, env)?)),
            "i32" if args.len() == 1 => Ok(ConstVal::I32(eval_const_f32_env(&args[0].value, env)? as i32)),
            "sin" if args.len() == 1 => Ok(ConstVal::F32(eval_const_f32_env(&args[0].value, env)?.sin())),
            "cos" if args.len() == 1 => Ok(ConstVal::F32(eval_const_f32_env(&args[0].value, env)?.cos())),
            "sqrt" if args.len() == 1 => Ok(ConstVal::F32(eval_const_f32_env(&args[0].value, env)?.max(0.0).sqrt())),
            "abs" if args.len() == 1 => Ok(ConstVal::F32(eval_const_f32_env(&args[0].value, env)?.abs())),
            "floor" if args.len() == 1 => Ok(ConstVal::F32(eval_const_f32_env(&args[0].value, env)?.floor())),
            "ceil" if args.len() == 1 => Ok(ConstVal::F32(eval_const_f32_env(&args[0].value, env)?.ceil())),
            "min" if args.len() == 2 => Ok(ConstVal::F32(eval_const_f32_env(&args[0].value, env)?.min(eval_const_f32_env(&args[1].value, env)?))),
            "max" if args.len() == 2 => Ok(ConstVal::F32(eval_const_f32_env(&args[0].value, env)?.max(eval_const_f32_env(&args[1].value, env)?))),
            _ => Err(Diagnostic::error(
                "E_CONST_CALL",
                format!("unsupported compile-time call '{}'", name),
                Some(span.line),
                Some(span.col),
                None,
            )),
        },
        other => Err(Diagnostic::error(
            "E_CONST_EXPR",
            "expected constant expression",
            Some(other.span().line),
            Some(other.span().col),
            None,
        )),
    }
}

fn eval_const_i32_env(expr: &Expr, env: &ConstEnv) -> Result<i32, Diagnostic> {
    eval_const_val(expr, env)?.as_i32().ok_or_else(|| {
        Diagnostic::error(
            "E_CONST_INT",
            "expected constant integer",
            Some(expr.span().line),
            Some(expr.span().col),
            None,
        )
    })
}

fn eval_const_f32_env(expr: &Expr, env: &ConstEnv) -> Result<f32, Diagnostic> {
    eval_const_val(expr, env)?.as_f32().ok_or_else(|| {
        Diagnostic::error(
            "E_CONST_FLOAT",
            "expected constant number",
            Some(expr.span().line),
            Some(expr.span().col),
            None,
        )
    })
}

fn eval_const_vec3_env(expr: &Expr, env: &ConstEnv) -> Result<Vec3, Diagnostic> {
    match eval_const_val(expr, env)? {
        ConstVal::Vec3(v) => Ok(v),
        _ => Err(Diagnostic::error(
            "E_CONST_VEC3",
            "expected constant vec3 `(x, y, z)`",
            Some(expr.span().line),
            Some(expr.span().col),
            None,
        )),
    }
}

fn eval_const_str_env(expr: &Expr, env: &ConstEnv) -> Result<String, Diagnostic> {
    match eval_const_val(expr, env)? {
        ConstVal::Str(s) => Ok(s),
        _ => Err(Diagnostic::error(
            "E_CONST_STR",
            "expected constant string",
            Some(expr.span().line),
            Some(expr.span().col),
            None,
        )),
    }
}

fn arg_f32_env(
    args: &[CallArg],
    pos: usize,
    name: Option<&str>,
    span: Span,
    env: &ConstEnv,
) -> Result<f32, Diagnostic> {
    opt_arg_f32_env(args, pos, name, env).ok_or_else(|| {
        Diagnostic::error(
            "E_MISSING_ARG",
            "missing required numeric argument",
            Some(span.line),
            Some(span.col),
            None,
        )
    })
}

fn opt_arg_f32_env(
    args: &[CallArg],
    pos: usize,
    name: Option<&str>,
    env: &ConstEnv,
) -> Option<f32> {
    if let Some(n) = name {
        if let Some(a) = args.iter().find(|a| a.name.as_deref() == Some(n)) {
            return eval_const_f32_env(&a.value, env).ok();
        }
    }
    args.get(pos)
        .filter(|a| a.name.is_none())
        .and_then(|a| eval_const_f32_env(&a.value, env).ok())
}

fn bind_decl_params(
    owner: &str,
    params: &[DeclParam],
    args: &[CallArg],
    caller_env: &ConstEnv,
    span: Span,
) -> Result<(ConstEnv, String), Diagnostic> {
    let mut bound = HashMap::new();
    let mut key_parts = Vec::with_capacity(params.len());
    let positional: Vec<&CallArg> = args.iter().filter(|a| a.name.is_none()).collect();

    for (idx, p) in params.iter().enumerate() {
        let arg_expr = args
            .iter()
            .find(|a| a.name.as_deref() == Some(p.name.as_str()))
            .map(|a| (&a.value, true))
            .or_else(|| positional.get(idx).map(|a| (&a.value, true)))
            .or_else(|| p.default.as_ref().map(|d| (d, false)));

        let Some((expr, from_caller)) = arg_expr else {
            return Err(Diagnostic::error(
                "E_MISSING_PARAM",
                format!("'{}' is missing required parameter '{}'", owner, p.name),
                Some(span.line),
                Some(span.col),
                Some(format!("Pass `{}=...` when instantiating '{}'", p.name, owner)),
            ));
        };

        let val = if from_caller {
            eval_const_val(expr, caller_env)?
        } else {
            eval_const_val(expr, &bound)?
        };
        key_parts.push(format!("{}={}", p.name, val.key_part()));
        bound.insert(p.name.clone(), val);
    }

    Ok((bound, key_parts.join(",")))
}

fn register_concrete_part(
    name: &str,
    span: Span,
    mesh: GeomMesh,
    checked: &mut CheckedProgram,
    errors: &mut Vec<Diagnostic>,
) {
    let report = mesh.report(name);
    if report.wt != "ok" && !mesh.is_plane {
        errors.push(Diagnostic::error(
            "E_GEOM_NOT_WATERTIGHT",
            format!("part '{}' is not a watertight closed solid", name),
            Some(span.line),
            Some(span.col),
            Some("Ensure all primitives are closed solids before exporting".to_string()),
        ));
    }
    if report.vol <= 0.0 && !mesh.is_plane {
        errors.push(Diagnostic::error(
            "E_GEOM_ZERO_VOLUME",
            format!("part '{}' has zero or degenerate volume", name),
            Some(span.line),
            Some(span.col),
            Some("Use positive dimensions for box/cyl/sphere/cone".to_string()),
        ));
    }
    let bb = mesh.aabb();
    checked.part_aabbs.insert(name.to_string(), bb);
    checked.parts.insert(name.to_string(), mesh);
    checked.part_order.push(name.to_string());
    checked.geometry_reports.push(report);
}

fn instantiate_part_template(
    name: &str,
    args: &[CallArg],
    caller_env: &ConstEnv,
    span: Span,
    checked: &mut CheckedProgram,
    errors: &mut Vec<Diagnostic>,
) -> Result<String, Diagnostic> {
    let Some(tmpl) = checked.part_templates.get(name).cloned() else {
        return Err(Diagnostic::error(
            "E_UNKNOWN_PART",
            format!("unknown parameterized part '{}'", name),
            Some(span.line),
            Some(span.col),
            None,
        ));
    };
    let (param_env, key) = bind_decl_params(name, &tmpl.params, args, caller_env, span)?;
    let concrete_name = format!("{}__{:08x}", name, fnv1a_32_str(&key));
    if checked.parts.contains_key(&concrete_name) {
        return Ok(concrete_name);
    }
    let mesh = eval_pipe_stages_env(&tmpl.stages, &param_env, checked)?;
    register_concrete_part(&concrete_name, tmpl.span, mesh, checked, errors);
    Ok(concrete_name)
}

fn resolve_entity_prefab(
    prefab_name: &str,
    prefab_args: &[CallArg],
    caller_env: &ConstEnv,
    span: Span,
    checked: &mut CheckedProgram,
    errors: &mut Vec<Diagnostic>,
) -> Result<u32, Diagnostic> {
    if prefab_args.is_empty() {
        if let Some(&id) = checked.prefab_ids.get(prefab_name) {
            return Ok(id);
        }
    }
    if let Some(tmpl) = checked.prefab_templates.get(prefab_name).cloned() {
        let (param_env, key) =
            bind_decl_params(prefab_name, &tmpl.params, prefab_args, caller_env, span)?;
        let concrete_name = format!("{}__{:08x}", prefab_name, fnv1a_32_str(&key));
        if let Some(&id) = checked.prefab_ids.get(&concrete_name) {
            return Ok(id);
        }
        let id = (checked.prefabs.len() + 1) as u32;
        let cfg = eval_prefab_with_env(id, &concrete_name, &tmpl, &param_env, checked, errors)?;
        checked.prefab_ids.insert(concrete_name, id);
        checked.prefabs.push(cfg);
        return Ok(id);
    }
    Err(Diagnostic::error(
        "E_UNKNOWN_PREFAB",
        format!("unknown prefab '{}'", prefab_name),
        Some(span.line),
        Some(span.col),
        Some(format!("Define `prefab {} {{ ... }}` before referencing it", prefab_name)),
    ))
}

fn add_entity_with_env(
    e: &EntityDecl,
    name_suffix: &str,
    env: &ConstEnv,
    checked: &mut CheckedProgram,
    errors: &mut Vec<Diagnostic>,
) {
    let entity_name = format!("{}{}", e.name, name_suffix);
    let prefab_id = match resolve_entity_prefab(
        &e.prefab,
        &e.prefab_args,
        env,
        e.span,
        checked,
        errors,
    ) {
        Ok(id) => id,
        Err(d) => {
            errors.push(d);
            return;
        }
    };
    let pos = match eval_const_vec3_env(&e.at, env) {
        Ok(v) => v,
        Err(d) => {
            errors.push(d);
            Vec3::ZERO
        }
    };
    let rot = match &e.rot {
        Some(r) => match eval_const_vec3_env(r, env) {
            Ok(v) => v,
            Err(d) => {
                errors.push(d);
                Vec3::ZERO
            }
        },
        None => Vec3::ZERO,
    };
    let id = (checked.entities.len() + 1) as u32;
    checked.entity_ids.insert(entity_name.clone(), id);
    checked.entities.push(EntityConfig {
        id,
        name: entity_name,
        prefab_id,
        position: pos,
        rotation_deg: rot,
    });
}

fn expand_repeat_to_world(
    r: &RepeatDecl,
    env: &mut ConstEnv,
    suffix: &str,
    budget: &mut usize,
    checked: &mut CheckedProgram,
    errors: &mut Vec<Diagnostic>,
) {
    let start = match eval_const_i32_env(&r.start, env) {
        Ok(v) => v,
        Err(d) => {
            errors.push(d);
            return;
        }
    };
    let end = match eval_const_i32_env(&r.end, env) {
        Ok(v) => v,
        Err(d) => {
            errors.push(d);
            return;
        }
    };
    if end < start || (end - start) > 512 {
        errors.push(Diagnostic::error(
            "E_REPEAT_RANGE",
            format!("invalid repeat range {}..{} (must satisfy 0 <= count <= 512)", start, end),
            Some(r.span.line),
            Some(r.span.col),
            None,
        ));
        return;
    }
    let prev = env.get(&r.var).cloned();
    for val in start..end {
        env.insert(r.var.clone(), ConstVal::I32(val));
        let next_suffix = format!("{}_{}", suffix, val);
        for item in &r.items {
            match item {
                RepeatItem::Entity(e) => {
                    if *budget == 0 {
                        errors.push(Diagnostic::error(
                            "E_REPEAT_LIMIT",
                            "repeat block exceeded maximum of 512 generated entities",
                            Some(e.span.line),
                            Some(e.span.col),
                            None,
                        ));
                        break;
                    }
                    *budget -= 1;
                    add_entity_with_env(e, &next_suffix, env, checked, errors);
                }
                RepeatItem::Repeat(inner) => {
                    expand_repeat_to_world(inner, env, &next_suffix, budget, checked, errors);
                }
            }
        }
    }
    match prev {
        Some(v) => {
            env.insert(r.var.clone(), v);
        }
        None => {
            env.remove(&r.var);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn expand_repeat_items_to_group(
    group_name: &str,
    items: &[RepeatItem],
    env: &mut ConstEnv,
    suffix: &str,
    budget: &mut usize,
    out: &mut Vec<GroupEntityConfig>,
    checked: &mut CheckedProgram,
    errors: &mut Vec<Diagnostic>,
) {
    for item in items {
        match item {
            RepeatItem::Entity(e) => {
                if *budget == 0 {
                    errors.push(Diagnostic::error(
                        "E_REPEAT_LIMIT",
                        format!("group '{}' exceeded maximum of 512 generated entities", group_name),
                        Some(e.span.line),
                        Some(e.span.col),
                        None,
                    ));
                    return;
                }
                *budget -= 1;
                let prefab_id = match resolve_entity_prefab(
                    &e.prefab,
                    &e.prefab_args,
                    env,
                    e.span,
                    checked,
                    errors,
                ) {
                    Ok(id) => id,
                    Err(d) => {
                        errors.push(d);
                        continue;
                    }
                };
                let pos = match eval_const_vec3_env(&e.at, env) {
                    Ok(v) => v,
                    Err(d) => {
                        errors.push(d);
                        Vec3::ZERO
                    }
                };
                let rot = match &e.rot {
                    Some(r) => match eval_const_vec3_env(r, env) {
                        Ok(v) => v,
                        Err(d) => {
                            errors.push(d);
                            Vec3::ZERO
                        }
                    },
                    None => Vec3::ZERO,
                };
                out.push(GroupEntityConfig {
                    name: format!("{}{}", e.name, suffix),
                    prefab_id,
                    position: pos,
                    rotation_deg: rot,
                });
            }
            RepeatItem::Repeat(r) => {
                let start = match eval_const_i32_env(&r.start, env) {
                    Ok(v) => v,
                    Err(d) => {
                        errors.push(d);
                        continue;
                    }
                };
                let end = match eval_const_i32_env(&r.end, env) {
                    Ok(v) => v,
                    Err(d) => {
                        errors.push(d);
                        continue;
                    }
                };
                if end < start || (end - start) > 512 {
                    errors.push(Diagnostic::error(
                        "E_REPEAT_RANGE",
                        format!("invalid repeat range {}..{} (must satisfy 0 <= count <= 512)", start, end),
                        Some(r.span.line),
                        Some(r.span.col),
                        None,
                    ));
                    continue;
                }
                let prev = env.get(&r.var).cloned();
                for val in start..end {
                    env.insert(r.var.clone(), ConstVal::I32(val));
                    let next_suffix = format!("{}_{}", suffix, val);
                    expand_repeat_items_to_group(
                        group_name,
                        &r.items,
                        env,
                        &next_suffix,
                        budget,
                        out,
                        checked,
                        errors,
                    );
                }
                match prev {
                    Some(v) => {
                        env.insert(r.var.clone(), v);
                    }
                    None => {
                        env.remove(&r.var);
                    }
                }
            }
        }
    }
}

fn eval_hud_block(h: &HudDecl, checked: &mut CheckedProgram, errors: &mut Vec<Diagnostic>) {
    let empty_env = HashMap::new();
    for w in &h.widgets {
        let Some(&slot_idx) = checked.state_index.get(&w.field) else {
            errors.push(Diagnostic::error(
                "E_UNKNOWN_STATE_FIELD",
                format!("hud widget '{}' references unknown state field '{}'", w.kind, w.field),
                Some(w.span.line),
                Some(w.span.col),
                Some(format!("Declare `{}` inside `state {{ ... }}`", w.field)),
            ));
            continue;
        };
        // Ensure referenced field is always exported in HUD snapshots
        checked.state_slots[slot_idx].hud = true;

        let mut label = w
            .field
            .split('_')
            .filter(|s| !s.is_empty())
            .map(|s| {
                let mut ch = s.chars();
                match ch.next() {
                    Some(c) => format!("{}{}", c.to_uppercase(), ch.as_str()),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        let mut color = match w.kind.as_str() {
            "bar" => [0.22, 0.74, 0.97],
            "banner" => [0.06, 0.73, 0.51],
            _ => [0.95, 0.97, 1.0],
        };
        let mut max_val = 100.0f32;
        let mut when_eq: Option<String> = None;
        let mut unless_eq: Option<String> = None;

        for (pk, pv, pspan) in &w.props {
            match pk.as_str() {
                "label" => match eval_const_str_env(pv, &empty_env) {
                    Ok(s) => label = s,
                    Err(d) => errors.push(d),
                },
                "max" => match eval_const_f32_env(pv, &empty_env) {
                    Ok(v) if v > 0.0 => max_val = v,
                    Ok(_) => errors.push(Diagnostic::error(
                        "E_HUD_PROP",
                        "hud bar `max` must be > 0",
                        Some(pspan.line),
                        Some(pspan.col),
                        None,
                    )),
                    Err(d) => errors.push(d),
                },
                "color" => {
                    if let Ok(hex) = eval_const_str_env(pv, &empty_env) {
                        match parse_hex_color(&hex) {
                            Ok(c) => color = c,
                            Err(msg) => errors.push(Diagnostic::error(
                                "E_BAD_COLOR",
                                msg,
                                Some(pspan.line),
                                Some(pspan.col),
                                Some("Use hex format \"#rrggbb\"".to_string()),
                            )),
                        }
                    } else if let Ok(v) = eval_const_vec3_env(pv, &empty_env) {
                        color = v.to_array();
                    }
                }
                "when" => match eval_const_str_env(pv, &empty_env) {
                    Ok(s) => when_eq = Some(s),
                    Err(d) => errors.push(d),
                },
                "unless" => match eval_const_str_env(pv, &empty_env) {
                    Ok(s) => unless_eq = Some(s),
                    Err(d) => errors.push(d),
                },
                other => errors.push(Diagnostic::error(
                    "E_HUD_PROP",
                    format!("unknown hud property '{}'", other),
                    Some(pspan.line),
                    Some(pspan.col),
                    Some("Valid hud properties: label, max, color, when, unless".to_string()),
                )),
            }
        }

        let kind = match w.kind.as_str() {
            "bar" => HudWidgetKind::Bar { max: max_val },
            "text" => HudWidgetKind::Text,
            "table" => HudWidgetKind::Table,
            "banner" => HudWidgetKind::Banner { when_eq, unless_eq },
            other => {
                errors.push(Diagnostic::error(
                    "E_HUD_WIDGET",
                    format!("unknown hud widget kind '{}'", other),
                    Some(w.span.line),
                    Some(w.span.col),
                    Some("Valid hud widgets: bar, text, table, banner".to_string()),
                ));
                continue;
            }
        };

        checked.hud_widgets.push(HudWidgetConfig {
            field: w.field.clone(),
            label,
            color,
            kind,
        });
    }
}

fn eval_pipe_stages_env(
    stages: &[PipeCall],
    env: &ConstEnv,
    checked: &mut CheckedProgram,
) -> Result<GeomMesh, Diagnostic> {
    if stages.is_empty() {
        return Err(Diagnostic::error("E_EMPTY_PART", "part has no geometry expression", None, None, None));
    }
    let mut mesh = eval_primitive_env(&stages[0], env, checked)?;
    for stage in &stages[1..] {
        apply_pipe_op_env(&mut mesh, stage, env, checked)?;
    }
    Ok(mesh)
}

fn eval_primitive_env(
    call: &PipeCall,
    env: &ConstEnv,
    checked: &mut CheckedProgram,
) -> Result<GeomMesh, Diagnostic> {
    match call.name.as_str() {
        "box" => {
            let w = arg_f32_env(&call.args, 0, None, call.span, env)?;
            let h = arg_f32_env(&call.args, 1, None, call.span, env)?;
            let d = arg_f32_env(&call.args, 2, None, call.span, env)?;
            Ok(GeomMesh::make_box(w, h, d))
        }
        "rounded_box" => {
            let w = arg_f32_env(&call.args, 0, None, call.span, env)?;
            let h = arg_f32_env(&call.args, 1, None, call.span, env)?;
            let d = arg_f32_env(&call.args, 2, None, call.span, env)?;
            let r = opt_arg_f32_env(&call.args, 3, Some("r"), env).unwrap_or(0.12);
            let segs = opt_arg_f32_env(&call.args, 4, Some("segs"), env).unwrap_or(2.0) as u32;
            Ok(GeomMesh::make_rounded_box(w, h, d, r, segs))
        }
        "capsule" => {
            let r = arg_f32_env(&call.args, 0, None, call.span, env)?;
            let h = arg_f32_env(&call.args, 1, None, call.span, env)?;
            let segs = opt_arg_f32_env(&call.args, 2, Some("segs"), env).unwrap_or(16.0) as u32;
            Ok(GeomMesh::make_capsule(r, h, segs))
        }
        "cyl" => {
            let r = arg_f32_env(&call.args, 0, None, call.span, env)?;
            let h = arg_f32_env(&call.args, 1, None, call.span, env)?;
            let segs = opt_arg_f32_env(&call.args, 2, Some("segs"), env).unwrap_or(24.0) as u32;
            Ok(GeomMesh::make_cylinder(r, h, segs))
        }
        "sphere" => {
            let r = arg_f32_env(&call.args, 0, None, call.span, env)?;
            let segs = opt_arg_f32_env(&call.args, 1, Some("segs"), env).unwrap_or(24.0) as u32;
            Ok(GeomMesh::make_sphere(r, segs))
        }
        "cone" => {
            let r = arg_f32_env(&call.args, 0, None, call.span, env)?;
            let h = arg_f32_env(&call.args, 1, None, call.span, env)?;
            let segs = opt_arg_f32_env(&call.args, 2, Some("segs"), env).unwrap_or(24.0) as u32;
            Ok(GeomMesh::make_cone(r, h, segs))
        }
        "plane" => {
            let w = arg_f32_env(&call.args, 0, None, call.span, env)?;
            let d = arg_f32_env(&call.args, 1, None, call.span, env)?;
            Ok(GeomMesh::make_plane(w, d))
        }
        "torus" => {
            let major_r = arg_f32_env(&call.args, 0, Some("major"), call.span, env)?;
            let minor_r = arg_f32_env(&call.args, 1, Some("minor"), call.span, env)?;
            let segs = opt_arg_f32_env(&call.args, 2, Some("segs"), env).unwrap_or(24.0) as u32;
            let tube_segs = opt_arg_f32_env(&call.args, 3, Some("tube_segs"), env).unwrap_or(14.0) as u32;
            Ok(GeomMesh::make_torus(major_r, minor_r, segs, tube_segs))
        }
        "extrude" => {
            let pts_arg = call.args.first().ok_or_else(|| {
                Diagnostic::error("E_GEOM_ARG", "extrude([(x,z), ...], height) requires a 2D point list", Some(call.span.line), Some(call.span.col), None)
            })?;
            let pts = eval_const_vec2_list(&pts_arg.value)?;
            let h = arg_f32_env(&call.args, 1, Some("height"), call.span, env)?;
            Ok(GeomMesh::make_extrude(&pts, h))
        }
        "revolve" => {
            let pts_arg = call.args.first().ok_or_else(|| {
                Diagnostic::error("E_GEOM_ARG", "revolve([(r,y), ...], segs=24) requires a 2D profile list", Some(call.span.line), Some(call.span.col), None)
            })?;
            let pts = eval_const_vec2_list(&pts_arg.value)?;
            let segs = opt_arg_f32_env(&call.args, 1, Some("segs"), env).unwrap_or(24.0) as u32;
            Ok(GeomMesh::make_revolve(&pts, segs))
        }
        "tube" => {
            let pts_arg = call.args.first().ok_or_else(|| {
                Diagnostic::error("E_GEOM_ARG", "tube([(x,y,z), ...], radius, segs=12) requires a 3D point list", Some(call.span.line), Some(call.span.col), None)
            })?;
            let pts = eval_const_vec3_list(&pts_arg.value)?;
            let radius = arg_f32_env(&call.args, 1, Some("radius"), call.span, env)?;
            let segs = opt_arg_f32_env(&call.args, 2, Some("segs"), env).unwrap_or(12.0) as u32;
            Ok(GeomMesh::make_tube(&pts, radius, segs))
        }
        "rect" => {
            let w = arg_f32_env(&call.args, 0, None, call.span, env)?;
            let h = arg_f32_env(&call.args, 1, None, call.span, env)?;
            let depth = opt_arg_f32_env(&call.args, 2, Some("depth"), env).unwrap_or(0.4);
            Ok(GeomMesh::make_rect(w, h, depth))
        }
        "circle" => {
            let r = arg_f32_env(&call.args, 0, None, call.span, env)?;
            let segs = opt_arg_f32_env(&call.args, 1, Some("segs"), env).unwrap_or(24.0) as u32;
            let depth = opt_arg_f32_env(&call.args, 2, Some("depth"), env).unwrap_or(0.4);
            Ok(GeomMesh::make_circle(r, segs, depth))
        }
        "capsule2d" => {
            let r = arg_f32_env(&call.args, 0, None, call.span, env)?;
            let h = arg_f32_env(&call.args, 1, None, call.span, env)?;
            let segs = opt_arg_f32_env(&call.args, 2, Some("segs"), env).unwrap_or(16.0) as u32;
            let depth = opt_arg_f32_env(&call.args, 3, Some("depth"), env).unwrap_or(0.4);
            Ok(GeomMesh::make_capsule2d(r, h, segs, depth))
        }
        "poly" => {
            let pts_arg = call.args.first().ok_or_else(|| {
                Diagnostic::error("E_GEOM_ARG", "poly([(x,y), ...], depth=0.4) requires a 2D point list", Some(call.span.line), Some(call.span.col), None)
            })?;
            let pts = eval_const_vec2_list(&pts_arg.value)?;
            let depth = opt_arg_f32_env(&call.args, 1, Some("depth"), env).unwrap_or(0.4);
            Ok(GeomMesh::make_poly_xy(&pts, depth))
        }
        "terrain" => {
            let w = arg_f32_env(&call.args, 0, None, call.span, env)?;
            let d = arg_f32_env(&call.args, 1, None, call.span, env)?;
            let seed = opt_arg_f32_env(&call.args, 2, Some("seed"), env).unwrap_or(42.0).max(0.0) as u32;
            let amp = opt_arg_f32_env(&call.args, 3, Some("amp"), env).unwrap_or(2.5);
            let freq = opt_arg_f32_env(&call.args, 4, Some("freq"), env).unwrap_or(0.08);
            let segs = opt_arg_f32_env(&call.args, 5, Some("segs"), env).unwrap_or(24.0) as u32;
            Ok(GeomMesh::make_terrain(w, d, seed, amp, freq, segs))
        }
        "import_glb" => {
            let path_arg = call.args.first().ok_or_else(|| {
                Diagnostic::error(
                    "E_GLB_ARG",
                    "import_glb(\"path/to/model.glb\") requires a file path string",
                    Some(call.span.line),
                    Some(call.span.col),
                    None,
                )
            })?;
            let raw_path = eval_const_str_env(&path_arg.value, env)?;
            let candidate = Path::new(&raw_path);
            let resolved = if candidate.is_absolute() {
                candidate.to_path_buf()
            } else if let Some(base) = &checked.current_base_dir {
                base.join(candidate)
            } else {
                candidate.to_path_buf()
            };
            let mut imported = vsdbox_geom::glb::import_glb_file_with_textures(&resolved).map_err(|msg| {
                Diagnostic::error(
                    "E_GLB_IMPORT",
                    format!("import_glb(\"{}\"): {}", raw_path, msg),
                    Some(call.span.line),
                    Some(call.span.col),
                    Some("Ensure the `.glb` path exists relative to this `.vsd` file and contains glTF 2.0 triangle meshes".to_string()),
                )
            })?;
            if !imported.textures.is_empty() {
                let base_tid = checked.textures.len() as u16;
                for tex in imported.textures {
                    if checked.textures.len() < u16::MAX as usize {
                        checked.textures.push(tex);
                    }
                }
                if let Some(tid) = imported.mesh.material.texture_id.as_mut() {
                    *tid = tid.saturating_add(base_tid);
                }
                for m in &mut imported.mesh.materials {
                    if let Some(tid) = m.texture_id.as_mut() {
                        *tid = tid.saturating_add(base_tid);
                    }
                }
            }
            let tracked = std::fs::canonicalize(&resolved).unwrap_or(resolved);
            if !checked.asset_deps.contains(&tracked) {
                checked.asset_deps.push(tracked);
            }
            Ok(imported.mesh)
        }
        "sprite" => {
            let path_arg = call.args.first().ok_or_else(|| {
                Diagnostic::error(
                    "E_SPRITE_ARG",
                    "sprite(\"path/to/sprite.png\", w, h[, depth=0.06]) requires a PNG path string",
                    Some(call.span.line),
                    Some(call.span.col),
                    None,
                )
            })?;
            let raw_path = eval_const_str_env(&path_arg.value, env)?;
            let w = opt_arg_f32_env(&call.args, 1, Some("w"), env).unwrap_or(1.0);
            let h = opt_arg_f32_env(&call.args, 2, Some("h"), env).unwrap_or(1.0);
            let depth = opt_arg_f32_env(&call.args, 3, Some("depth"), env).unwrap_or(0.06);
            let tid = checked.load_texture_asset(&raw_path, path_arg.span)?;
            let mut m = GeomMesh::make_rect(w.max(0.05), h.max(0.05), depth.max(0.02));
            m.apply_material(Material {
                color: [1.0, 1.0, 1.0],
                metallic: 0.0,
                roughness: 0.72,
                emissive: 0.0,
                opacity: 0.98,
                clearcoat: 0.0,
                pattern: SurfacePattern::Solid,
                pattern_scale: 1.0,
                texture_id: Some(tid),
            });
            Ok(m)
        }
        other => {
            if let Some(m) = checked.parts.get(other) {
                Ok(m.clone())
            } else if let Some(tmpl) = checked.part_templates.get(other).cloned() {
                let (param_env, _) = bind_decl_params(other, &tmpl.params, &call.args, env, call.span)?;
                eval_pipe_stages_env(&tmpl.stages, &param_env, checked)
            } else {
                Err(Diagnostic::error(
                    "E_UNKNOWN_PRIM",
                    format!("unknown geometry primitive '{}'", other),
                    Some(call.span.line),
                    Some(call.span.col),
                    Some("Valid primitives: box, rounded_box, capsule, cyl, sphere, cone, plane, torus, extrude, revolve, tube, rect, circle, capsule2d, poly, terrain, import_glb".to_string()),
                ))
            }
        }
    }
}

fn eval_mesh_expr_env(
    expr: &Expr,
    env: &ConstEnv,
    checked: &mut CheckedProgram,
) -> Result<GeomMesh, Diagnostic> {
    match expr {
        Expr::Pipe { stages, .. } => eval_pipe_stages_env(stages, env, checked),
        Expr::Call { name, args, span } => eval_primitive_env(
            &PipeCall {
                name: name.clone(),
                args: args.clone(),
                span: *span,
            },
            env,
            checked,
        ),
        Expr::Ident(name, span) => {
            if let Some(m) = checked.parts.get(name) {
                Ok(m.clone())
            } else if let Some(tmpl) = checked.part_templates.get(name).cloned() {
                let (param_env, _) = bind_decl_params(name, &tmpl.params, &[], env, *span)?;
                eval_pipe_stages_env(&tmpl.stages, &param_env, checked)
            } else {
                Err(Diagnostic::error(
                    "E_UNKNOWN_PART",
                    format!("unknown part '{}'", name),
                    Some(span.line),
                    Some(span.col),
                    None,
                ))
            }
        }
        other => Err(Diagnostic::error(
            "E_BAD_GEOM_ARG",
            "expected a geometry expression (box/rounded_box/capsule/cyl/sphere/cone/torus/extrude/revolve/tube/rect/circle/capsule2d/poly/terrain/import_glb/part)",
            Some(other.span().line),
            Some(other.span().col),
            None,
        )),
    }
}

fn apply_pipe_op_env(
    mesh: &mut GeomMesh,
    op: &PipeCall,
    env: &ConstEnv,
    checked: &mut CheckedProgram,
) -> Result<(), Diagnostic> {
    match op.name.as_str() {
        "at" => {
            let x = arg_f32_env(&op.args, 0, None, op.span, env)?;
            let y = arg_f32_env(&op.args, 1, None, op.span, env)?;
            let z = arg_f32_env(&op.args, 2, None, op.span, env)?;
            mesh.translate(x, y, z);
        }
        "layer" => {
            let z = arg_f32_env(&op.args, 0, None, op.span, env)?;
            mesh.translate(0.0, 0.0, z);
        }
        "smooth" => {
            let angle = opt_arg_f32_env(&op.args, 0, Some("angle"), env).unwrap_or(60.0);
            mesh.smooth_angle_deg = angle.clamp(0.0, 180.0);
        }
        "flat" => {
            mesh.smooth_angle_deg = 0.0;
        }
        "rot" => {
            let rx = arg_f32_env(&op.args, 0, None, op.span, env)?;
            let ry = arg_f32_env(&op.args, 1, None, op.span, env)?;
            let rz = arg_f32_env(&op.args, 2, None, op.span, env)?;
            mesh.rotate_deg(rx, ry, rz);
        }
        "scale" => {
            let sx = arg_f32_env(&op.args, 0, None, op.span, env)?;
            let sy = opt_arg_f32_env(&op.args, 1, None, env).unwrap_or(sx);
            let sz = opt_arg_f32_env(&op.args, 2, None, env).unwrap_or(sx);
            mesh.scale(sx, sy, sz);
        }
        "bevel" => {
            let mode = match op.args.first().map(|a| &a.value) {
                Some(Expr::Ident(s, _)) => s.as_str(),
                _ => "all",
            };
            let r = arg_f32_env(&op.args, 1, Some("r"), op.span, env).unwrap_or(0.05);
            let segs = opt_arg_f32_env(&op.args, 2, Some("segs"), env).unwrap_or(4.0) as u32;
            mesh.bevel(mode, r, segs);
        }
        "add" | "join" => {
            let first = op.args.first().ok_or_else(|| {
                Diagnostic::error("E_PIPE_ARG", format!("{}() requires a part argument", op.name), Some(op.span.line), Some(op.span.col), None)
            })?;
            let other = eval_mesh_expr_env(&first.value, env, checked)?;
            mesh.merge_with(&other, &op.name);
        }
        "cut" => {
            let first = op.args.first().ok_or_else(|| {
                Diagnostic::error("E_PIPE_ARG", "cut() requires a tool part argument", Some(op.span.line), Some(op.span.col), None)
            })?;
            let tool = eval_mesh_expr_env(&first.value, env, checked)?;
            mesh.csg_subtract(&tool);
        }
        "intersect" => {
            let first = op.args.first().ok_or_else(|| {
                Diagnostic::error("E_PIPE_ARG", "intersect() requires a tool part argument", Some(op.span.line), Some(op.span.col), None)
            })?;
            let tool = eval_mesh_expr_env(&first.value, env, checked)?;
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
            let n = arg_f32_env(&op.args, 0, None, op.span, env)? as u32;
            let step = op
                .args
                .iter()
                .find(|a| a.name.as_deref() == Some("step"))
                .map(|a| eval_const_vec3_env(&a.value, env))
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
                    if let Ok(hex) = eval_const_str_env(&first.value, env) {
                        mat.color = parse_hex_color(&hex).map_err(|msg| {
                            Diagnostic::error("E_BAD_COLOR", msg, Some(first.span.line), Some(first.span.col), Some("Use hex format \"#rrggbb\"".to_string()))
                        })?;
                    } else if let Ok(v) = eval_const_vec3_env(&first.value, env) {
                        mat.color = v.to_array();
                    }
                }
            }
            if let Some(v) = opt_arg_f32_env(&op.args, 99, Some("metallic"), env) {
                mat.metallic = v;
            }
            if let Some(v) = opt_arg_f32_env(&op.args, 99, Some("roughness"), env) {
                mat.roughness = v;
            }
            if let Some(v) = opt_arg_f32_env(&op.args, 99, Some("emissive"), env) {
                mat.emissive = v;
            }
            if let Some(v) = opt_arg_f32_env(&op.args, 99, Some("opacity"), env) {
                mat.opacity = v;
            }
            if let Some(v) = opt_arg_f32_env(&op.args, 99, Some("clearcoat"), env) {
                mat.clearcoat = v.clamp(0.0, 1.0);
            }
            if let Some(p_arg) = op.args.iter().find(|a| a.name.as_deref() == Some("pattern")) {
                let pname = eval_const_str_env(&p_arg.value, env).unwrap_or_else(|_| match &p_arg.value {
                    Expr::Ident(s, _) => s.clone(),
                    _ => String::new(),
                });
                mat.pattern = SurfacePattern::parse(&pname).ok_or_else(|| {
                    Diagnostic::error(
                        "E_BAD_PATTERN",
                        format!("unknown surface pattern '{}'", pname),
                        Some(p_arg.span.line),
                        Some(p_arg.span.col),
                        Some("Valid patterns: solid, asphalt, grid, windows, metal, carbon, checker, concrete, hex, brick, wood, grass, water, sand, marble".to_string()),
                    )
                })?;
            }
            if let Some(v) = opt_arg_f32_env(&op.args, 99, Some("scale"), env) {
                mat.pattern_scale = v.max(0.05);
            }
            if let Some(t_arg) = op.args.iter().find(|a| a.name.as_deref() == Some("texture")) {
                let raw_path = eval_const_str_env(&t_arg.value, env)?;
                let tid = checked.load_texture_asset(&raw_path, t_arg.span)?;
                mat.texture_id = Some(tid);
                // If no explicit base tint was supplied, default to white so PNG colors stay true
                if op.args.first().map(|a| a.name.is_some()).unwrap_or(true) && !mesh.has_explicit_mat {
                    mat.color = [1.0, 1.0, 1.0];
                }
            }
            mesh.apply_material(mat);
        }
        other => {
            return Err(Diagnostic::error(
                "E_UNKNOWN_PIPE_OP",
                format!("unknown pipe operation '{}'", other),
                Some(op.span.line),
                Some(op.span.col),
                Some("Valid ops: at, layer, smooth, flat, rot, scale, bevel, add, cut, intersect, join, mirror, array, mat".to_string()),
            ));
        }
    }
    Ok(())
}

fn eval_character_rig_prop(
    v: &PropValue,
    env: &ConstEnv,
    span: Span,
    owner_name: &str,
    checked: &mut CheckedProgram,
    errors: &mut Vec<Diagnostic>,
) -> Result<(String, String), Diagnostic> {
    let mut cfg = match v {
        PropValue::Expr(Expr::Str(s, _)) | PropValue::Expr(Expr::Ident(s, _)) => {
            CharacterRigConfig::from_style(s)
        }
        PropValue::Call { name, args } if name == "character" => {
            let mut style = "adventurer".to_string();
            for (idx, arg) in args.iter().enumerate() {
                if arg.name.as_deref() == Some("style") || (arg.name.is_none() && idx == 0) {
                    if let Ok(s) = eval_const_str_env(&arg.value, env) {
                        style = s;
                    } else if let Expr::Ident(id, _) = &arg.value {
                        style = id.clone();
                    }
                }
            }
            let mut cfg = CharacterRigConfig::from_style(&style);
            for arg in args {
                let Some(k) = arg.name.as_deref() else { continue };
                match k {
                    "style" => {}
                    "primary" | "secondary" | "accent" => {
                        let s = eval_const_str_env(&arg.value, env)?;
                        let rgb = parse_hex_color(&s).map_err(|msg| {
                            Diagnostic::error(
                                "E_BAD_COLOR",
                                format!("invalid rig {} color '{}': {}", k, s, msg),
                                Some(arg.span.line),
                                Some(arg.span.col),
                                None,
                            )
                        })?;
                        match k {
                            "primary" => cfg.primary = rgb,
                            "secondary" => cfg.secondary = rgb,
                            "accent" => cfg.accent = rgb,
                            _ => {}
                        }
                    }
                    "weapon" => {
                        cfg.weapon = match &arg.value {
                            Expr::Ident(id, _) => id.clone(),
                            _ => eval_const_str_env(&arg.value, env)?,
                        };
                    }
                    "pack" => {
                        cfg.pack = match &arg.value {
                            Expr::Ident(id, _) => id.clone(),
                            _ => eval_const_str_env(&arg.value, env)?,
                        };
                    }
                    "scale" => {
                        cfg.scale = eval_const_f32_env(&arg.value, env)?.clamp(0.35, 3.0);
                    }
                    other => {
                        return Err(Diagnostic::error(
                            "E_RIG_PROP",
                            format!("unknown character rig option '{}'", other),
                            Some(arg.span.line),
                            Some(arg.span.col),
                            Some("Valid character() options: style, primary, secondary, accent, weapon, pack, scale".to_string()),
                        ));
                    }
                }
            }
            cfg
        }
        _ => {
            return Err(Diagnostic::error(
                "E_BAD_RIG",
                "rig must be `character(style, primary=..., secondary=..., accent=..., weapon=..., pack=..., scale=...)` or a style name",
                Some(span.line),
                Some(span.col),
                Some("Valid styles: adventurer, tactical, cyber, knight, mech, stylized_2d".to_string()),
            ));
        }
    };
    cfg.scale = cfg.scale.clamp(0.35, 3.0);

    let rig = CharacterRig::build(&cfg);
    let rig_name = format!("__rig_{}", owner_name);
    let combined = rig.to_combined_mesh();
    checked.rigs.insert(rig_name.clone(), rig);
    register_concrete_part(&rig_name, span, combined, checked, errors);
    Ok((rig_name.clone(), rig_name))
}

fn eval_prefab_with_env(
    id: u32,
    concrete_name: &str,
    pf: &PrefabDecl,
    env: &ConstEnv,
    checked: &mut CheckedProgram,
    errors: &mut Vec<Diagnostic>,
) -> Result<PrefabConfig, Diagnostic> {
    let mut part_name = String::new();
    let mut rig_name: Option<String> = None;
    let mut body = BodyKind::Static;
    let mut collider = ColliderKind::Auto;
    let mut trigger = false;
    let mut destructible = false;
    let mut anim = VisualAnim::None;
    let mut trail_color: Option<[f32; 3]> = None;
    let mut friction = 0.7;
    let mut restitution = 0.1;
    let mut linear_damping = 0.05;
    let mut angular_damping = 0.1;
    let mut tags = Vec::new();

    for (k, v, span) in &pf.props {
        match k.as_str() {
            "mesh" => match v {
                PropValue::Expr(Expr::Ident(n, _)) => {
                    if checked.parts.contains_key(n) {
                        part_name = n.clone();
                    } else if checked.part_templates.contains_key(n) {
                        part_name = instantiate_part_template(n, &[], env, *span, checked, errors)?;
                    } else {
                        return Err(Diagnostic::error(
                            "E_UNKNOWN_PART",
                            format!("prefab '{}' references unknown part '{}'", pf.name, n),
                            Some(span.line),
                            Some(span.col),
                            Some(format!("Define `part {} = ...` before prefab '{}'", n, pf.name)),
                        ));
                    }
                }
                PropValue::Call { name, args } => {
                    part_name = instantiate_part_template(name, args, env, *span, checked, errors)?;
                }
                _ => {
                    return Err(Diagnostic::error(
                        "E_PREFAB_MESH",
                        "prefab `mesh:` must be a part name or parameterized part call",
                        Some(span.line),
                        Some(span.col),
                        None,
                    ));
                }
            },
            "rig" => {
                let (rname, pname) =
                    eval_character_rig_prop(v, env, *span, concrete_name, checked, errors)?;
                rig_name = Some(rname);
                if part_name.is_empty() {
                    part_name = pname;
                }
            }
            "body" => match v {
                PropValue::Expr(Expr::Ident(s, _)) if s == "static" => body = BodyKind::Static,
                PropValue::Expr(Expr::Ident(s, _)) if s == "kinematic" => body = BodyKind::Kinematic,
                PropValue::Expr(Expr::Ident(s, _)) if s == "decorative" => body = BodyKind::Decorative,
                PropValue::Call { name, args } if name == "dynamic" => {
                    let mass = opt_arg_f32_env(args, 0, Some("mass"), env).unwrap_or(10.0);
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
                if let PropValue::Expr(e) = v {
                    trigger = eval_const_val(e, env)?.as_bool().unwrap_or(false);
                }
            }
            "destructible" => {
                if let PropValue::Expr(e) = v {
                    destructible = eval_const_val(e, env)?.as_bool().unwrap_or(false);
                }
            }
            "anim" => match v {
                PropValue::Expr(Expr::Str(s, _)) | PropValue::Expr(Expr::Ident(s, _)) => {
                    anim = match s.to_ascii_lowercase().as_str() {
                        "none" => VisualAnim::None,
                        "spin" => VisualAnim::Spin { deg_per_sec: 90.0 },
                        "bob" => VisualAnim::Bob { amp: 0.22, hz: 2.2 },
                        "spin_bob" | "float" => VisualAnim::SpinBob {
                            deg_per_sec: 90.0,
                            amp: 0.22,
                            hz: 2.2,
                        },
                        "pulse" => VisualAnim::Pulse { amp: 0.12, hz: 3.0 },
                        other => {
                            return Err(Diagnostic::error(
                                "E_BAD_ANIM",
                                format!("unknown prefab anim '{}'", other),
                                Some(span.line),
                                Some(span.col),
                                Some("Valid anims: spin, bob, spin_bob, pulse, none (or spin(deg), bob(amp, hz), spin_bob(deg, amp, hz), pulse(amp, hz))".to_string()),
                            ));
                        }
                    };
                }
                PropValue::Call { name, args } => {
                    anim = match name.to_ascii_lowercase().as_str() {
                        "spin" => VisualAnim::Spin {
                            deg_per_sec: opt_arg_f32_env(args, 0, Some("speed"), env).unwrap_or(90.0),
                        },
                        "bob" => VisualAnim::Bob {
                            amp: opt_arg_f32_env(args, 0, Some("amp"), env).unwrap_or(0.22),
                            hz: opt_arg_f32_env(args, 1, Some("hz"), env).unwrap_or(2.2),
                        },
                        "spin_bob" | "float" => VisualAnim::SpinBob {
                            deg_per_sec: opt_arg_f32_env(args, 0, Some("speed"), env).unwrap_or(90.0),
                            amp: opt_arg_f32_env(args, 1, Some("amp"), env).unwrap_or(0.22),
                            hz: opt_arg_f32_env(args, 2, Some("hz"), env).unwrap_or(2.2),
                        },
                        "pulse" => VisualAnim::Pulse {
                            amp: opt_arg_f32_env(args, 0, Some("amp"), env).unwrap_or(0.12),
                            hz: opt_arg_f32_env(args, 1, Some("hz"), env).unwrap_or(3.0),
                        },
                        other => {
                            return Err(Diagnostic::error(
                                "E_BAD_ANIM",
                                format!("unknown prefab anim '{}'", other),
                                Some(span.line),
                                Some(span.col),
                                Some("Valid anims: spin(...), bob(...), spin_bob(...), pulse(...)".to_string()),
                            ));
                        }
                    };
                }
                _ => {
                    return Err(Diagnostic::error(
                        "E_BAD_ANIM",
                        "prefab `anim:` must be an anim name or call like `spin(90.0)` or `spin_bob`",
                        Some(span.line),
                        Some(span.col),
                        None,
                    ));
                }
            },
            "trail" => {
                if let PropValue::Expr(e) = v {
                    let val = eval_const_val(e, env)?;
                    if let ConstVal::Str(s) = val {
                        match vsdbox_geom::parse_hex_color(&s) {
                            Ok(rgb) => trail_color = Some(rgb),
                            Err(msg) => {
                                return Err(Diagnostic::error(
                                    "E_BAD_COLOR",
                                    format!("invalid prefab trail color '{}': {}", s, msg),
                                    Some(span.line),
                                    Some(span.col),
                                    None,
                                ));
                            }
                        }
                    }
                }
            }
            "friction" => {
                if let PropValue::Expr(e) = v {
                    friction = eval_const_f32_env(e, env)?;
                }
            }
            "restitution" => {
                if let PropValue::Expr(e) = v {
                    restitution = eval_const_f32_env(e, env)?;
                }
            }
            "linear_damping" => {
                if let PropValue::Expr(e) = v {
                    linear_damping = eval_const_f32_env(e, env)?;
                }
            }
            "angular_damping" => {
                if let PropValue::Expr(e) = v {
                    angular_damping = eval_const_f32_env(e, env)?;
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

    if destructible && !tags.iter().any(|t| t == "destructible") {
        checked.intern_string("destructible");
        tags.push("destructible".to_string());
    }

    if part_name.is_empty() {
        return Err(Diagnostic::error(
            "E_PREFAB_NO_MESH",
            format!("prefab '{}' is missing required `mesh:` or `rig:` property", pf.name),
            Some(pf.span.line),
            Some(pf.span.col),
            None,
        ));
    }

    Ok(PrefabConfig {
        id,
        name: concrete_name.to_string(),
        part_name,
        rig_name,
        body,
        collider,
        trigger,
        destructible,
        anim,
        trail_color,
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
    checked: &mut CheckedProgram,
    errors: &mut Vec<Diagnostic>,
) -> Result<PlayerConfig, Diagnostic> {
    let empty_env: ConstEnv = HashMap::new();
    let mut mode = PlayerMode::Fps;
    let mut spawn = Vec3::new(0.0, 1.1, 0.0);
    let mut speed = 7.0;
    let mut jump = 6.5;
    let mut height = 1.8;
    let mut radius = 0.35;
    let mut mesh_part: Option<String> = None;
    let mut rig_name: Option<String> = None;
    let mut crosshair_override: Option<bool> = None;

    for (k, v, span) in &pl.props {
        match k.as_str() {
            "mode" => match v {
                PropValue::Expr(Expr::Ident(s, _)) if s == "fps" => mode = PlayerMode::Fps,
                PropValue::Expr(Expr::Ident(s, _)) if s == "tps" => mode = PlayerMode::Tps,
                PropValue::Expr(Expr::Ident(s, _)) if s == "side2d" => mode = PlayerMode::Side2D,
                PropValue::Expr(Expr::Ident(s, _)) if s == "topdown2d" => mode = PlayerMode::TopDown2D,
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
                    let Some(&tid) = checked.entity_ids.get(&target_name) else {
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
                    return Err(Diagnostic::error("E_PLAYER_MODE", "mode must be fps, tps, side2d, topdown2d, or vehicle(target=...)", Some(span.line), Some(span.col), None));
                }
            },
            "mesh" => {
                if let PropValue::Expr(Expr::Ident(n, _)) = v {
                    if !checked.parts.contains_key(n) {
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
            "rig" => {
                let (rname, pname) = eval_character_rig_prop(
                    v,
                    &empty_env,
                    *span,
                    &format!("player_{}", pl.name),
                    checked,
                    errors,
                )?;
                rig_name = Some(rname);
                if mesh_part.is_none() {
                    mesh_part = Some(pname);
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
            "crosshair" => {
                if let PropValue::Expr(e) = v {
                    crosshair_override = eval_const_val(e, &empty_env)?.as_bool();
                }
            }
            _ => {}
        }
    }

    let bound_id = match mode {
        PlayerMode::Vehicle { target_entity_id } => target_entity_id,
        _ => entity_id,
    };
    let crosshair = crosshair_override.unwrap_or(matches!(mode, PlayerMode::Fps));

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
        rig_name,
        crosshair,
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

fn eval_camera(
    c: &CameraDecl,
    entity_ids: &HashMap<String, u32>,
) -> Result<CameraConfig, Diagnostic> {
    let mut at = Vec3::new(10.0, 10.0, 10.0);
    let mut look = Vec3::ZERO;
    let mut fov = 55.0;
    let mut ortho: Option<f32> = None;
    let mut follow: Option<u32> = None;
    let mut offset: Option<Vec3> = None;
    let mut smooth: Option<f32> = None;
    for (k, v, span) in &c.props {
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
            "ortho" => {
                if let PropValue::Expr(e) = v {
                    let h = eval_const_f32(e)?;
                    if h <= 0.1 {
                        return Err(Diagnostic::error(
                            "E_CAMERA_ORTHO",
                            "camera `ortho` height must be > 0.1 meters",
                            Some(span.line),
                            Some(span.col),
                            Some("Example: `ortho: 12.0`".to_string()),
                        ));
                    }
                    ortho = Some(h);
                }
            }
            "follow" => {
                if let PropValue::Expr(Expr::Ident(n, _)) = v {
                    let Some(&eid) = entity_ids.get(n) else {
                        return Err(Diagnostic::error(
                            "E_UNKNOWN_ENTITY",
                            format!("camera '{}' follow target '{}' does not exist", c.name, n),
                            Some(span.line),
                            Some(span.col),
                            None,
                        ));
                    };
                    follow = Some(eid);
                }
            }
            "offset" => {
                if let PropValue::Expr(e) = v {
                    offset = Some(eval_const_vec3(e)?);
                }
            }
            "smooth" => {
                if let PropValue::Expr(e) = v {
                    smooth = Some(eval_const_f32(e)?.clamp(0.5, 60.0));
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
        ortho,
        follow,
        offset,
        smooth,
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
                        "look" => Err(Diagnostic::error("E_UNKNOWN_INPUT_FIELD", "unknown input field 'look': use `inp.look_yaw` / `inp.look_pitch` (f32, radians)".to_string(), Some(span.line), Some(span.col), None)),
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
                "explode" => Ok(TypeExpr::I32),
                "count_in_radius" => Ok(TypeExpr::I32),
                "find_in_radius" => Ok(TypeExpr::Opt(Box::new(TypeExpr::Entity))),
                "vfx" | "camera_shake" | "floating_text" | "hitstop" | "sfx" | "play_anim" | "set_healthbar" | "move_towards" | "steer_avoid" | "set_sky" | "set_weather" | "music" | "dialogue" | "toast" => Ok(TypeExpr::Unit),
                "has_tag" | "has_los" => Ok(TypeExpr::Bool),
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
