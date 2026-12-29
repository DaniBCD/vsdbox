use crate::ast::*;
use crate::checker::{ast_type_of_list_elem, ast_type_of_slot, CheckedProgram};
use crate::ir::*;
use std::collections::HashMap;
use vsdbox_abi::{abi_codes, mem_layout, Diagnostic};
use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection, ImportSection,
    Instruction, MemArg, MemArgTarget, MemorySection, MemoryType, Module, TypeSection, ValType,
};

// Host import function indices
const IMP_FAIL: u32 = 0;
const IMP_POS: u32 = 1;
const IMP_VEL: u32 = 2;
const IMP_SET_POS: u32 = 3;
const IMP_SET_VEL: u32 = 4;
const IMP_APPLY_FORCE: u32 = 5;
const IMP_APPLY_IMPULSE: u32 = 6;
const IMP_SET_GRAVITY: u32 = 7;
const IMP_SET_WHEEL_DRIVE: u32 = 8;
const IMP_SPAWN: u32 = 9;
const IMP_DESPAWN: u32 = 10;
const IMP_HAS_TAG: u32 = 11;
const IMP_RAND_F32: u32 = 12;
const IMP_ROT: u32 = 13;
const IMP_SET_ROT: u32 = 14;
const IMP_RAYCAST: u32 = 15;
const IMP_SIN: u32 = 16;
const IMP_COS: u32 = 17;
const IMP_ATAN2: u32 = 18;
const IMP_LOAD_GROUP: u32 = 19;
const IMP_UNLOAD_GROUP: u32 = 20;
const IMP_EXPLODE: u32 = 21;
const IMP_COUNT_IN_RADIUS: u32 = 22;
const IMP_FIND_IN_RADIUS: u32 = 23;
const IMP_VFX: u32 = 24;
const IMP_CAMERA_SHAKE: u32 = 25;
const IMP_FLOATING_TEXT: u32 = 26;
const IMP_HITSTOP: u32 = 27;
const IMP_SFX: u32 = 28;
const IMP_PLAY_ANIM: u32 = 29;
const IMP_SET_HEALTHBAR: u32 = 30;
const IMP_HAS_LOS: u32 = 31;
const IMP_MOVE_TOWARDS: u32 = 32;
const IMP_STEER_AVOID: u32 = 33;
const IMP_SET_SKY: u32 = 34;
const IMP_SET_WEATHER: u32 = 35;
const IMP_MUSIC: u32 = 36;
const IMP_DIALOGUE: u32 = 37;
const IMP_TOAST: u32 = 38;
const NUM_IMPORTS: u32 = 39;

#[derive(Debug, Clone)]
enum LocalBinding {
    Scalar(u32, TypeExpr),
    Vec3(u32, u32, u32),
    Hit {
        entity: u32,
        dist: u32,
        px: u32,
        py: u32,
        pz: u32,
        nx: u32,
        ny: u32,
        nz: u32,
    },
    InputParam,
}

struct FnBuilder<'a> {
    checked: &'a CheckedProgram,
    user_fn_indices: &'a HashMap<String, u32>,
    locals_types: Vec<ValType>,
    param_count: u32,
    bindings: HashMap<String, LocalBinding>,
    insns: Vec<Instruction<'static>>,
    contracts: &'a mut Vec<ContractMeta>,
    loop_break_depth: Option<u32>,
    cur_depth: u32,
    returns_abi_ok: bool,
}

impl<'a> FnBuilder<'a> {
    fn new(
        checked: &'a CheckedProgram,
        user_fn_indices: &'a HashMap<String, u32>,
        param_count: u32,
        contracts: &'a mut Vec<ContractMeta>,
    ) -> Self {
        Self {
            checked,
            user_fn_indices,
            locals_types: Vec::new(),
            param_count,
            bindings: HashMap::new(),
            insns: Vec::new(),
            contracts,
            loop_break_depth: None,
            cur_depth: 0,
            returns_abi_ok: false,
        }
    }

    fn alloc_local(&mut self, vt: ValType) -> u32 {
        let idx = self.param_count + self.locals_types.len() as u32;
        self.locals_types.push(vt);
        idx
    }

    fn alloc_vec3_locals(&mut self) -> (u32, u32, u32) {
        (
            self.alloc_local(ValType::F32),
            self.alloc_local(ValType::F32),
            self.alloc_local(ValType::F32),
        )
    }

    fn mem_arg(offset: u64) -> MemArg {
        MemArg {
            offset,
            align: 2,
            target: MemArgTarget::Memory(0),
            ordering: None,
        }
    }

    fn emit_block(&mut self, block: &Block, want_tail: bool) -> Result<Option<TypeExpr>, Diagnostic> {
        let saved = self.bindings.clone();
        for stmt in &block.stmts {
            self.emit_stmt(stmt)?;
        }
        let res = if let Some(tail) = &block.tail {
            if want_tail {
                let ty = self.emit_expr(tail)?;
                Some(ty)
            } else {
                let ty = self.emit_expr(tail)?;
                self.drop_type(&ty);
                None
            }
        } else {
            None
        };
        self.bindings = saved;
        Ok(res)
    }

    fn drop_type(&mut self, ty: &TypeExpr) {
        match ty {
            TypeExpr::Unit => {}
            TypeExpr::Vec3 => {
                self.insns.push(Instruction::Drop);
                self.insns.push(Instruction::Drop);
                self.insns.push(Instruction::Drop);
            }
            _ => {
                self.insns.push(Instruction::Drop);
            }
        }
    }

    fn emit_stmt(&mut self, stmt: &Stmt) -> Result<(), Diagnostic> {
        match stmt {
            Stmt::Let { name, value, .. } => {
                let ty = self.emit_expr(value)?;
                match ty {
                    TypeExpr::Vec3 => {
                        let (lx, ly, lz) = self.alloc_vec3_locals();
                        self.insns.push(Instruction::LocalSet(lz));
                        self.insns.push(Instruction::LocalSet(ly));
                        self.insns.push(Instruction::LocalSet(lx));
                        self.bindings.insert(name.clone(), LocalBinding::Vec3(lx, ly, lz));
                    }
                    other => {
                        let l = self.alloc_local(val_type_of(&other));
                        self.insns.push(Instruction::LocalSet(l));
                        self.bindings.insert(name.clone(), LocalBinding::Scalar(l, other));
                    }
                }
            }
            Stmt::Assign { target, value, span } => {
                let ty = self.emit_expr(value)?;
                match target {
                    AssignTarget::Var(v) => match self.bindings.get(v).cloned() {
                        Some(LocalBinding::Scalar(l, _)) => {
                            self.insns.push(Instruction::LocalSet(l));
                        }
                        Some(LocalBinding::Vec3(lx, ly, lz)) => {
                            self.insns.push(Instruction::LocalSet(lz));
                            self.insns.push(Instruction::LocalSet(ly));
                            self.insns.push(Instruction::LocalSet(lx));
                        }
                        _ => {
                            return Err(Diagnostic::error("E_CODEGEN_ASSIGN", format!("cannot assign '{}'", v), Some(span.line), Some(span.col), None));
                        }
                    },
                    AssignTarget::Field { object, field } if object == "state" => {
                        let &idx = self.checked.state_index.get(field).ok_or_else(|| {
                            Diagnostic::error("E_CODEGEN_STATE", format!("unknown state field '{}'", field), Some(span.line), Some(span.col), None)
                        })?;
                        let slot = &self.checked.state_slots[idx];
                        match slot.ty {
                            StateSlotType::Vec3 => {
                                let (tx, ty_l, tz) = self.alloc_vec3_locals();
                                self.insns.push(Instruction::LocalSet(tz));
                                self.insns.push(Instruction::LocalSet(ty_l));
                                self.insns.push(Instruction::LocalSet(tx));
                                for (k, loc) in [tx, ty_l, tz].iter().enumerate() {
                                    self.insns.push(Instruction::I32Const(slot.offset as i32 + (k as i32) * 4));
                                    self.insns.push(Instruction::LocalGet(*loc));
                                    self.insns.push(Instruction::F32Store(Self::mem_arg(0)));
                                }
                            }
                            StateSlotType::F32 => {
                                let tmp = self.alloc_local(ValType::F32);
                                self.insns.push(Instruction::LocalSet(tmp));
                                self.insns.push(Instruction::I32Const(slot.offset as i32));
                                self.insns.push(Instruction::LocalGet(tmp));
                                self.insns.push(Instruction::F32Store(Self::mem_arg(0)));
                            }
                            _ => {
                                let tmp = self.alloc_local(ValType::I32);
                                self.insns.push(Instruction::LocalSet(tmp));
                                self.insns.push(Instruction::I32Const(slot.offset as i32));
                                self.insns.push(Instruction::LocalGet(tmp));
                                self.insns.push(Instruction::I32Store(Self::mem_arg(0)));
                            }
                        }
                        let _ = ty;
                    }
                    _ => {
                        return Err(Diagnostic::error("E_CODEGEN_ASSIGN", "unsupported assignment target", Some(span.line), Some(span.col), None));
                    }
                }
            }
            Stmt::If { cond, then_block, else_block, .. } => {
                self.emit_expr(cond)?;
                self.insns.push(Instruction::If(BlockType::Empty));
                self.cur_depth += 1;
                self.emit_block(then_block, false)?;
                if let Some(eb) = else_block {
                    self.insns.push(Instruction::Else);
                    self.emit_block(eb, false)?;
                }
                self.cur_depth -= 1;
                self.insns.push(Instruction::End);
            }
            Stmt::IfLet { name, value, then_block, else_block, .. } => {
                let vt = self.emit_expr(value)?;
                let inner_ty = match vt {
                    TypeExpr::Opt(inner) => *inner,
                    other => other,
                };
                if inner_ty == TypeExpr::Hit {
                    // raycast returns 1 on hit (with Hit fields staged at RAY_HIT_BASE), 0 on miss
                    self.insns.push(Instruction::If(BlockType::Empty));
                    self.cur_depth += 1;
                    let base = mem_layout::RAY_HIT_BASE as i32;
                    let entity = self.alloc_local(ValType::I32);
                    let dist = self.alloc_local(ValType::F32);
                    let (px, py, pz) = self.alloc_vec3_locals();
                    let (nx, ny, nz) = self.alloc_vec3_locals();
                    self.insns.push(Instruction::I32Const(base));
                    self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                    self.insns.push(Instruction::LocalSet(entity));
                    for (k, loc) in [dist, px, py, pz, nx, ny, nz].iter().enumerate() {
                        self.insns.push(Instruction::I32Const(base + 4 + (k as i32) * 4));
                        self.insns.push(Instruction::F32Load(Self::mem_arg(0)));
                        self.insns.push(Instruction::LocalSet(*loc));
                    }
                    let saved = self.bindings.clone();
                    self.bindings.insert(
                        name.clone(),
                        LocalBinding::Hit { entity, dist, px, py, pz, nx, ny, nz },
                    );
                    self.emit_block(then_block, false)?;
                    self.bindings = saved;
                    if let Some(eb) = else_block {
                        self.insns.push(Instruction::Else);
                        self.emit_block(eb, false)?;
                    }
                    self.cur_depth -= 1;
                    self.insns.push(Instruction::End);
                } else {
                    // opt<entity> is i32 where 0 == none, >0 == some(id)
                    let loc = self.alloc_local(ValType::I32);
                    self.insns.push(Instruction::LocalTee(loc));
                    self.insns.push(Instruction::I32Const(0));
                    self.insns.push(Instruction::I32Ne);
                    self.insns.push(Instruction::If(BlockType::Empty));
                    self.cur_depth += 1;
                    let saved = self.bindings.clone();
                    self.bindings.insert(name.clone(), LocalBinding::Scalar(loc, inner_ty));
                    self.emit_block(then_block, false)?;
                    self.bindings = saved;
                    if let Some(eb) = else_block {
                        self.insns.push(Instruction::Else);
                        self.emit_block(eb, false)?;
                    }
                    self.cur_depth -= 1;
                    self.insns.push(Instruction::End);
                }
            }
            Stmt::ForRange { var, start, end, body, .. } => {
                let iter_loc = self.alloc_local(ValType::I32);
                self.insns.push(Instruction::I32Const(*start));
                self.insns.push(Instruction::LocalSet(iter_loc));

                self.insns.push(Instruction::Block(BlockType::Empty)); // break target
                self.cur_depth += 1;
                let prev_break = self.loop_break_depth;
                self.loop_break_depth = Some(self.cur_depth);

                self.insns.push(Instruction::Loop(BlockType::Empty));
                self.cur_depth += 1;

                // Exit when iter >= end
                self.insns.push(Instruction::LocalGet(iter_loc));
                self.insns.push(Instruction::I32Const(*end));
                self.insns.push(Instruction::I32GeS);
                self.insns.push(Instruction::BrIf(1));

                let saved = self.bindings.clone();
                self.bindings.insert(var.clone(), LocalBinding::Scalar(iter_loc, TypeExpr::I32));
                self.emit_block(body, false)?;
                self.bindings = saved;

                // iter += 1
                self.insns.push(Instruction::LocalGet(iter_loc));
                self.insns.push(Instruction::I32Const(1));
                self.insns.push(Instruction::I32Add);
                self.insns.push(Instruction::LocalSet(iter_loc));
                self.insns.push(Instruction::Br(0));

                self.cur_depth -= 1;
                self.insns.push(Instruction::End); // end loop
                self.loop_break_depth = prev_break;
                self.cur_depth -= 1;
                self.insns.push(Instruction::End); // end block
            }
            Stmt::ForEach { var, list_field, body, span } => {
                let &slot_idx = self.checked.state_index.get(list_field).ok_or_else(|| {
                    Diagnostic::error("E_CODEGEN_LIST", format!("unknown list '{}'", list_field), Some(span.line), Some(span.col), None)
                })?;
                let slot = &self.checked.state_slots[slot_idx];
                let StateSlotType::List(elem, cap) = slot.ty else {
                    return Err(Diagnostic::error("E_CODEGEN_LIST", format!("'{}' is not a list", list_field), Some(span.line), Some(span.col), None));
                };
                let base = slot.offset as i32;
                let elem_bytes = elem.byte_size() as i32;

                let idx_loc = self.alloc_local(ValType::I32);
                let len_loc = self.alloc_local(ValType::I32);
                let addr_loc = self.alloc_local(ValType::I32);

                // len = min(mem[base], cap)
                self.insns.push(Instruction::I32Const(base));
                self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                self.insns.push(Instruction::LocalTee(len_loc));
                self.insns.push(Instruction::I32Const(cap as i32));
                self.insns.push(Instruction::LocalGet(len_loc));
                self.insns.push(Instruction::I32Const(cap as i32));
                self.insns.push(Instruction::I32LtS);
                self.insns.push(Instruction::Select);
                self.insns.push(Instruction::LocalSet(len_loc));

                self.insns.push(Instruction::I32Const(0));
                self.insns.push(Instruction::LocalSet(idx_loc));

                self.insns.push(Instruction::Block(BlockType::Empty));
                self.cur_depth += 1;
                let prev_break = self.loop_break_depth;
                self.loop_break_depth = Some(self.cur_depth);

                self.insns.push(Instruction::Loop(BlockType::Empty));
                self.cur_depth += 1;

                // Exit when idx >= len
                self.insns.push(Instruction::LocalGet(idx_loc));
                self.insns.push(Instruction::LocalGet(len_loc));
                self.insns.push(Instruction::I32GeS);
                self.insns.push(Instruction::BrIf(1));

                // addr = base + 4 + idx * elem_bytes
                self.insns.push(Instruction::I32Const(base + 4));
                self.insns.push(Instruction::LocalGet(idx_loc));
                self.insns.push(Instruction::I32Const(elem_bytes));
                self.insns.push(Instruction::I32Mul);
                self.insns.push(Instruction::I32Add);
                self.insns.push(Instruction::LocalSet(addr_loc));

                let saved = self.bindings.clone();
                match elem {
                    ListElemType::Vec3 => {
                        let (lx, ly, lz) = self.alloc_vec3_locals();
                        for (k, loc) in [lx, ly, lz].iter().enumerate() {
                            self.insns.push(Instruction::LocalGet(addr_loc));
                            self.insns.push(Instruction::F32Load(Self::mem_arg((k as u64) * 4)));
                            self.insns.push(Instruction::LocalSet(*loc));
                        }
                        self.bindings.insert(var.clone(), LocalBinding::Vec3(lx, ly, lz));
                    }
                    ListElemType::F32 => {
                        let loc = self.alloc_local(ValType::F32);
                        self.insns.push(Instruction::LocalGet(addr_loc));
                        self.insns.push(Instruction::F32Load(Self::mem_arg(0)));
                        self.insns.push(Instruction::LocalSet(loc));
                        self.bindings.insert(var.clone(), LocalBinding::Scalar(loc, TypeExpr::F32));
                    }
                    _ => {
                        let loc = self.alloc_local(ValType::I32);
                        self.insns.push(Instruction::LocalGet(addr_loc));
                        self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                        self.insns.push(Instruction::LocalSet(loc));
                        self.bindings.insert(var.clone(), LocalBinding::Scalar(loc, ast_type_of_list_elem(elem)));
                    }
                }
                self.emit_block(body, false)?;
                self.bindings = saved;

                // idx += 1
                self.insns.push(Instruction::LocalGet(idx_loc));
                self.insns.push(Instruction::I32Const(1));
                self.insns.push(Instruction::I32Add);
                self.insns.push(Instruction::LocalSet(idx_loc));
                self.insns.push(Instruction::Br(0));

                self.cur_depth -= 1;
                self.insns.push(Instruction::End);
                self.loop_break_depth = prev_break;
                self.cur_depth -= 1;
                self.insns.push(Instruction::End);
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    self.emit_expr(v)?;
                } else if self.returns_abi_ok {
                    self.insns.push(Instruction::I32Const(abi_codes::OK));
                }
                self.insns.push(Instruction::Return);
            }
            Stmt::Break { span } => {
                if let Some(bd) = self.loop_break_depth {
                    let rel = self.cur_depth - bd;
                    self.insns.push(Instruction::Br(rel));
                } else {
                    return Err(Diagnostic::error("E_BAD_BREAK", "`break` used outside of loop", Some(span.line), Some(span.col), None));
                }
            }
            Stmt::Expr { expr, .. } => {
                let ty = self.emit_expr(expr)?;
                self.drop_type(&ty);
            }
        }
        Ok(())
    }

    fn emit_expr(&mut self, expr: &Expr) -> Result<TypeExpr, Diagnostic> {
        match expr {
            Expr::Int(v, _) => {
                self.insns.push(Instruction::I32Const(*v));
                Ok(TypeExpr::I32)
            }
            Expr::Float(v, _) => {
                self.insns.push(Instruction::F32Const((*v).into()));
                Ok(TypeExpr::F32)
            }
            Expr::Bool(b, _) => {
                self.insns.push(Instruction::I32Const(if *b { 1 } else { 0 }));
                Ok(TypeExpr::Bool)
            }
            Expr::Str(s, _) => {
                let id = *self.checked.string_ids.get(s).unwrap_or(&0);
                self.insns.push(Instruction::I32Const(id));
                Ok(TypeExpr::Str)
            }
            Expr::EmptyList(span) => Err(Diagnostic::error(
                "E_CODEGEN_EMPTY_LIST",
                "`[]` is only valid as a state default",
                Some(span.line),
                Some(span.col),
                None,
            )),
            Expr::Vec3(x, y, z, _) => {
                self.emit_as_f32(x)?;
                self.emit_as_f32(y)?;
                self.emit_as_f32(z)?;
                Ok(TypeExpr::Vec3)
            }
            Expr::Ident(name, span) => {
                if let Some(binding) = self.bindings.get(name).cloned() {
                    return match binding {
                        LocalBinding::Scalar(loc, ty) => {
                            self.insns.push(Instruction::LocalGet(loc));
                            Ok(ty)
                        }
                        LocalBinding::Vec3(lx, ly, lz) => {
                            self.insns.push(Instruction::LocalGet(lx));
                            self.insns.push(Instruction::LocalGet(ly));
                            self.insns.push(Instruction::LocalGet(lz));
                            Ok(TypeExpr::Vec3)
                        }
                        LocalBinding::Hit { .. } => Ok(TypeExpr::Hit),
                        LocalBinding::InputParam => Ok(TypeExpr::Unit),
                    };
                }
                if let Some(&id) = self.checked.entity_ids.get(name) {
                    self.insns.push(Instruction::I32Const(id as i32));
                    return Ok(TypeExpr::Entity);
                }
                if let Some(&id) = self.checked.joint_ids.get(name) {
                    self.insns.push(Instruction::I32Const(id as i32));
                    return Ok(TypeExpr::Entity);
                }
                if let Some(&id) = self.checked.prefab_ids.get(name) {
                    self.insns.push(Instruction::I32Const(id as i32));
                    return Ok(TypeExpr::Entity);
                }
                Err(Diagnostic::error("E_CODEGEN_IDENT", format!("unresolved ident '{}'", name), Some(span.line), Some(span.col), None))
            }
            Expr::Unary { op, expr, .. } => {
                let ty = self.emit_expr(expr)?;
                match (op, &ty) {
                    (UnaryOp::Neg, TypeExpr::F32) => {
                        self.insns.push(Instruction::F32Neg);
                        Ok(TypeExpr::F32)
                    }
                    (UnaryOp::Neg, TypeExpr::I32) => {
                        let tmp = self.alloc_local(ValType::I32);
                        self.insns.push(Instruction::LocalSet(tmp));
                        self.insns.push(Instruction::I32Const(0));
                        self.insns.push(Instruction::LocalGet(tmp));
                        self.insns.push(Instruction::I32Sub);
                        Ok(TypeExpr::I32)
                    }
                    (UnaryOp::Neg, TypeExpr::Vec3) => {
                        let (lx, ly, lz) = self.alloc_vec3_locals();
                        self.insns.push(Instruction::LocalSet(lz));
                        self.insns.push(Instruction::LocalSet(ly));
                        self.insns.push(Instruction::LocalSet(lx));
                        self.insns.push(Instruction::LocalGet(lx));
                        self.insns.push(Instruction::F32Neg);
                        self.insns.push(Instruction::LocalGet(ly));
                        self.insns.push(Instruction::F32Neg);
                        self.insns.push(Instruction::LocalGet(lz));
                        self.insns.push(Instruction::F32Neg);
                        Ok(TypeExpr::Vec3)
                    }
                    (UnaryOp::Not, TypeExpr::Bool) => {
                        self.insns.push(Instruction::I32Eqz);
                        Ok(TypeExpr::Bool)
                    }
                    _ => Ok(ty),
                }
            }
            Expr::Binary { op, left, right, .. } => {
                // Short-circuit && and ||
                if matches!(op, BinOp::And) {
                    self.emit_expr(left)?;
                    self.insns.push(Instruction::If(BlockType::Result(ValType::I32)));
                    self.cur_depth += 1;
                    self.emit_expr(right)?;
                    self.insns.push(Instruction::Else);
                    self.insns.push(Instruction::I32Const(0));
                    self.cur_depth -= 1;
                    self.insns.push(Instruction::End);
                    return Ok(TypeExpr::Bool);
                }
                if matches!(op, BinOp::Or) {
                    self.emit_expr(left)?;
                    self.insns.push(Instruction::If(BlockType::Result(ValType::I32)));
                    self.cur_depth += 1;
                    self.insns.push(Instruction::I32Const(1));
                    self.insns.push(Instruction::Else);
                    self.emit_expr(right)?;
                    self.cur_depth -= 1;
                    self.insns.push(Instruction::End);
                    return Ok(TypeExpr::Bool);
                }

                let lt = self.emit_expr(left)?;
                // Handle Vec3 binary ops
                if lt == TypeExpr::Vec3 {
                    let (ax, ay, az) = self.alloc_vec3_locals();
                    self.insns.push(Instruction::LocalSet(az));
                    self.insns.push(Instruction::LocalSet(ay));
                    self.insns.push(Instruction::LocalSet(ax));
                    let rt = self.emit_expr(right)?;
                    if rt == TypeExpr::Vec3 {
                        let (bx, by, bz) = self.alloc_vec3_locals();
                        self.insns.push(Instruction::LocalSet(bz));
                        self.insns.push(Instruction::LocalSet(by));
                        self.insns.push(Instruction::LocalSet(bx));
                        for (a, b) in [(ax, bx), (ay, by), (az, bz)] {
                            self.insns.push(Instruction::LocalGet(a));
                            self.insns.push(Instruction::LocalGet(b));
                            self.insns.push(match op {
                                BinOp::Sub => Instruction::F32Sub,
                                _ => Instruction::F32Add,
                            });
                        }
                        return Ok(TypeExpr::Vec3);
                    } else {
                        // Vec3 * f32
                        let s = self.alloc_local(ValType::F32);
                        self.insns.push(Instruction::LocalSet(s));
                        for a in [ax, ay, az] {
                            self.insns.push(Instruction::LocalGet(a));
                            self.insns.push(Instruction::LocalGet(s));
                            self.insns.push(Instruction::F32Mul);
                        }
                        return Ok(TypeExpr::Vec3);
                    }
                }

                let rt = self.emit_expr(right)?;
                if rt == TypeExpr::Vec3 && lt == TypeExpr::F32 && matches!(op, BinOp::Mul) {
                    let (bx, by, bz) = self.alloc_vec3_locals();
                    let s = self.alloc_local(ValType::F32);
                    self.insns.push(Instruction::LocalSet(bz));
                    self.insns.push(Instruction::LocalSet(by));
                    self.insns.push(Instruction::LocalSet(bx));
                    self.insns.push(Instruction::LocalSet(s));
                    for b in [bx, by, bz] {
                        self.insns.push(Instruction::LocalGet(s));
                        self.insns.push(Instruction::LocalGet(b));
                        self.insns.push(Instruction::F32Mul);
                    }
                    return Ok(TypeExpr::Vec3);
                }

                let is_f32 = lt == TypeExpr::F32;
                let res_ty = match op {
                    BinOp::Add => {
                        self.insns.push(if is_f32 { Instruction::F32Add } else { Instruction::I32Add });
                        lt
                    }
                    BinOp::Sub => {
                        self.insns.push(if is_f32 { Instruction::F32Sub } else { Instruction::I32Sub });
                        lt
                    }
                    BinOp::Mul => {
                        self.insns.push(if is_f32 { Instruction::F32Mul } else { Instruction::I32Mul });
                        lt
                    }
                    BinOp::Div => {
                        self.insns.push(if is_f32 { Instruction::F32Div } else { Instruction::I32DivS });
                        lt
                    }
                    BinOp::Rem => {
                        self.insns.push(Instruction::I32RemS);
                        lt
                    }
                    BinOp::Eq => {
                        self.insns.push(if is_f32 { Instruction::F32Eq } else { Instruction::I32Eq });
                        TypeExpr::Bool
                    }
                    BinOp::NotEq => {
                        self.insns.push(if is_f32 { Instruction::F32Ne } else { Instruction::I32Ne });
                        TypeExpr::Bool
                    }
                    BinOp::Lt => {
                        self.insns.push(if is_f32 { Instruction::F32Lt } else { Instruction::I32LtS });
                        TypeExpr::Bool
                    }
                    BinOp::LtEq => {
                        self.insns.push(if is_f32 { Instruction::F32Le } else { Instruction::I32LeS });
                        TypeExpr::Bool
                    }
                    BinOp::Gt => {
                        self.insns.push(if is_f32 { Instruction::F32Gt } else { Instruction::I32GtS });
                        TypeExpr::Bool
                    }
                    BinOp::GtEq => {
                        self.insns.push(if is_f32 { Instruction::F32Ge } else { Instruction::I32GeS });
                        TypeExpr::Bool
                    }
                    BinOp::And | BinOp::Or => unreachable!(),
                };
                Ok(res_ty)
            }
            Expr::Field { object, field, span } => {
                if let Expr::Ident(obj_name, _) = object.as_ref() {
                    if obj_name == "state" {
                        let &idx = self.checked.state_index.get(field).ok_or_else(|| {
                            Diagnostic::error("E_CODEGEN_STATE", format!("unknown state field '{}'", field), Some(span.line), Some(span.col), None)
                        })?;
                        let slot = &self.checked.state_slots[idx];
                        match slot.ty {
                            StateSlotType::Vec3 => {
                                for k in 0..3 {
                                    self.insns.push(Instruction::I32Const(slot.offset as i32 + k * 4));
                                    self.insns.push(Instruction::F32Load(Self::mem_arg(0)));
                                }
                            }
                            StateSlotType::F32 => {
                                self.insns.push(Instruction::I32Const(slot.offset as i32));
                                self.insns.push(Instruction::F32Load(Self::mem_arg(0)));
                            }
                            StateSlotType::List(_, _) => {
                                // Handled via Expr::MethodCall on state.<list>
                            }
                            _ => {
                                self.insns.push(Instruction::I32Const(slot.offset as i32));
                                self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                            }
                        }
                        return Ok(ast_type_of_slot(slot.ty));
                    }
                    if let Some(LocalBinding::Hit { entity, dist, px, py, pz, nx, ny, nz }) = self.bindings.get(obj_name).cloned() {
                        return match field.as_str() {
                            "entity" => {
                                self.insns.push(Instruction::LocalGet(entity));
                                Ok(TypeExpr::Entity)
                            }
                            "dist" => {
                                self.insns.push(Instruction::LocalGet(dist));
                                Ok(TypeExpr::F32)
                            }
                            "point" => {
                                self.insns.push(Instruction::LocalGet(px));
                                self.insns.push(Instruction::LocalGet(py));
                                self.insns.push(Instruction::LocalGet(pz));
                                Ok(TypeExpr::Vec3)
                            }
                            "normal" => {
                                self.insns.push(Instruction::LocalGet(nx));
                                self.insns.push(Instruction::LocalGet(ny));
                                self.insns.push(Instruction::LocalGet(nz));
                                Ok(TypeExpr::Vec3)
                            }
                            _ => Err(Diagnostic::error("E_CODEGEN_HIT", format!("unknown Hit field '{}'", field), Some(span.line), Some(span.col), None)),
                        };
                    }
                    if matches!(self.bindings.get(obj_name), Some(LocalBinding::InputParam)) {
                        let base = mem_layout::INPUT_BASE as i32;
                        return match field.as_str() {
                            "move" => {
                                for k in 0..3 {
                                    self.insns.push(Instruction::I32Const(base + k * 4));
                                    self.insns.push(Instruction::F32Load(Self::mem_arg(0)));
                                }
                                Ok(TypeExpr::Vec3)
                            }
                            "look_yaw" => {
                                self.insns.push(Instruction::I32Const(base + 12));
                                self.insns.push(Instruction::F32Load(Self::mem_arg(0)));
                                Ok(TypeExpr::F32)
                            }
                            "look_pitch" => {
                                self.insns.push(Instruction::I32Const(base + 16));
                                self.insns.push(Instruction::F32Load(Self::mem_arg(0)));
                                Ok(TypeExpr::F32)
                            }
                            "jump" => {
                                self.insns.push(Instruction::I32Const(base + 20));
                                self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                                Ok(TypeExpr::Bool)
                            }
                            "fire" => {
                                self.insns.push(Instruction::I32Const(base + 24));
                                self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                                Ok(TypeExpr::Bool)
                            }
                            "use" => {
                                self.insns.push(Instruction::I32Const(base + 28));
                                self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                                Ok(TypeExpr::Bool)
                            }
                            "alt" => {
                                self.insns.push(Instruction::I32Const(base + 32));
                                self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                                Ok(TypeExpr::Bool)
                            }
                            _ => Err(Diagnostic::error("E_CODEGEN_INPUT", format!("unknown input field '{}'", field), Some(span.line), Some(span.col), None)),
                        };
                    }
                }
                let ty = self.emit_expr(object)?;
                if ty == TypeExpr::Vec3 {
                    let (tx, ty_l, tz) = self.alloc_vec3_locals();
                    self.insns.push(Instruction::LocalSet(tz));
                    self.insns.push(Instruction::LocalSet(ty_l));
                    self.insns.push(Instruction::LocalSet(tx));
                    match field.as_str() {
                        "x" => self.insns.push(Instruction::LocalGet(tx)),
                        "y" => self.insns.push(Instruction::LocalGet(ty_l)),
                        "z" => self.insns.push(Instruction::LocalGet(tz)),
                        _ => return Err(Diagnostic::error("E_CODEGEN_FIELD", format!("invalid vec3 field '{}'", field), Some(span.line), Some(span.col), None)),
                    }
                    return Ok(TypeExpr::F32);
                }
                Err(Diagnostic::error("E_CODEGEN_FIELD", format!("unsupported field '{}'", field), Some(span.line), Some(span.col), None))
            }
            Expr::MethodCall { object, method, args, span } => {
                // Bounded state list methods: `state.<list>.len/push/get/set/remove_swap/clear`
                if let Expr::Field { object: root, field, .. } = object.as_ref() {
                    if let Expr::Ident(rname, _) = root.as_ref() {
                        if rname == "state" {
                            if let Some(&slot_idx) = self.checked.state_index.get(field) {
                                let slot = &self.checked.state_slots[slot_idx];
                                if let StateSlotType::List(elem, cap) = slot.ty {
                                    let base = slot.offset as i32;
                                    let elem_bytes = elem.byte_size() as i32;
                                    return self.emit_list_method(base, elem, cap as i32, elem_bytes, method, args, span.line);
                                }
                            }
                        }
                    }
                }
                let ty = self.emit_expr(object)?;
                if ty == TypeExpr::Vec3 {
                    return match method.as_str() {
                        "len" => {
                            self.emit_vec3_len_from_stack();
                            Ok(TypeExpr::F32)
                        }
                        "norm" => {
                            self.emit_vec3_norm_from_stack();
                            Ok(TypeExpr::Vec3)
                        }
                        "dot" => {
                            let (ax, ay, az) = self.alloc_vec3_locals();
                            self.insns.push(Instruction::LocalSet(az));
                            self.insns.push(Instruction::LocalSet(ay));
                            self.insns.push(Instruction::LocalSet(ax));
                            self.emit_expr(&args[0].value)?;
                            self.emit_vec3_dot(ax, ay, az);
                            Ok(TypeExpr::F32)
                        }
                        "cross" => {
                            let (ax, ay, az) = self.alloc_vec3_locals();
                            self.insns.push(Instruction::LocalSet(az));
                            self.insns.push(Instruction::LocalSet(ay));
                            self.insns.push(Instruction::LocalSet(ax));
                            self.emit_expr(&args[0].value)?;
                            self.emit_vec3_cross(ax, ay, az);
                            Ok(TypeExpr::Vec3)
                        }
                        "dist" => {
                            let (ax, ay, az) = self.alloc_vec3_locals();
                            self.insns.push(Instruction::LocalSet(az));
                            self.insns.push(Instruction::LocalSet(ay));
                            self.insns.push(Instruction::LocalSet(ax));
                            self.emit_expr(&args[0].value)?;
                            self.emit_vec3_dist(ax, ay, az);
                            Ok(TypeExpr::F32)
                        }
                        _ => Ok(ty),
                    };
                }
                Ok(ty)
            }
            Expr::Call { name, args, span } => {
                match name.as_str() {
                    "pos" => {
                        self.emit_expr(&args[0].value)?;
                        self.insns.push(Instruction::Call(IMP_POS));
                        self.load_scratch_vec3();
                        Ok(TypeExpr::Vec3)
                    }
                    "vel" => {
                        self.emit_expr(&args[0].value)?;
                        self.insns.push(Instruction::Call(IMP_VEL));
                        self.load_scratch_vec3();
                        Ok(TypeExpr::Vec3)
                    }
                    "rot" => {
                        self.emit_expr(&args[0].value)?;
                        self.insns.push(Instruction::Call(IMP_ROT));
                        self.load_scratch_vec3();
                        Ok(TypeExpr::Vec3)
                    }
                    "set_pos" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        self.insns.push(Instruction::Call(IMP_SET_POS));
                        Ok(TypeExpr::Unit)
                    }
                    "set_rot" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        self.insns.push(Instruction::Call(IMP_SET_ROT));
                        Ok(TypeExpr::Unit)
                    }
                    "set_vel" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        self.insns.push(Instruction::Call(IMP_SET_VEL));
                        Ok(TypeExpr::Unit)
                    }
                    "apply_force" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        self.insns.push(Instruction::Call(IMP_APPLY_FORCE));
                        Ok(TypeExpr::Unit)
                    }
                    "apply_impulse" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        self.insns.push(Instruction::Call(IMP_APPLY_IMPULSE));
                        Ok(TypeExpr::Unit)
                    }
                    "set_gravity" => {
                        self.emit_expr(&args[0].value)?;
                        self.insns.push(Instruction::Call(IMP_SET_GRAVITY));
                        Ok(TypeExpr::Unit)
                    }
                    "set_wheel_drive" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_as_f32(&args[1].value)?;
                        self.emit_as_f32(&args[2].value)?;
                        self.insns.push(Instruction::Call(IMP_SET_WHEEL_DRIVE));
                        Ok(TypeExpr::Unit)
                    }
                    "spawn" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        self.emit_expr(&args[2].value)?;
                        self.insns.push(Instruction::Call(IMP_SPAWN));
                        Ok(TypeExpr::Opt(Box::new(TypeExpr::Entity)))
                    }
                    "raycast" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        self.emit_as_f32(&args[2].value)?;
                        self.insns.push(Instruction::Call(IMP_RAYCAST));
                        Ok(TypeExpr::Opt(Box::new(TypeExpr::Hit)))
                    }
                    "despawn" => {
                        self.emit_expr(&args[0].value)?;
                        self.insns.push(Instruction::Call(IMP_DESPAWN));
                        Ok(TypeExpr::Unit)
                    }
                    "load_group" => {
                        let gid = match &args[0].value {
                            Expr::Ident(gname, _) => *self.checked.group_ids.get(gname).unwrap_or(&0),
                            _ => 0,
                        };
                        self.insns.push(Instruction::I32Const(gid as i32));
                        self.insns.push(Instruction::Call(IMP_LOAD_GROUP));
                        Ok(TypeExpr::Unit)
                    }
                    "unload_group" => {
                        let gid = match &args[0].value {
                            Expr::Ident(gname, _) => *self.checked.group_ids.get(gname).unwrap_or(&0),
                            _ => 0,
                        };
                        self.insns.push(Instruction::I32Const(gid as i32));
                        self.insns.push(Instruction::Call(IMP_UNLOAD_GROUP));
                        Ok(TypeExpr::Unit)
                    }
                    "unload_groups" => {
                        self.insns.push(Instruction::I32Const(0));
                        self.insns.push(Instruction::Call(IMP_UNLOAD_GROUP));
                        Ok(TypeExpr::Unit)
                    }
                    "explode" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_as_f32(&args[1].value)?;
                        self.emit_as_f32(&args[2].value)?;
                        self.insns.push(Instruction::Call(IMP_EXPLODE));
                        Ok(TypeExpr::I32)
                    }
                    "count_in_radius" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_as_f32(&args[1].value)?;
                        self.emit_expr(&args[2].value)?;
                        self.insns.push(Instruction::Call(IMP_COUNT_IN_RADIUS));
                        Ok(TypeExpr::I32)
                    }
                    "find_in_radius" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_as_f32(&args[1].value)?;
                        self.emit_expr(&args[2].value)?;
                        self.insns.push(Instruction::Call(IMP_FIND_IN_RADIUS));
                        Ok(TypeExpr::Opt(Box::new(TypeExpr::Entity)))
                    }
                    "vfx" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        if args.len() >= 3 {
                            self.emit_expr(&args[2].value)?;
                        } else {
                            self.insns.push(Instruction::I32Const(0));
                        }
                        if args.len() >= 4 {
                            self.emit_as_f32(&args[3].value)?;
                        } else {
                            self.insns.push(Instruction::F32Const(1.0.into()));
                        }
                        self.insns.push(Instruction::Call(IMP_VFX));
                        Ok(TypeExpr::Unit)
                    }
                    "camera_shake" => {
                        self.emit_as_f32(&args[0].value)?;
                        if args.len() >= 2 {
                            self.emit_as_f32(&args[1].value)?;
                        } else {
                            self.insns.push(Instruction::F32Const(0.25.into()));
                        }
                        self.insns.push(Instruction::Call(IMP_CAMERA_SHAKE));
                        Ok(TypeExpr::Unit)
                    }
                    "floating_text" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        if args.len() >= 3 {
                            self.emit_expr(&args[2].value)?;
                        } else {
                            self.insns.push(Instruction::I32Const(0));
                        }
                        self.insns.push(Instruction::Call(IMP_FLOATING_TEXT));
                        Ok(TypeExpr::Unit)
                    }
                    "hitstop" => {
                        self.emit_as_f32(&args[0].value)?;
                        self.insns.push(Instruction::Call(IMP_HITSTOP));
                        Ok(TypeExpr::Unit)
                    }
                    "sfx" => {
                        self.emit_expr(&args[0].value)?;
                        if args.len() >= 2 {
                            self.emit_as_f32(&args[1].value)?;
                        } else {
                            self.insns.push(Instruction::F32Const(1.0.into()));
                        }
                        if args.len() >= 3 {
                            self.emit_as_f32(&args[2].value)?;
                        } else {
                            self.insns.push(Instruction::F32Const(0.85.into()));
                        }
                        self.insns.push(Instruction::Call(IMP_SFX));
                        Ok(TypeExpr::Unit)
                    }
                    "play_anim" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        self.insns.push(Instruction::Call(IMP_PLAY_ANIM));
                        Ok(TypeExpr::Unit)
                    }
                    "set_healthbar" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_as_f32(&args[1].value)?;
                        self.emit_as_f32(&args[2].value)?;
                        if args.len() >= 4 {
                            self.emit_expr(&args[3].value)?;
                        } else {
                            self.insns.push(Instruction::I32Const(0));
                        }
                        self.insns.push(Instruction::Call(IMP_SET_HEALTHBAR));
                        Ok(TypeExpr::Unit)
                    }
                    "has_los" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        self.insns.push(Instruction::Call(IMP_HAS_LOS));
                        Ok(TypeExpr::Bool)
                    }
                    "move_towards" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        self.emit_as_f32(&args[2].value)?;
                        self.insns.push(Instruction::Call(IMP_MOVE_TOWARDS));
                        Ok(TypeExpr::Unit)
                    }
                    "steer_avoid" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        self.emit_as_f32(&args[2].value)?;
                        if args.len() >= 4 {
                            self.emit_as_f32(&args[3].value)?;
                        } else {
                            self.insns.push(Instruction::F32Const(2.2.into()));
                        }
                        self.insns.push(Instruction::Call(IMP_STEER_AVOID));
                        Ok(TypeExpr::Unit)
                    }
                    "set_sky" => {
                        self.emit_expr(&args[0].value)?;
                        self.insns.push(Instruction::Call(IMP_SET_SKY));
                        Ok(TypeExpr::Unit)
                    }
                    "set_weather" => {
                        self.emit_expr(&args[0].value)?;
                        self.insns.push(Instruction::Call(IMP_SET_WEATHER));
                        Ok(TypeExpr::Unit)
                    }
                    "music" => {
                        self.emit_expr(&args[0].value)?;
                        if args.len() >= 2 {
                            self.emit_as_f32(&args[1].value)?;
                        } else {
                            self.insns.push(Instruction::F32Const(0.45.into()));
                        }
                        self.insns.push(Instruction::Call(IMP_MUSIC));
                        Ok(TypeExpr::Unit)
                    }
                    "dialogue" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        if args.len() >= 3 {
                            self.emit_as_f32(&args[2].value)?;
                        } else {
                            self.insns.push(Instruction::F32Const(3.5.into()));
                        }
                        self.insns.push(Instruction::Call(IMP_DIALOGUE));
                        Ok(TypeExpr::Unit)
                    }
                    "toast" => {
                        self.emit_expr(&args[0].value)?;
                        if args.len() >= 2 {
                            self.emit_as_f32(&args[1].value)?;
                        } else {
                            self.insns.push(Instruction::F32Const(2.5.into()));
                        }
                        self.insns.push(Instruction::Call(IMP_TOAST));
                        Ok(TypeExpr::Unit)
                    }
                    "has_tag" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        self.insns.push(Instruction::Call(IMP_HAS_TAG));
                        Ok(TypeExpr::Bool)
                    }
                    "f32" => {
                        let t = self.emit_expr(&args[0].value)?;
                        if t == TypeExpr::I32 {
                            self.insns.push(Instruction::F32ConvertI32S);
                        }
                        Ok(TypeExpr::F32)
                    }
                    "i32" => {
                        let t = self.emit_expr(&args[0].value)?;
                        if t == TypeExpr::F32 {
                            self.insns.push(Instruction::I32TruncSatF32S);
                        }
                        Ok(TypeExpr::I32)
                    }
                    "sin" => {
                        self.emit_as_f32(&args[0].value)?;
                        self.insns.push(Instruction::Call(IMP_SIN));
                        Ok(TypeExpr::F32)
                    }
                    "cos" => {
                        self.emit_as_f32(&args[0].value)?;
                        self.insns.push(Instruction::Call(IMP_COS));
                        Ok(TypeExpr::F32)
                    }
                    "atan2" => {
                        self.emit_as_f32(&args[0].value)?;
                        self.emit_as_f32(&args[1].value)?;
                        self.insns.push(Instruction::Call(IMP_ATAN2));
                        Ok(TypeExpr::F32)
                    }
                    "sqrt" => {
                        self.emit_as_f32(&args[0].value)?;
                        self.insns.push(Instruction::F32Sqrt);
                        Ok(TypeExpr::F32)
                    }
                    "floor" => {
                        self.emit_as_f32(&args[0].value)?;
                        self.insns.push(Instruction::F32Floor);
                        Ok(TypeExpr::F32)
                    }
                    "ceil" => {
                        self.emit_as_f32(&args[0].value)?;
                        self.insns.push(Instruction::F32Ceil);
                        Ok(TypeExpr::F32)
                    }
                    "dot" => {
                        self.emit_expr(&args[0].value)?;
                        let (ax, ay, az) = self.alloc_vec3_locals();
                        self.insns.push(Instruction::LocalSet(az));
                        self.insns.push(Instruction::LocalSet(ay));
                        self.insns.push(Instruction::LocalSet(ax));
                        self.emit_expr(&args[1].value)?;
                        self.emit_vec3_dot(ax, ay, az);
                        Ok(TypeExpr::F32)
                    }
                    "cross" => {
                        self.emit_expr(&args[0].value)?;
                        let (ax, ay, az) = self.alloc_vec3_locals();
                        self.insns.push(Instruction::LocalSet(az));
                        self.insns.push(Instruction::LocalSet(ay));
                        self.insns.push(Instruction::LocalSet(ax));
                        self.emit_expr(&args[1].value)?;
                        self.emit_vec3_cross(ax, ay, az);
                        Ok(TypeExpr::Vec3)
                    }
                    "dist" => {
                        self.emit_expr(&args[0].value)?;
                        let (ax, ay, az) = self.alloc_vec3_locals();
                        self.insns.push(Instruction::LocalSet(az));
                        self.insns.push(Instruction::LocalSet(ay));
                        self.insns.push(Instruction::LocalSet(ax));
                        self.emit_expr(&args[1].value)?;
                        self.emit_vec3_dist(ax, ay, az);
                        Ok(TypeExpr::F32)
                    }
                    "len" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_vec3_len_from_stack();
                        Ok(TypeExpr::F32)
                    }
                    "norm" => {
                        self.emit_expr(&args[0].value)?;
                        self.emit_vec3_norm_from_stack();
                        Ok(TypeExpr::Vec3)
                    }
                    "abs" => {
                        let t = self.emit_expr(&args[0].value)?;
                        if t == TypeExpr::F32 {
                            self.insns.push(Instruction::F32Abs);
                        } else {
                            let v = self.alloc_local(ValType::I32);
                            self.insns.push(Instruction::LocalTee(v));
                            self.insns.push(Instruction::I32Const(0));
                            self.insns.push(Instruction::I32LtS);
                            self.insns.push(Instruction::If(BlockType::Result(ValType::I32)));
                            self.insns.push(Instruction::I32Const(0));
                            self.insns.push(Instruction::LocalGet(v));
                            self.insns.push(Instruction::I32Sub);
                            self.insns.push(Instruction::Else);
                            self.insns.push(Instruction::LocalGet(v));
                            self.insns.push(Instruction::End);
                        }
                        Ok(t)
                    }
                    "min" => {
                        let t = self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        if t == TypeExpr::F32 {
                            self.insns.push(Instruction::F32Min);
                        } else {
                            let b = self.alloc_local(ValType::I32);
                            let a = self.alloc_local(ValType::I32);
                            self.insns.push(Instruction::LocalSet(b));
                            self.insns.push(Instruction::LocalSet(a));
                            self.insns.push(Instruction::LocalGet(a));
                            self.insns.push(Instruction::LocalGet(b));
                            self.insns.push(Instruction::LocalGet(a));
                            self.insns.push(Instruction::LocalGet(b));
                            self.insns.push(Instruction::I32LtS);
                            self.insns.push(Instruction::Select);
                        }
                        Ok(t)
                    }
                    "max" => {
                        let t = self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        if t == TypeExpr::F32 {
                            self.insns.push(Instruction::F32Max);
                        } else {
                            let b = self.alloc_local(ValType::I32);
                            let a = self.alloc_local(ValType::I32);
                            self.insns.push(Instruction::LocalSet(b));
                            self.insns.push(Instruction::LocalSet(a));
                            self.insns.push(Instruction::LocalGet(a));
                            self.insns.push(Instruction::LocalGet(b));
                            self.insns.push(Instruction::LocalGet(a));
                            self.insns.push(Instruction::LocalGet(b));
                            self.insns.push(Instruction::I32GtS);
                            self.insns.push(Instruction::Select);
                        }
                        Ok(t)
                    }
                    "clamp" => {
                        // clamp(x, lo, hi) -> min(max(x, lo), hi)
                        let t = self.emit_expr(&args[0].value)?;
                        self.emit_expr(&args[1].value)?;
                        if t == TypeExpr::F32 {
                            self.insns.push(Instruction::F32Max);
                            self.emit_expr(&args[2].value)?;
                            self.insns.push(Instruction::F32Min);
                        } else {
                            let lo = self.alloc_local(ValType::I32);
                            let x = self.alloc_local(ValType::I32);
                            self.insns.push(Instruction::LocalSet(lo));
                            self.insns.push(Instruction::LocalSet(x));
                            self.insns.push(Instruction::LocalGet(x));
                            self.insns.push(Instruction::LocalGet(lo));
                            self.insns.push(Instruction::LocalGet(x));
                            self.insns.push(Instruction::LocalGet(lo));
                            self.insns.push(Instruction::I32GtS);
                            self.insns.push(Instruction::Select);
                            let mid = self.alloc_local(ValType::I32);
                            self.insns.push(Instruction::LocalSet(mid));
                            self.emit_expr(&args[2].value)?;
                            let hi = self.alloc_local(ValType::I32);
                            self.insns.push(Instruction::LocalSet(hi));
                            self.insns.push(Instruction::LocalGet(mid));
                            self.insns.push(Instruction::LocalGet(hi));
                            self.insns.push(Instruction::LocalGet(mid));
                            self.insns.push(Instruction::LocalGet(hi));
                            self.insns.push(Instruction::I32LtS);
                            self.insns.push(Instruction::Select);
                        }
                        Ok(t)
                    }
                    "rand_f32" => {
                        self.insns.push(Instruction::Call(IMP_RAND_F32));
                        Ok(TypeExpr::F32)
                    }
                    "rand_range" => {
                        let lo = self.alloc_local(ValType::F32);
                        let hi = self.alloc_local(ValType::F32);
                        self.emit_as_f32(&args[0].value)?;
                        self.insns.push(Instruction::LocalSet(lo));
                        self.emit_as_f32(&args[1].value)?;
                        self.insns.push(Instruction::LocalSet(hi));
                        self.insns.push(Instruction::LocalGet(lo));
                        self.insns.push(Instruction::LocalGet(hi));
                        self.insns.push(Instruction::LocalGet(lo));
                        self.insns.push(Instruction::F32Sub);
                        self.insns.push(Instruction::Call(IMP_RAND_F32));
                        self.insns.push(Instruction::F32Mul);
                        self.insns.push(Instruction::F32Add);
                        Ok(TypeExpr::F32)
                    }
                    other => {
                        let &fn_idx = self.user_fn_indices.get(other).ok_or_else(|| {
                            Diagnostic::error("E_CODEGEN_FN", format!("unknown function '{}'", other), Some(span.line), Some(span.col), None)
                        })?;
                        for a in args {
                            self.emit_expr(&a.value)?;
                        }
                        self.insns.push(Instruction::Call(fn_idx));
                        let ret = self
                            .checked
                            .fn_sigs
                            .get(other)
                            .map(|(_, r)| r.clone())
                            .unwrap_or(TypeExpr::Unit);
                        Ok(ret)
                    }
                }
            }
            Expr::IfExpr { cond, then_expr, else_expr, .. } => {
                // Determine result type by inspecting branch expression
                let res_ty = infer_simple_type(then_expr, &self.bindings, self.checked);
                if res_ty == TypeExpr::Vec3 {
                    let (lx, ly, lz) = self.alloc_vec3_locals();
                    self.emit_expr(cond)?;
                    self.insns.push(Instruction::If(BlockType::Empty));
                    self.cur_depth += 1;
                    self.emit_expr(then_expr)?;
                    self.insns.push(Instruction::LocalSet(lz));
                    self.insns.push(Instruction::LocalSet(ly));
                    self.insns.push(Instruction::LocalSet(lx));
                    self.insns.push(Instruction::Else);
                    self.emit_expr(else_expr)?;
                    self.insns.push(Instruction::LocalSet(lz));
                    self.insns.push(Instruction::LocalSet(ly));
                    self.insns.push(Instruction::LocalSet(lx));
                    self.cur_depth -= 1;
                    self.insns.push(Instruction::End);
                    self.insns.push(Instruction::LocalGet(lx));
                    self.insns.push(Instruction::LocalGet(ly));
                    self.insns.push(Instruction::LocalGet(lz));
                    Ok(TypeExpr::Vec3)
                } else {
                    self.emit_expr(cond)?;
                    let bt = match res_ty {
                        TypeExpr::F32 => BlockType::Result(ValType::F32),
                        TypeExpr::Unit => BlockType::Empty,
                        _ => BlockType::Result(ValType::I32),
                    };
                    self.insns.push(Instruction::If(bt));
                    self.cur_depth += 1;
                    let tt = self.emit_expr(then_expr)?;
                    self.insns.push(Instruction::Else);
                    self.emit_expr(else_expr)?;
                    self.cur_depth -= 1;
                    self.insns.push(Instruction::End);
                    Ok(tt)
                }
            }
            Expr::Pipe { span, .. } => Err(Diagnostic::error("E_CODEGEN_PIPE", "pipe expr not allowed in WASM code", Some(span.line), Some(span.col), None)),
            Expr::List(_, span) | Expr::Vec2(_, _, span) => Err(Diagnostic::error("E_CODEGEN_GEOM_LIT", "geometry literal not allowed in WASM code", Some(span.line), Some(span.col), None)),
        }
    }

    fn emit_as_f32(&mut self, expr: &Expr) -> Result<(), Diagnostic> {
        let t = self.emit_expr(expr)?;
        if t == TypeExpr::I32 {
            self.insns.push(Instruction::F32ConvertI32S);
        }
        Ok(())
    }

    fn load_scratch_vec3(&mut self) {
        let base = mem_layout::SCRATCH_BASE as i32;
        for k in 0..3 {
            self.insns.push(Instruction::I32Const(base + k * 4));
            self.insns.push(Instruction::F32Load(Self::mem_arg(0)));
        }
    }

    fn emit_vec3_len_from_stack(&mut self) {
        let (x, y, z) = self.alloc_vec3_locals();
        self.insns.push(Instruction::LocalSet(z));
        self.insns.push(Instruction::LocalSet(y));
        self.insns.push(Instruction::LocalSet(x));
        self.insns.push(Instruction::LocalGet(x));
        self.insns.push(Instruction::LocalGet(x));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::LocalGet(y));
        self.insns.push(Instruction::LocalGet(y));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::F32Add);
        self.insns.push(Instruction::LocalGet(z));
        self.insns.push(Instruction::LocalGet(z));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::F32Add);
        self.insns.push(Instruction::F32Sqrt);
    }

    fn emit_vec3_norm_from_stack(&mut self) {
        let (x, y, z) = self.alloc_vec3_locals();
        let l = self.alloc_local(ValType::F32);
        self.insns.push(Instruction::LocalSet(z));
        self.insns.push(Instruction::LocalSet(y));
        self.insns.push(Instruction::LocalSet(x));
        self.insns.push(Instruction::LocalGet(x));
        self.insns.push(Instruction::LocalGet(x));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::LocalGet(y));
        self.insns.push(Instruction::LocalGet(y));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::F32Add);
        self.insns.push(Instruction::LocalGet(z));
        self.insns.push(Instruction::LocalGet(z));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::F32Add);
        self.insns.push(Instruction::F32Sqrt);
        self.insns.push(Instruction::F32Const(1e-6f32.into()));
        self.insns.push(Instruction::F32Max);
        self.insns.push(Instruction::LocalSet(l));
        for c in [x, y, z] {
            self.insns.push(Instruction::LocalGet(c));
            self.insns.push(Instruction::LocalGet(l));
            self.insns.push(Instruction::F32Div);
        }
    }

    fn emit_vec3_dot(&mut self, ax: u32, ay: u32, az: u32) {
        let (bx, by, bz) = self.alloc_vec3_locals();
        self.insns.push(Instruction::LocalSet(bz));
        self.insns.push(Instruction::LocalSet(by));
        self.insns.push(Instruction::LocalSet(bx));
        self.insns.push(Instruction::LocalGet(ax));
        self.insns.push(Instruction::LocalGet(bx));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::LocalGet(ay));
        self.insns.push(Instruction::LocalGet(by));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::F32Add);
        self.insns.push(Instruction::LocalGet(az));
        self.insns.push(Instruction::LocalGet(bz));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::F32Add);
    }

    fn emit_vec3_cross(&mut self, ax: u32, ay: u32, az: u32) {
        let (bx, by, bz) = self.alloc_vec3_locals();
        self.insns.push(Instruction::LocalSet(bz));
        self.insns.push(Instruction::LocalSet(by));
        self.insns.push(Instruction::LocalSet(bx));
        // x = ay*bz - az*by
        self.insns.push(Instruction::LocalGet(ay));
        self.insns.push(Instruction::LocalGet(bz));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::LocalGet(az));
        self.insns.push(Instruction::LocalGet(by));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::F32Sub);
        // y = az*bx - ax*bz
        self.insns.push(Instruction::LocalGet(az));
        self.insns.push(Instruction::LocalGet(bx));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::LocalGet(ax));
        self.insns.push(Instruction::LocalGet(bz));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::F32Sub);
        // z = ax*by - ay*bx
        self.insns.push(Instruction::LocalGet(ax));
        self.insns.push(Instruction::LocalGet(by));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::LocalGet(ay));
        self.insns.push(Instruction::LocalGet(bx));
        self.insns.push(Instruction::F32Mul);
        self.insns.push(Instruction::F32Sub);
    }

    fn emit_vec3_dist(&mut self, ax: u32, ay: u32, az: u32) {
        let (bx, by, bz) = self.alloc_vec3_locals();
        self.insns.push(Instruction::LocalSet(bz));
        self.insns.push(Instruction::LocalSet(by));
        self.insns.push(Instruction::LocalSet(bx));
        for (a, b) in [(ax, bx), (ay, by), (az, bz)] {
            self.insns.push(Instruction::LocalGet(a));
            self.insns.push(Instruction::LocalGet(b));
            self.insns.push(Instruction::F32Sub);
        }
        self.emit_vec3_len_from_stack();
    }

    fn emit_list_bounds_check(&mut self, idx_loc: u32, len_loc: u32, line: usize) {
        // Trap with ERR_BOUNDS_EXCEEDED if idx < 0 || idx >= len
        self.insns.push(Instruction::LocalGet(idx_loc));
        self.insns.push(Instruction::I32Const(0));
        self.insns.push(Instruction::I32LtS);
        self.insns.push(Instruction::LocalGet(idx_loc));
        self.insns.push(Instruction::LocalGet(len_loc));
        self.insns.push(Instruction::I32GeS);
        self.insns.push(Instruction::I32Or);
        self.insns.push(Instruction::If(BlockType::Empty));
        self.insns.push(Instruction::I32Const(abi_codes::ERR_BOUNDS_EXCEEDED));
        self.insns.push(Instruction::I32Const(-1));
        self.insns.push(Instruction::I32Const(line as i32));
        self.insns.push(Instruction::Call(IMP_FAIL));
        self.insns.push(Instruction::Unreachable);
        self.insns.push(Instruction::End);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_list_method(
        &mut self,
        base: i32,
        elem: ListElemType,
        cap: i32,
        elem_bytes: i32,
        method: &str,
        args: &[CallArg],
        line: usize,
    ) -> Result<TypeExpr, Diagnostic> {
        match method {
            "len" => {
                self.insns.push(Instruction::I32Const(base));
                self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                Ok(TypeExpr::I32)
            }
            "clear" => {
                self.insns.push(Instruction::I32Const(base));
                self.insns.push(Instruction::I32Const(0));
                self.insns.push(Instruction::I32Store(Self::mem_arg(0)));
                Ok(TypeExpr::Unit)
            }
            "push" => {
                let val_ty = self.emit_expr(&args[0].value)?;
                let len_loc = self.alloc_local(ValType::I32);
                let addr_loc = self.alloc_local(ValType::I32);

                match elem {
                    ListElemType::Vec3 => {
                        let (vx, vy, vz) = self.alloc_vec3_locals();
                        self.insns.push(Instruction::LocalSet(vz));
                        self.insns.push(Instruction::LocalSet(vy));
                        self.insns.push(Instruction::LocalSet(vx));

                        self.insns.push(Instruction::I32Const(base));
                        self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                        self.insns.push(Instruction::LocalTee(len_loc));
                        self.insns.push(Instruction::I32Const(cap));
                        self.insns.push(Instruction::I32LtS);
                        self.insns.push(Instruction::If(BlockType::Result(ValType::I32)));
                        self.insns.push(Instruction::I32Const(base + 4));
                        self.insns.push(Instruction::LocalGet(len_loc));
                        self.insns.push(Instruction::I32Const(elem_bytes));
                        self.insns.push(Instruction::I32Mul);
                        self.insns.push(Instruction::I32Add);
                        self.insns.push(Instruction::LocalSet(addr_loc));
                        for (k, loc) in [vx, vy, vz].iter().enumerate() {
                            self.insns.push(Instruction::LocalGet(addr_loc));
                            self.insns.push(Instruction::LocalGet(*loc));
                            self.insns.push(Instruction::F32Store(Self::mem_arg((k as u64) * 4)));
                        }
                        self.insns.push(Instruction::I32Const(base));
                        self.insns.push(Instruction::LocalGet(len_loc));
                        self.insns.push(Instruction::I32Const(1));
                        self.insns.push(Instruction::I32Add);
                        self.insns.push(Instruction::I32Store(Self::mem_arg(0)));
                        self.insns.push(Instruction::I32Const(1));
                        self.insns.push(Instruction::Else);
                        self.insns.push(Instruction::I32Const(0));
                        self.insns.push(Instruction::End);
                    }
                    ListElemType::F32 => {
                        let v = self.alloc_local(ValType::F32);
                        self.insns.push(Instruction::LocalSet(v));

                        self.insns.push(Instruction::I32Const(base));
                        self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                        self.insns.push(Instruction::LocalTee(len_loc));
                        self.insns.push(Instruction::I32Const(cap));
                        self.insns.push(Instruction::I32LtS);
                        self.insns.push(Instruction::If(BlockType::Result(ValType::I32)));
                        self.insns.push(Instruction::I32Const(base + 4));
                        self.insns.push(Instruction::LocalGet(len_loc));
                        self.insns.push(Instruction::I32Const(elem_bytes));
                        self.insns.push(Instruction::I32Mul);
                        self.insns.push(Instruction::I32Add);
                        self.insns.push(Instruction::LocalGet(v));
                        self.insns.push(Instruction::F32Store(Self::mem_arg(0)));
                        self.insns.push(Instruction::I32Const(base));
                        self.insns.push(Instruction::LocalGet(len_loc));
                        self.insns.push(Instruction::I32Const(1));
                        self.insns.push(Instruction::I32Add);
                        self.insns.push(Instruction::I32Store(Self::mem_arg(0)));
                        self.insns.push(Instruction::I32Const(1));
                        self.insns.push(Instruction::Else);
                        self.insns.push(Instruction::I32Const(0));
                        self.insns.push(Instruction::End);
                    }
                    _ => {
                        let v = self.alloc_local(ValType::I32);
                        self.insns.push(Instruction::LocalSet(v));

                        self.insns.push(Instruction::I32Const(base));
                        self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                        self.insns.push(Instruction::LocalTee(len_loc));
                        self.insns.push(Instruction::I32Const(cap));
                        self.insns.push(Instruction::I32LtS);
                        self.insns.push(Instruction::If(BlockType::Result(ValType::I32)));
                        self.insns.push(Instruction::I32Const(base + 4));
                        self.insns.push(Instruction::LocalGet(len_loc));
                        self.insns.push(Instruction::I32Const(elem_bytes));
                        self.insns.push(Instruction::I32Mul);
                        self.insns.push(Instruction::I32Add);
                        self.insns.push(Instruction::LocalGet(v));
                        self.insns.push(Instruction::I32Store(Self::mem_arg(0)));
                        self.insns.push(Instruction::I32Const(base));
                        self.insns.push(Instruction::LocalGet(len_loc));
                        self.insns.push(Instruction::I32Const(1));
                        self.insns.push(Instruction::I32Add);
                        self.insns.push(Instruction::I32Store(Self::mem_arg(0)));
                        self.insns.push(Instruction::I32Const(1));
                        self.insns.push(Instruction::Else);
                        self.insns.push(Instruction::I32Const(0));
                        self.insns.push(Instruction::End);
                    }
                }
                let _ = val_ty;
                Ok(TypeExpr::Bool)
            }
            "get" => {
                self.emit_expr(&args[0].value)?;
                let idx_loc = self.alloc_local(ValType::I32);
                let len_loc = self.alloc_local(ValType::I32);
                let addr_loc = self.alloc_local(ValType::I32);
                self.insns.push(Instruction::LocalSet(idx_loc));
                self.insns.push(Instruction::I32Const(base));
                self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                self.insns.push(Instruction::LocalSet(len_loc));
                self.emit_list_bounds_check(idx_loc, len_loc, line);

                self.insns.push(Instruction::I32Const(base + 4));
                self.insns.push(Instruction::LocalGet(idx_loc));
                self.insns.push(Instruction::I32Const(elem_bytes));
                self.insns.push(Instruction::I32Mul);
                self.insns.push(Instruction::I32Add);
                self.insns.push(Instruction::LocalSet(addr_loc));

                match elem {
                    ListElemType::Vec3 => {
                        for k in 0..3 {
                            self.insns.push(Instruction::LocalGet(addr_loc));
                            self.insns.push(Instruction::F32Load(Self::mem_arg((k as u64) * 4)));
                        }
                    }
                    ListElemType::F32 => {
                        self.insns.push(Instruction::LocalGet(addr_loc));
                        self.insns.push(Instruction::F32Load(Self::mem_arg(0)));
                    }
                    _ => {
                        self.insns.push(Instruction::LocalGet(addr_loc));
                        self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                    }
                }
                Ok(ast_type_of_list_elem(elem))
            }
            "set" => {
                self.emit_expr(&args[0].value)?;
                let idx_loc = self.alloc_local(ValType::I32);
                let len_loc = self.alloc_local(ValType::I32);
                let addr_loc = self.alloc_local(ValType::I32);
                self.insns.push(Instruction::LocalSet(idx_loc));
                self.insns.push(Instruction::I32Const(base));
                self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                self.insns.push(Instruction::LocalSet(len_loc));
                self.emit_list_bounds_check(idx_loc, len_loc, line);

                self.insns.push(Instruction::I32Const(base + 4));
                self.insns.push(Instruction::LocalGet(idx_loc));
                self.insns.push(Instruction::I32Const(elem_bytes));
                self.insns.push(Instruction::I32Mul);
                self.insns.push(Instruction::I32Add);
                self.insns.push(Instruction::LocalSet(addr_loc));

                self.emit_expr(&args[1].value)?;
                match elem {
                    ListElemType::Vec3 => {
                        let (vx, vy, vz) = self.alloc_vec3_locals();
                        self.insns.push(Instruction::LocalSet(vz));
                        self.insns.push(Instruction::LocalSet(vy));
                        self.insns.push(Instruction::LocalSet(vx));
                        for (k, loc) in [vx, vy, vz].iter().enumerate() {
                            self.insns.push(Instruction::LocalGet(addr_loc));
                            self.insns.push(Instruction::LocalGet(*loc));
                            self.insns.push(Instruction::F32Store(Self::mem_arg((k as u64) * 4)));
                        }
                    }
                    ListElemType::F32 => {
                        let v = self.alloc_local(ValType::F32);
                        self.insns.push(Instruction::LocalSet(v));
                        self.insns.push(Instruction::LocalGet(addr_loc));
                        self.insns.push(Instruction::LocalGet(v));
                        self.insns.push(Instruction::F32Store(Self::mem_arg(0)));
                    }
                    _ => {
                        let v = self.alloc_local(ValType::I32);
                        self.insns.push(Instruction::LocalSet(v));
                        self.insns.push(Instruction::LocalGet(addr_loc));
                        self.insns.push(Instruction::LocalGet(v));
                        self.insns.push(Instruction::I32Store(Self::mem_arg(0)));
                    }
                }
                Ok(TypeExpr::Unit)
            }
            "remove_swap" => {
                self.emit_expr(&args[0].value)?;
                let idx_loc = self.alloc_local(ValType::I32);
                let len_loc = self.alloc_local(ValType::I32);
                let last_loc = self.alloc_local(ValType::I32);
                let dst_addr = self.alloc_local(ValType::I32);
                let src_addr = self.alloc_local(ValType::I32);
                self.insns.push(Instruction::LocalSet(idx_loc));
                self.insns.push(Instruction::I32Const(base));
                self.insns.push(Instruction::I32Load(Self::mem_arg(0)));
                self.insns.push(Instruction::LocalSet(len_loc));
                self.emit_list_bounds_check(idx_loc, len_loc, line);

                // last = len - 1
                self.insns.push(Instruction::LocalGet(len_loc));
                self.insns.push(Instruction::I32Const(1));
                self.insns.push(Instruction::I32Sub);
                self.insns.push(Instruction::LocalSet(last_loc));

                // dst_addr = base + 4 + idx * elem_bytes
                self.insns.push(Instruction::I32Const(base + 4));
                self.insns.push(Instruction::LocalGet(idx_loc));
                self.insns.push(Instruction::I32Const(elem_bytes));
                self.insns.push(Instruction::I32Mul);
                self.insns.push(Instruction::I32Add);
                self.insns.push(Instruction::LocalSet(dst_addr));

                // src_addr = base + 4 + last * elem_bytes
                self.insns.push(Instruction::I32Const(base + 4));
                self.insns.push(Instruction::LocalGet(last_loc));
                self.insns.push(Instruction::I32Const(elem_bytes));
                self.insns.push(Instruction::I32Mul);
                self.insns.push(Instruction::I32Add);
                self.insns.push(Instruction::LocalSet(src_addr));

                let words = (elem_bytes / 4) as u64;
                for w in 0..words {
                    self.insns.push(Instruction::LocalGet(dst_addr));
                    self.insns.push(Instruction::LocalGet(src_addr));
                    self.insns.push(Instruction::I32Load(Self::mem_arg(w * 4)));
                    self.insns.push(Instruction::I32Store(Self::mem_arg(w * 4)));
                }
                // mem[base] = last
                self.insns.push(Instruction::I32Const(base));
                self.insns.push(Instruction::LocalGet(last_loc));
                self.insns.push(Instruction::I32Store(Self::mem_arg(0)));
                Ok(TypeExpr::Unit)
            }
            _ => Err(Diagnostic::error("E_CODEGEN_LIST", format!("unknown list method '{}'", method), Some(line), None, None)),
        }
    }

    fn emit_contract_assert(&mut self, cond: &Expr, code: i32, kind: &str, name: &str, line: usize) -> Result<(), Diagnostic> {
        let cid = self.contracts.len() as i32;
        self.contracts.push(ContractMeta {
            id: cid,
            kind: kind.to_string(),
            name: name.to_string(),
            line,
        });
        self.emit_expr(cond)?;
        self.insns.push(Instruction::I32Eqz);
        self.insns.push(Instruction::If(BlockType::Empty));
        self.insns.push(Instruction::I32Const(code));
        self.insns.push(Instruction::I32Const(cid));
        self.insns.push(Instruction::I32Const(line as i32));
        self.insns.push(Instruction::Call(IMP_FAIL));
        self.insns.push(Instruction::Unreachable);
        self.insns.push(Instruction::End);
        Ok(())
    }

    fn finish(self) -> Function {
        let locals: Vec<(u32, ValType)> = self.locals_types.into_iter().map(|vt| (1, vt)).collect();
        let mut func = Function::new(locals);
        for insn in self.insns {
            func.instruction(&insn);
        }
        func.instruction(&Instruction::End);
        func
    }
}

fn val_type_of(ty: &TypeExpr) -> ValType {
    match ty {
        TypeExpr::F32 => ValType::F32,
        _ => ValType::I32,
    }
}

/// WASM value types that carry one DSL value (`vec3` is flattened to three `f32`).
fn val_types_of(ty: &TypeExpr) -> Vec<ValType> {
    match ty {
        TypeExpr::Unit => vec![],
        TypeExpr::Vec3 => vec![ValType::F32; 3],
        other => vec![val_type_of(other)],
    }
}

fn infer_simple_type(
    expr: &Expr,
    bindings: &HashMap<String, LocalBinding>,
    checked: &CheckedProgram,
) -> TypeExpr {
    match expr {
        Expr::Float(_, _) => TypeExpr::F32,
        Expr::Int(_, _) => TypeExpr::I32,
        Expr::Bool(_, _) => TypeExpr::Bool,
        Expr::Str(_, _) => TypeExpr::Str,
        Expr::Vec3(_, _, _, _) => TypeExpr::Vec3,
        Expr::Unary { expr, .. } => infer_simple_type(expr, bindings, checked),
        Expr::Binary { op, left, .. } => match op {
            BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq | BinOp::And | BinOp::Or => TypeExpr::Bool,
            _ => infer_simple_type(left, bindings, checked),
        },
        Expr::Ident(n, _) => match bindings.get(n) {
            Some(LocalBinding::Scalar(_, t)) => t.clone(),
            Some(LocalBinding::Vec3(_, _, _)) => TypeExpr::Vec3,
            _ => TypeExpr::I32,
        },
        Expr::Field { object, field, .. } => {
            if let Expr::Ident(o, _) = object.as_ref() {
                if o == "state" {
                    if let Some(&idx) = checked.state_index.get(field) {
                        return ast_type_of_slot(checked.state_slots[idx].ty);
                    }
                }
            }
            TypeExpr::F32
        }
        Expr::Call { name, .. } => checked
            .fn_sigs
            .get(name)
            .map(|(_, r)| r.clone())
            .unwrap_or(TypeExpr::I32),
        _ => TypeExpr::I32,
    }
}

/// Compile a checked `.vsd` program into a deterministic WebAssembly (`wasm32`) module.
pub fn compile_to_wasm(checked: &mut CheckedProgram) -> Result<Vec<u8>, Diagnostic> {
    let mut types = TypeSection::new();
    let mut imports = ImportSection::new();
    let mut functions = FunctionSection::new();
    let mut memories = MemorySection::new();
    let mut exports = ExportSection::new();
    let mut code = CodeSection::new();

    // Helper to register type signatures
    let mut sig_map: HashMap<(Vec<ValType>, Vec<ValType>), u32> = HashMap::new();
    let mut add_sig = |params: &[ValType], results: &[ValType]| -> u32 {
        let key = (params.to_vec(), results.to_vec());
        if let Some(&idx) = sig_map.get(&key) {
            idx
        } else {
            let idx = sig_map.len() as u32;
            types.ty().function(params.iter().copied(), results.iter().copied());
            sig_map.insert(key, idx);
            idx
        }
    };

    // 1. Host imports (`env`)
    let host_sigs: &[(&str, &[ValType], &[ValType])] = &[
        ("host_fail", &[ValType::I32, ValType::I32, ValType::I32], &[]),
        ("host_pos", &[ValType::I32], &[]),
        ("host_vel", &[ValType::I32], &[]),
        ("host_set_pos", &[ValType::I32, ValType::F32, ValType::F32, ValType::F32], &[]),
        ("host_set_vel", &[ValType::I32, ValType::F32, ValType::F32, ValType::F32], &[]),
        ("host_apply_force", &[ValType::I32, ValType::F32, ValType::F32, ValType::F32], &[]),
        ("host_apply_impulse", &[ValType::I32, ValType::F32, ValType::F32, ValType::F32], &[]),
        ("host_set_gravity", &[ValType::F32, ValType::F32, ValType::F32], &[]),
        ("host_set_wheel_drive", &[ValType::I32, ValType::F32, ValType::F32], &[]),
        ("host_spawn", &[ValType::I32, ValType::F32, ValType::F32, ValType::F32, ValType::F32, ValType::F32, ValType::F32], &[ValType::I32]),
        ("host_despawn", &[ValType::I32], &[]),
        ("host_has_tag", &[ValType::I32, ValType::I32], &[ValType::I32]),
        ("host_rand_f32", &[], &[ValType::F32]),
        ("host_rot", &[ValType::I32], &[]),
        ("host_set_rot", &[ValType::I32, ValType::F32, ValType::F32, ValType::F32], &[]),
        ("host_raycast", &[ValType::F32, ValType::F32, ValType::F32, ValType::F32, ValType::F32, ValType::F32, ValType::F32], &[ValType::I32]),
        ("host_sin", &[ValType::F32], &[ValType::F32]),
        ("host_cos", &[ValType::F32], &[ValType::F32]),
        ("host_atan2", &[ValType::F32, ValType::F32], &[ValType::F32]),
        ("host_load_group", &[ValType::I32], &[]),
        ("host_unload_group", &[ValType::I32], &[]),
        ("host_explode", &[ValType::F32, ValType::F32, ValType::F32, ValType::F32, ValType::F32], &[ValType::I32]),
        ("host_count_in_radius", &[ValType::F32, ValType::F32, ValType::F32, ValType::F32, ValType::I32], &[ValType::I32]),
        ("host_find_in_radius", &[ValType::F32, ValType::F32, ValType::F32, ValType::F32, ValType::I32], &[ValType::I32]),
        ("host_vfx", &[ValType::I32, ValType::F32, ValType::F32, ValType::F32, ValType::I32, ValType::F32], &[]),
        ("host_camera_shake", &[ValType::F32, ValType::F32], &[]),
        ("host_floating_text", &[ValType::I32, ValType::F32, ValType::F32, ValType::F32, ValType::I32], &[]),
        ("host_hitstop", &[ValType::F32], &[]),
        ("host_sfx", &[ValType::I32, ValType::F32, ValType::F32], &[]),
        ("host_play_anim", &[ValType::I32, ValType::I32], &[]),
        ("host_set_healthbar", &[ValType::I32, ValType::F32, ValType::F32, ValType::I32], &[]),
        ("host_has_los", &[ValType::F32, ValType::F32, ValType::F32, ValType::F32, ValType::F32, ValType::F32], &[ValType::I32]),
        ("host_move_towards", &[ValType::I32, ValType::F32, ValType::F32, ValType::F32, ValType::F32], &[]),
        ("host_steer_avoid", &[ValType::I32, ValType::F32, ValType::F32, ValType::F32, ValType::F32, ValType::F32], &[]),
        ("host_set_sky", &[ValType::I32], &[]),
        ("host_set_weather", &[ValType::I32], &[]),
        ("host_music", &[ValType::I32, ValType::F32], &[]),
        ("host_dialogue", &[ValType::I32, ValType::I32, ValType::F32], &[]),
        ("host_toast", &[ValType::I32, ValType::F32], &[]),
    ];
    for &(name, params, results) in host_sigs {
        let tid = add_sig(params, results);
        imports.import("env", name, wasm_encoder::EntityType::Function(tid));
    }

    // Collect user functions, events, invariants
    let user_fns: Vec<FnDecl> = checked
        .program
        .items
        .iter()
        .filter_map(|it| match it {
            TopItem::Fn(f) => Some(f.clone()),
            _ => None,
        })
        .collect();

    let mut user_fn_indices: HashMap<String, u32> = HashMap::new();
    for (i, f) in user_fns.iter().enumerate() {
        let fn_idx = NUM_IMPORTS + i as u32;
        user_fn_indices.insert(f.name.clone(), fn_idx);
        let p_types: Vec<ValType> = f.params.iter().flat_map(|(_, t, _)| val_types_of(t)).collect();
        let r_types = val_types_of(&f.ret_ty);
        let tid = add_sig(&p_types, &r_types);
        functions.function(tid);
    }

    // Exported ABI entrypoints
    let base_exp = NUM_IMPORTS + user_fns.len() as u32;
    let fn_init = base_exp;
    let fn_tick = base_exp + 1;
    let fn_input = base_exp + 2;
    let fn_collide = base_exp + 3;
    let fn_trigger = base_exp + 4;
    let fn_invariants = base_exp + 5;
    let fn_eval_expect = base_exp + 6;

    let tid_init = add_sig(&[], &[ValType::I32]);
    let tid_tick = add_sig(&[ValType::F32], &[ValType::I32]);
    let tid_input = add_sig(&[], &[ValType::I32]);
    let tid_collide = add_sig(&[ValType::I32, ValType::I32, ValType::F32], &[ValType::I32]);
    let tid_trigger = add_sig(&[ValType::I32, ValType::I32], &[ValType::I32]);
    let tid_invariants = add_sig(&[], &[ValType::I32]);
    let tid_eval_expect = add_sig(&[ValType::I32], &[ValType::I32]);

    functions.function(tid_init);
    functions.function(tid_tick);
    functions.function(tid_input);
    functions.function(tid_collide);
    functions.function(tid_trigger);
    functions.function(tid_invariants);
    functions.function(tid_eval_expect);

    // Linear memory: 1 page (64 KiB) min, 256 pages (16 MiB) max
    memories.memory(MemoryType {
        minimum: 1,
        maximum: Some(256),
        memory64: false,
        shared: false,
        page_size_log2: None,
    });

    exports.export("memory", ExportKind::Memory, 0);
    exports.export("vsd_init", ExportKind::Func, fn_init);
    exports.export("vsd_tick", ExportKind::Func, fn_tick);
    exports.export("vsd_input", ExportKind::Func, fn_input);
    exports.export("vsd_collide", ExportKind::Func, fn_collide);
    exports.export("vsd_trigger", ExportKind::Func, fn_trigger);
    exports.export("vsd_check_invariants", ExportKind::Func, fn_invariants);
    exports.export("vsd_eval_expect", ExportKind::Func, fn_eval_expect);

    let mut contracts = Vec::new();

    // Emit user functions (with requires & ensures contract enforcement)
    for f in &user_fns {
        let param_count: u32 = f.params.iter().map(|(_, t, _)| val_types_of(t).len() as u32).sum();
        let mut fb = FnBuilder::new(checked, &user_fn_indices, param_count, &mut contracts);
        let mut next = 0u32;
        for (pname, pty, _) in &f.params {
            let binding = if *pty == TypeExpr::Vec3 {
                LocalBinding::Vec3(next, next + 1, next + 2)
            } else {
                LocalBinding::Scalar(next, pty.clone())
            };
            fb.bindings.insert(pname.clone(), binding);
            next += val_types_of(pty).len() as u32;
        }
        if let Some((req, rspan)) = &f.requires {
            fb.emit_contract_assert(req, abi_codes::ERR_REQUIRES_FAILED, "requires", &f.name, rspan.line)?;
        }
        let want_tail = f.ret_ty != TypeExpr::Unit;
        fb.emit_block(&f.body, want_tail)?;
        if let Some((ens, espan)) = &f.ensures {
            if want_tail {
                let locals: Vec<u32> = val_types_of(&f.ret_ty).into_iter().map(|vt| fb.alloc_local(vt)).collect();
                for &l in locals.iter().rev() {
                    fb.insns.push(Instruction::LocalSet(l));
                }
                let binding = match locals[..] {
                    [x, y, z] => LocalBinding::Vec3(x, y, z),
                    _ => LocalBinding::Scalar(locals[0], f.ret_ty.clone()),
                };
                fb.bindings.insert("result".to_string(), binding);
                fb.emit_contract_assert(ens, abi_codes::ERR_ENSURES_FAILED, "ensures", &f.name, espan.line)?;
                for &l in &locals {
                    fb.insns.push(Instruction::LocalGet(l));
                }
            } else {
                fb.emit_contract_assert(ens, abi_codes::ERR_ENSURES_FAILED, "ensures", &f.name, espan.line)?;
            }
        }
        code.function(&fb.finish());
    }

    // Emit vsd_init: initialize all state slots (unless host pre-populated overrides), then run on_init
    {
        let mut fb = FnBuilder::new(checked, &user_fn_indices, 0, &mut contracts);
        fb.returns_abi_ok = true;
        fb.insns.push(Instruction::I32Const(mem_layout::STATE_INIT_FLAG as i32));
        fb.insns.push(Instruction::I32Load(FnBuilder::mem_arg(0)));
        fb.insns.push(Instruction::I32Eqz);
        fb.insns.push(Instruction::If(BlockType::Empty));
        for slot in &checked.state_slots {
            match &slot.default {
                StateDefault::I32(v) => {
                    fb.insns.push(Instruction::I32Const(slot.offset as i32));
                    fb.insns.push(Instruction::I32Const(*v));
                    fb.insns.push(Instruction::I32Store(FnBuilder::mem_arg(0)));
                }
                StateDefault::Bool(b) => {
                    fb.insns.push(Instruction::I32Const(slot.offset as i32));
                    fb.insns.push(Instruction::I32Const(if *b { 1 } else { 0 }));
                    fb.insns.push(Instruction::I32Store(FnBuilder::mem_arg(0)));
                }
                StateDefault::Str(id) => {
                    fb.insns.push(Instruction::I32Const(slot.offset as i32));
                    fb.insns.push(Instruction::I32Const(*id));
                    fb.insns.push(Instruction::I32Store(FnBuilder::mem_arg(0)));
                }
                StateDefault::Entity(id) => {
                    fb.insns.push(Instruction::I32Const(slot.offset as i32));
                    fb.insns.push(Instruction::I32Const(*id as i32));
                    fb.insns.push(Instruction::I32Store(FnBuilder::mem_arg(0)));
                }
                StateDefault::F32(v) => {
                    fb.insns.push(Instruction::I32Const(slot.offset as i32));
                    fb.insns.push(Instruction::F32Const((*v).into()));
                    fb.insns.push(Instruction::F32Store(FnBuilder::mem_arg(0)));
                }
                StateDefault::Vec3(arr) => {
                    for (k, &v) in arr.iter().enumerate() {
                        fb.insns.push(Instruction::I32Const(slot.offset as i32 + (k as i32) * 4));
                        fb.insns.push(Instruction::F32Const(v.into()));
                        fb.insns.push(Instruction::F32Store(FnBuilder::mem_arg(0)));
                    }
                }
                StateDefault::EmptyList => {
                    fb.insns.push(Instruction::I32Const(slot.offset as i32));
                    fb.insns.push(Instruction::I32Const(0));
                    fb.insns.push(Instruction::I32Store(FnBuilder::mem_arg(0)));
                }
            }
        }
        fb.insns.push(Instruction::End);
        for item in &checked.program.items {
            if let TopItem::Event(EventDecl { kind: EventKind::Init, body, .. }) = item {
                fb.emit_block(body, false)?;
            }
        }
        fb.insns.push(Instruction::I32Const(abi_codes::OK));
        code.function(&fb.finish());
    }

    // Emit vsd_tick(dt: f32)
    {
        let mut fb = FnBuilder::new(checked, &user_fn_indices, 1, &mut contracts);
        fb.returns_abi_ok = true;
        for item in &checked.program.items {
            if let TopItem::Event(EventDecl { kind: EventKind::Tick(dt_name), body, .. }) = item {
                fb.bindings.insert(dt_name.clone(), LocalBinding::Scalar(0, TypeExpr::F32));
                fb.emit_block(body, false)?;
            }
        }
        fb.insns.push(Instruction::I32Const(abi_codes::OK));
        code.function(&fb.finish());
    }

    // Emit vsd_input()
    {
        let mut fb = FnBuilder::new(checked, &user_fn_indices, 0, &mut contracts);
        fb.returns_abi_ok = true;
        for item in &checked.program.items {
            if let TopItem::Event(EventDecl { kind: EventKind::Input(inp_name), body, .. }) = item {
                fb.bindings.insert(inp_name.clone(), LocalBinding::InputParam);
                fb.emit_block(body, false)?;
            }
        }
        fb.insns.push(Instruction::I32Const(abi_codes::OK));
        code.function(&fb.finish());
    }

    // Emit vsd_collide(a: i32, b: i32, impulse: f32)
    {
        let mut fb = FnBuilder::new(checked, &user_fn_indices, 3, &mut contracts);
        fb.returns_abi_ok = true;
        for item in &checked.program.items {
            if let TopItem::Event(EventDecl { kind: EventKind::Collide(a, b, imp), body, .. }) = item {
                fb.bindings.insert(a.clone(), LocalBinding::Scalar(0, TypeExpr::Entity));
                fb.bindings.insert(b.clone(), LocalBinding::Scalar(1, TypeExpr::Entity));
                fb.bindings.insert(imp.clone(), LocalBinding::Scalar(2, TypeExpr::F32));
                fb.emit_block(body, false)?;
            }
        }
        fb.insns.push(Instruction::I32Const(abi_codes::OK));
        code.function(&fb.finish());
    }

    // Emit vsd_trigger(zone: i32, other: i32)
    {
        let mut fb = FnBuilder::new(checked, &user_fn_indices, 2, &mut contracts);
        fb.returns_abi_ok = true;
        for item in &checked.program.items {
            if let TopItem::Event(EventDecl { kind: EventKind::Trigger(z, o), body, .. }) = item {
                fb.bindings.insert(z.clone(), LocalBinding::Scalar(0, TypeExpr::Entity));
                fb.bindings.insert(o.clone(), LocalBinding::Scalar(1, TypeExpr::Entity));
                fb.emit_block(body, false)?;
            }
        }
        fb.insns.push(Instruction::I32Const(abi_codes::OK));
        code.function(&fb.finish());
    }

    // Emit vsd_check_invariants()
    {
        let mut fb = FnBuilder::new(checked, &user_fn_indices, 0, &mut contracts);
        for item in &checked.program.items {
            if let TopItem::Invariant(inv) = item {
                let cid = fb.contracts.len() as i32;
                fb.contracts.push(ContractMeta {
                    id: cid,
                    kind: "invariant".to_string(),
                    name: inv.name.clone(),
                    line: inv.span.line,
                });
                fb.emit_block(&inv.body, true)?;
                fb.insns.push(Instruction::I32Eqz);
                fb.insns.push(Instruction::If(BlockType::Empty));
                fb.insns.push(Instruction::I32Const(abi_codes::ERR_INVARIANT_FAILED));
                fb.insns.push(Instruction::I32Const(cid));
                fb.insns.push(Instruction::I32Const(inv.span.line as i32));
                fb.insns.push(Instruction::Call(IMP_FAIL));
                fb.insns.push(Instruction::Unreachable);
                fb.insns.push(Instruction::End);
            }
        }
        fb.insns.push(Instruction::I32Const(abi_codes::OK));
        code.function(&fb.finish());
    }

    // Emit vsd_eval_expect(expect_id: i32) -> i32
    {
        let mut fb = FnBuilder::new(checked, &user_fn_indices, 1, &mut contracts);
        for (eid, expr, _) in &checked.expect_exprs {
            fb.insns.push(Instruction::LocalGet(0));
            fb.insns.push(Instruction::I32Const(*eid));
            fb.insns.push(Instruction::I32Eq);
            fb.insns.push(Instruction::If(BlockType::Empty));
            fb.cur_depth += 1;
            fb.emit_expr(expr)?;
            fb.insns.push(Instruction::Return);
            fb.cur_depth -= 1;
            fb.insns.push(Instruction::End);
        }
        fb.insns.push(Instruction::I32Const(0));
        code.function(&fb.finish());
    }

    checked.contracts = contracts;

    let mut module = Module::new();
    module.section(&types);
    module.section(&imports);
    module.section(&functions);
    module.section(&memories);
    module.section(&exports);
    module.section(&code);

    Ok(module.finish())
}
