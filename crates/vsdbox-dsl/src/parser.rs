use crate::ast::*;
use crate::lexer::{Span, Token, TokenKind};
use vsdbox_abi::Diagnostic;

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, pos: 0 }
    }

    pub fn parse_program(&mut self) -> Result<Program, Diagnostic> {
        let mut items = Vec::new();
        while !self.is_eof() {
            items.push(self.parse_top_item()?);
        }
        Ok(Program {
            items,
            item_files: Vec::new(),
        })
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.pos.min(self.tokens.len() - 1)]
    }

    fn peek_next(&self) -> Option<&Token> {
        self.tokens.get(self.pos + 1)
    }

    fn is_eof(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Eof)
    }

    fn advance(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn check(&self, kind: &TokenKind) -> bool {
        std::mem::discriminant(&self.peek().kind) == std::mem::discriminant(kind)
    }

    fn check_kw(&self, kw: &str) -> bool {
        matches!(&self.peek().kind, TokenKind::Ident(s) if s == kw)
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.check(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn eat_kw(&mut self, kw: &str) -> bool {
        if self.check_kw(kw) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind, expected_str: &str) -> Result<Token, Diagnostic> {
        if self.check(kind) {
            Ok(self.advance())
        } else {
            let tok = self.peek();
            Err(Diagnostic::error(
                "E_PARSE_EXPECTED",
                format!("expected {}, found {:?}", expected_str, tok.kind),
                Some(tok.span.line),
                Some(tok.span.col),
                Some(format!("Insert {} here", expected_str)),
            ))
        }
    }

    fn expect_ident(&mut self, context: &str) -> Result<(String, Span), Diagnostic> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Ident(s) => {
                self.advance();
                Ok((s, tok.span))
            }
            _ => Err(Diagnostic::error(
                "E_PARSE_IDENT",
                format!("expected identifier for {}, found {:?}", context, tok.kind),
                Some(tok.span.line),
                Some(tok.span.col),
                None,
            )),
        }
    }

    fn expect_kw(&mut self, kw: &str) -> Result<Span, Diagnostic> {
        let tok = self.peek().clone();
        if matches!(&tok.kind, TokenKind::Ident(s) if s == kw) {
            self.advance();
            Ok(tok.span)
        } else {
            Err(Diagnostic::error(
                "E_PARSE_KEYWORD",
                format!("expected keyword '{}', found {:?}", kw, tok.kind),
                Some(tok.span.line),
                Some(tok.span.col),
                Some(format!("Use keyword '{}'", kw)),
            ))
        }
    }

    fn parse_top_item(&mut self) -> Result<TopItem, Diagnostic> {
        let tok = self.peek().clone();
        let kw = match &tok.kind {
            TokenKind::Ident(s) => s.as_str(),
            _ => {
                return Err(Diagnostic::error(
                    "E_PARSE_TOP",
                    format!("expected top-level declaration, found {:?}", tok.kind),
                    Some(tok.span.line),
                    Some(tok.span.col),
                    Some("Valid top-level blocks: world, part, prefab, entity, joint, player, camera, state, fn, invariant, on_init, on_tick, on_input, on_collide, on_trigger, scenario, fuzz".to_string()),
                ));
            }
        };

        match kw {
            "import" => Ok(TopItem::Import(self.parse_import()?)),
            "world" => Ok(TopItem::World(self.parse_world()?)),
            "part" => Ok(TopItem::Part(self.parse_part()?)),
            "prefab" => Ok(TopItem::Prefab(self.parse_prefab()?)),
            "entity" => Ok(TopItem::Entity(self.parse_entity()?)),
            "group" => Ok(TopItem::Group(self.parse_group()?)),
            "repeat" => Ok(TopItem::Repeat(self.parse_repeat()?)),
            "hud" => Ok(TopItem::Hud(self.parse_hud()?)),
            "joint" => Ok(TopItem::Joint(self.parse_joint()?)),
            "player" => Ok(TopItem::Player(self.parse_player()?)),
            "camera" => Ok(TopItem::Camera(self.parse_camera()?)),
            "light" => Ok(TopItem::Light(self.parse_light()?)),
            "state" => Ok(TopItem::State(self.parse_state()?)),
            "fn" => Ok(TopItem::Fn(self.parse_fn()?)),
            "invariant" => Ok(TopItem::Invariant(self.parse_invariant()?)),
            "on_init" | "on_tick" | "on_input" | "on_collide" | "on_trigger" => {
                Ok(TopItem::Event(self.parse_event()?))
            }
            "scenario" => Ok(TopItem::Scenario(self.parse_scenario()?)),
            "fuzz" => Ok(TopItem::Fuzz(self.parse_fuzz()?)),
            other => Err(Diagnostic::error(
                "E_UNKNOWN_DECL",
                format!("unknown top-level declaration '{}'", other),
                Some(tok.span.line),
                Some(tok.span.col),
                Some("Run `vsdbox spec` to see all valid top-level declarations".to_string()),
            )),
        }
    }

    fn parse_import(&mut self) -> Result<ImportDecl, Diagnostic> {
        let span = self.expect_kw("import")?;
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Str(path) => {
                self.advance();
                Ok(ImportDecl { path, span })
            }
            _ => Err(Diagnostic::error(
                "E_PARSE_IMPORT",
                format!("expected string path after 'import', found {:?}", tok.kind),
                Some(tok.span.line),
                Some(tok.span.col),
                Some("Use: import \"relative/path.vsd\"".to_string()),
            )),
        }
    }

    fn parse_world(&mut self) -> Result<WorldDecl, Diagnostic> {
        let span = self.expect_kw("world")?;
        let props = self.parse_prop_block()?;
        Ok(WorldDecl { span, props })
    }

    fn parse_decl_params(&mut self) -> Result<Vec<DeclParam>, Diagnostic> {
        let mut params = Vec::new();
        if !self.eat(&TokenKind::LParen) {
            return Ok(params);
        }
        while !self.check(&TokenKind::RParen) && !self.is_eof() {
            let (name, span) = self.expect_ident("parameter name")?;
            let ty = if self.eat(&TokenKind::Colon) {
                Some(self.parse_type()?)
            } else {
                None
            };
            let default = if self.eat(&TokenKind::Eq) {
                Some(self.parse_expr()?)
            } else {
                None
            };
            params.push(DeclParam {
                name,
                ty,
                default,
                span,
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "')'")?;
        Ok(params)
    }

    fn parse_part(&mut self) -> Result<PartDecl, Diagnostic> {
        let span = self.expect_kw("part")?;
        let (name, _) = self.expect_ident("part name")?;
        let params = self.parse_decl_params()?;
        self.expect(&TokenKind::Eq, "'='")?;
        let stages = self.parse_pipe_stages()?;
        Ok(PartDecl {
            name,
            params,
            stages,
            span,
        })
    }

    fn parse_pipe_stages(&mut self) -> Result<Vec<PipeCall>, Diagnostic> {
        let mut stages = vec![self.parse_pipe_call()?];
        while self.eat(&TokenKind::Pipe) {
            stages.push(self.parse_pipe_call()?);
        }
        Ok(stages)
    }

    fn parse_pipe_call(&mut self) -> Result<PipeCall, Diagnostic> {
        let (name, span) = self.expect_ident("geometry operation")?;
        self.expect(&TokenKind::LParen, "'('")?;
        let args = self.parse_call_args()?;
        self.expect(&TokenKind::RParen, "')'")?;
        Ok(PipeCall { name, args, span })
    }

    fn parse_call_args(&mut self) -> Result<Vec<CallArg>, Diagnostic> {
        let mut args = Vec::new();
        while !self.check(&TokenKind::RParen) && !self.is_eof() {
            let span = self.peek().span;
            // Named argument: ident '=' expr (not '==')
            let name = if let TokenKind::Ident(id) = &self.peek().kind {
                if matches!(self.peek_next().map(|t| &t.kind), Some(TokenKind::Eq)) {
                    let n = id.clone();
                    self.advance();
                    self.advance();
                    Some(n)
                } else {
                    None
                }
            } else {
                None
            };
            let value = self.parse_expr()?;
            args.push(CallArg { name, value, span });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        Ok(args)
    }

    fn parse_prefab(&mut self) -> Result<PrefabDecl, Diagnostic> {
        let span = self.expect_kw("prefab")?;
        let (name, _) = self.expect_ident("prefab name")?;
        let params = self.parse_decl_params()?;
        let props = self.parse_prop_block()?;
        Ok(PrefabDecl {
            name,
            params,
            props,
            span,
        })
    }

    fn parse_entity(&mut self) -> Result<EntityDecl, Diagnostic> {
        let span = self.expect_kw("entity")?;
        let name = if self.check(&TokenKind::Colon) {
            "_".to_string()
        } else {
            self.expect_ident("entity name")?.0
        };
        self.expect(&TokenKind::Colon, "':'")?;
        let (prefab, _) = self.expect_ident("prefab name")?;
        let prefab_args = if self.eat(&TokenKind::LParen) {
            let args = self.parse_call_args()?;
            self.expect(&TokenKind::RParen, "')'")?;
            args
        } else {
            Vec::new()
        };
        self.expect_kw("at")?;
        let at = self.parse_expr()?;
        let rot = if self.eat_kw("rot") {
            Some(self.parse_expr()?)
        } else {
            None
        };
        Ok(EntityDecl {
            name,
            prefab,
            prefab_args,
            at,
            rot,
            span,
        })
    }

    fn parse_joint(&mut self) -> Result<JointDecl, Diagnostic> {
        let span = self.expect_kw("joint")?;
        let (name, _) = self.expect_ident("joint name")?;
        self.expect(&TokenKind::Colon, "':'")?;
        let (kind, _) = self.expect_ident("joint kind")?;
        let props = self.parse_prop_block()?;
        Ok(JointDecl {
            name,
            kind,
            props,
            span,
        })
    }

    fn parse_player(&mut self) -> Result<PlayerDecl, Diagnostic> {
        let span = self.expect_kw("player")?;
        let (name, _) = self.expect_ident("player name")?;
        let props = self.parse_prop_block()?;
        Ok(PlayerDecl { name, props, span })
    }

    fn parse_camera(&mut self) -> Result<CameraDecl, Diagnostic> {
        let span = self.expect_kw("camera")?;
        let (name, _) = self.expect_ident("camera name")?;
        let props = self.parse_prop_block()?;
        Ok(CameraDecl { name, props, span })
    }

    fn parse_light(&mut self) -> Result<LightDecl, Diagnostic> {
        let span = self.expect_kw("light")?;
        let (name, _) = self.expect_ident("light name")?;
        let props = self.parse_prop_block()?;
        Ok(LightDecl { name, props, span })
    }

    fn parse_prop_block(&mut self) -> Result<Vec<(String, PropValue, Span)>, Diagnostic> {
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut props = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.is_eof() {
            let (key, span) = self.expect_ident("property name")?;
            self.expect(&TokenKind::Colon, "':'")?;
            let val = self.parse_prop_value()?;
            props.push((key, val, span));
            self.eat(&TokenKind::Comma);
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(props)
    }

    fn parse_prop_value(&mut self) -> Result<PropValue, Diagnostic> {
        // `{ field: Type = expr, ... }`
        if self.check(&TokenKind::LBrace) {
            self.advance();
            let mut fields = Vec::new();
            while !self.check(&TokenKind::RBrace) && !self.is_eof() {
                let (name, span) = self.expect_ident("field name")?;
                self.expect(&TokenKind::Colon, "':'")?;
                let ty = self.parse_type()?;
                self.expect(&TokenKind::Eq, "'='")?;
                let default = self.parse_expr()?;
                fields.push(FieldInit { name, ty, default, span });
                self.eat(&TokenKind::Comma);
            }
            self.expect(&TokenKind::RBrace, "'}'")?;
            return Ok(PropValue::Fields(fields));
        }

        // `[ ... ]` -> string list or range list
        if self.check(&TokenKind::LBracket) {
            self.advance();
            if self.check(&TokenKind::RBracket) {
                self.advance();
                return Ok(PropValue::StringList(Vec::new()));
            }
            if matches!(self.peek().kind, TokenKind::Str(_)) {
                let mut list = Vec::new();
                while !self.check(&TokenKind::RBracket) && !self.is_eof() {
                    let tok = self.advance();
                    if let TokenKind::Str(s) = tok.kind {
                        list.push(s);
                    } else {
                        return Err(Diagnostic::error(
                            "E_PARSE_LIST",
                            "expected string literal in list",
                            Some(tok.span.line),
                            Some(tok.span.col),
                            None,
                        ));
                    }
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBracket, "']'")?;
                return Ok(PropValue::StringList(list));
            } else {
                let mut ranges = Vec::new();
                while !self.check(&TokenKind::RBracket) && !self.is_eof() {
                    let lo = self.parse_signed_number()?;
                    self.expect(&TokenKind::DotDot, "'..'")?;
                    let hi = self.parse_signed_number()?;
                    ranges.push((lo, hi));
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBracket, "']'")?;
                return Ok(PropValue::RangeList(ranges));
            }
        }

        // `ident(args)` e.g. `dynamic(mass=850.0)` or `vehicle(target=car)`
        if let TokenKind::Ident(id) = &self.peek().kind {
            if matches!(self.peek_next().map(|t| &t.kind), Some(TokenKind::LParen)) {
                let name = id.clone();
                self.advance();
                self.advance();
                let args = self.parse_call_args()?;
                self.expect(&TokenKind::RParen, "')'")?;
                return Ok(PropValue::Call { name, args });
            }
        }

        let expr = self.parse_expr()?;
        Ok(PropValue::Expr(expr))
    }

    fn parse_signed_number(&mut self) -> Result<f32, Diagnostic> {
        let neg = self.eat(&TokenKind::Minus);
        let tok = self.advance();
        let v = match tok.kind {
            TokenKind::Int(i) => i as f32,
            TokenKind::Float(f) => f,
            other => {
                return Err(Diagnostic::error(
                    "E_PARSE_NUMBER",
                    format!("expected number, found {:?}", other),
                    Some(tok.span.line),
                    Some(tok.span.col),
                    None,
                ));
            }
        };
        Ok(if neg { -v } else { v })
    }

    fn parse_state(&mut self) -> Result<StateDecl, Diagnostic> {
        let span = self.expect_kw("state")?;
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut fields = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.is_eof() {
            let mut hud = false;
            if self.eat(&TokenKind::At) {
                let (attr, aspan) = self.expect_ident("attribute")?;
                if attr == "hud" {
                    hud = true;
                } else {
                    return Err(Diagnostic::error(
                        "E_UNKNOWN_ATTR",
                        format!("unknown state attribute '@{}'", attr),
                        Some(aspan.line),
                        Some(aspan.col),
                        Some("Supported state attribute: @hud".to_string()),
                    ));
                }
            }
            let (name, fspan) = self.expect_ident("state field name")?;
            self.expect(&TokenKind::Colon, "':'")?;
            let ty = self.parse_type()?;
            self.expect(&TokenKind::Eq, "'='")?;
            let default = self.parse_expr()?;
            fields.push(StateField {
                hud,
                name,
                ty,
                default,
                span: fspan,
            });
            self.eat(&TokenKind::Comma);
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(StateDecl { fields, span })
    }

    fn parse_type(&mut self) -> Result<TypeExpr, Diagnostic> {
        let (name, span) = self.expect_ident("type name")?;
        match name.as_str() {
            "i32" => Ok(TypeExpr::I32),
            "f32" => Ok(TypeExpr::F32),
            "bool" => Ok(TypeExpr::Bool),
            "str" => Ok(TypeExpr::Str),
            "vec3" => Ok(TypeExpr::Vec3),
            "color" => Ok(TypeExpr::Color),
            "entity" => Ok(TypeExpr::Entity),
            "opt" => {
                self.expect(&TokenKind::Lt, "'<'")?;
                let inner = self.parse_type()?;
                self.expect(&TokenKind::Gt, "'>'")?;
                Ok(TypeExpr::Opt(Box::new(inner)))
            }
            "list" => {
                self.expect(&TokenKind::Lt, "'<'")?;
                let inner = self.parse_type()?;
                self.expect(&TokenKind::Comma, "','")?;
                let tok = self.advance();
                let n = match tok.kind {
                    TokenKind::Int(v) if v > 0 => v as usize,
                    _ => {
                        return Err(Diagnostic::error(
                            "E_PARSE_LIST_CAP",
                            "list<T, N> requires a positive integer capacity N",
                            Some(tok.span.line),
                            Some(tok.span.col),
                            Some("Example: list<entity, 32>".to_string()),
                        ));
                    }
                };
                self.expect(&TokenKind::Gt, "'>'")?;
                Ok(TypeExpr::List(Box::new(inner), n))
            }
            other => Err(Diagnostic::error(
                "E_UNKNOWN_TYPE",
                format!("unknown type '{}'", other),
                Some(span.line),
                Some(span.col),
                Some("Valid types: i32, f32, bool, str, vec3, color, entity, opt<T>, list<T, N>".to_string()),
            )),
        }
    }

    fn parse_fn(&mut self) -> Result<FnDecl, Diagnostic> {
        let span = self.expect_kw("fn")?;
        let (name, _) = self.expect_ident("function name")?;
        self.expect(&TokenKind::LParen, "'('")?;
        let mut params = Vec::new();
        while !self.check(&TokenKind::RParen) && !self.is_eof() {
            let (pname, pspan) = self.expect_ident("parameter name")?;
            self.expect(&TokenKind::Colon, "':'")?;
            let pty = self.parse_type()?;
            params.push((pname, pty, pspan));
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "')'")?;
        let ret_ty = if self.eat(&TokenKind::Arrow) {
            self.parse_type()?
        } else {
            TypeExpr::Unit
        };
        let mut requires = None;
        let mut ensures = None;
        loop {
            if self.check_kw("requires") {
                let rspan = self.advance().span;
                requires = Some((self.parse_expr()?, rspan));
            } else if self.check_kw("ensures") {
                let espan = self.advance().span;
                ensures = Some((self.parse_expr()?, espan));
            } else {
                break;
            }
        }
        let body = self.parse_block()?;
        Ok(FnDecl {
            name,
            params,
            ret_ty,
            requires,
            ensures,
            body,
            span,
        })
    }

    fn parse_invariant(&mut self) -> Result<InvariantDecl, Diagnostic> {
        let span = self.expect_kw("invariant")?;
        let (name, _) = self.expect_ident("invariant name")?;
        let body = self.parse_block()?;
        Ok(InvariantDecl { name, body, span })
    }

    fn parse_event(&mut self) -> Result<EventDecl, Diagnostic> {
        let (kw, span) = self.expect_ident("event keyword")?;
        let kind = match kw.as_str() {
            "on_init" => EventKind::Init,
            "on_tick" => {
                self.expect(&TokenKind::LParen, "'('")?;
                let (dt, _) = self.expect_ident("dt parameter")?;
                self.expect(&TokenKind::RParen, "')'")?;
                EventKind::Tick(dt)
            }
            "on_input" => {
                self.expect(&TokenKind::LParen, "'('")?;
                let (inp, _) = self.expect_ident("input parameter")?;
                self.expect(&TokenKind::RParen, "')'")?;
                EventKind::Input(inp)
            }
            "on_collide" => {
                self.expect(&TokenKind::LParen, "'('")?;
                let (a, _) = self.expect_ident("first entity")?;
                self.expect(&TokenKind::Comma, "','")?;
                let (b, _) = self.expect_ident("second entity")?;
                self.expect(&TokenKind::Comma, "','")?;
                let (imp, _) = self.expect_ident("impulse parameter")?;
                self.expect(&TokenKind::RParen, "')'")?;
                EventKind::Collide(a, b, imp)
            }
            "on_trigger" => {
                self.expect(&TokenKind::LParen, "'('")?;
                let (z, _) = self.expect_ident("zone entity")?;
                self.expect(&TokenKind::Comma, "','")?;
                let (o, _) = self.expect_ident("other entity")?;
                self.expect(&TokenKind::RParen, "')'")?;
                EventKind::Trigger(z, o)
            }
            _ => unreachable!(),
        };
        let body = self.parse_block()?;
        Ok(EventDecl { kind, body, span })
    }

    fn parse_repeat_item(&mut self) -> Result<RepeatItem, Diagnostic> {
        if self.check_kw("repeat") {
            Ok(RepeatItem::Repeat(self.parse_repeat()?))
        } else {
            Ok(RepeatItem::Entity(self.parse_entity()?))
        }
    }

    fn parse_repeat(&mut self) -> Result<RepeatDecl, Diagnostic> {
        let span = self.expect_kw("repeat")?;
        let (var, _) = self.expect_ident("repeat loop variable")?;
        self.expect_kw("in")?;
        let start = self.parse_expr()?;
        self.expect(&TokenKind::DotDot, "'..'")?;
        let end = self.parse_expr()?;
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut items = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.is_eof() {
            items.push(self.parse_repeat_item()?);
            self.eat(&TokenKind::Comma);
            self.eat(&TokenKind::Semi);
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(RepeatDecl {
            var,
            start,
            end,
            items,
            span,
        })
    }

    fn parse_group(&mut self) -> Result<GroupDecl, Diagnostic> {
        let span = self.expect_kw("group")?;
        let (name, _) = self.expect_ident("group name")?;
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut items = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.is_eof() {
            items.push(self.parse_repeat_item()?);
            self.eat(&TokenKind::Comma);
            self.eat(&TokenKind::Semi);
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(GroupDecl { name, items, span })
    }

    fn parse_hud(&mut self) -> Result<HudDecl, Diagnostic> {
        let span = self.expect_kw("hud")?;
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut widgets = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.is_eof() {
            let (kind, wspan) = self.expect_ident("hud widget kind (bar, text, table, banner)")?;
            let (field, _) = self.expect_ident("state field name")?;
            let mut props = Vec::new();
            while !self.check(&TokenKind::RBrace) && !self.is_eof() {
                if self.eat(&TokenKind::Comma) || self.eat(&TokenKind::Semi) {
                    continue;
                }
                let is_prop = matches!(&self.peek().kind, TokenKind::Ident(_))
                    && matches!(
                        self.peek_next().map(|t| &t.kind),
                        Some(TokenKind::Eq | TokenKind::Colon)
                    );
                if !is_prop {
                    break;
                }
                let (pk, pspan) = self.expect_ident("hud property name")?;
                if !self.eat(&TokenKind::Eq) {
                    self.expect(&TokenKind::Colon, "'=' or ':'")?;
                }
                let pv = self.parse_expr()?;
                props.push((pk, pv, pspan));
            }
            widgets.push(HudWidgetDecl {
                kind,
                field,
                props,
                span: wspan,
            });
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(HudDecl { widgets, span })
    }

    fn parse_scenario(&mut self) -> Result<ScenarioDecl, Diagnostic> {
        let span = self.expect_kw("scenario")?;
        let (name, _) = self.expect_ident("scenario name")?;
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut seed = None;
        let mut init_overrides = Vec::new();
        let mut ticks = 120u32;
        let mut inputs = Vec::new();
        let mut expects = Vec::new();
        let mut captures = Vec::new();

        while !self.check(&TokenKind::RBrace) && !self.is_eof() {
            let (key, kspan) = self.expect_ident("scenario field")?;
            self.expect(&TokenKind::Colon, "':'")?;
            match key.as_str() {
                "seed" => {
                    let tok = self.advance();
                    if let TokenKind::Int(v) = tok.kind {
                        seed = Some(v.max(0) as u64);
                    } else {
                        return Err(Diagnostic::error("E_PARSE_SEED", "seed must be an integer", Some(tok.span.line), Some(tok.span.col), None));
                    }
                }
                "init" => {
                    self.expect(&TokenKind::LBrace, "'{'")?;
                    while !self.check(&TokenKind::RBrace) && !self.is_eof() {
                        let (fk, fspan) = self.expect_ident("state field name")?;
                        self.expect(&TokenKind::Colon, "':'")?;
                        let fv = self.parse_expr()?;
                        init_overrides.push((fk, fv, fspan));
                        self.eat(&TokenKind::Comma);
                    }
                    self.expect(&TokenKind::RBrace, "'}'")?;
                }
                "ticks" => {
                    let tok = self.advance();
                    if let TokenKind::Int(v) = tok.kind {
                        ticks = v.max(1) as u32;
                    } else {
                        return Err(Diagnostic::error("E_PARSE_TICKS", "ticks must be a positive integer", Some(tok.span.line), Some(tok.span.col), None));
                    }
                }
                "inputs" => {
                    self.expect(&TokenKind::LBracket, "'['")?;
                    while !self.check(&TokenKind::RBracket) && !self.is_eof() {
                        let ispan = self.expect_kw("at")?;
                        let start = self.expect_u32("start tick")?;
                        let end = if self.eat(&TokenKind::DotDot) {
                            self.expect_u32("end tick")?
                        } else {
                            start + 1
                        };
                        self.expect(&TokenKind::FatArrow, "'=>'")?;
                        self.expect(&TokenKind::LBrace, "'{'")?;
                        let mut fields = Vec::new();
                        while !self.check(&TokenKind::RBrace) && !self.is_eof() {
                            let (fk, _) = self.expect_ident("input field")?;
                            self.expect(&TokenKind::Colon, "':'")?;
                            let fv = self.parse_expr()?;
                            fields.push((fk, fv));
                            self.eat(&TokenKind::Comma);
                        }
                        self.expect(&TokenKind::RBrace, "'}'")?;
                        inputs.push(TimedInput {
                            start_tick: start,
                            end_tick: end,
                            fields,
                            span: ispan,
                        });
                        self.eat(&TokenKind::Comma);
                    }
                    self.expect(&TokenKind::RBracket, "']'")?;
                }
                "expect" => {
                    expects.extend(self.parse_expect_list()?);
                }
                "capture" => {
                    self.expect(&TokenKind::LBracket, "'['")?;
                    while !self.check(&TokenKind::RBracket) && !self.is_eof() {
                        let cspan = self.expect_kw("at")?;
                        let tick = self.expect_u32("capture tick")?;
                        self.expect_kw("cam")?;
                        let (camera, _) = self.expect_ident("camera name")?;
                        self.expect(&TokenKind::Arrow, "'->'")?;
                        let tok = self.advance();
                        let filename = match tok.kind {
                            TokenKind::Str(s) => s,
                            _ => {
                                return Err(Diagnostic::error(
                                    "E_PARSE_CAPTURE",
                                    "expected output filename string",
                                    Some(tok.span.line),
                                    Some(tok.span.col),
                                    None,
                                ));
                            }
                        };
                        captures.push(CaptureClause {
                            tick,
                            camera,
                            filename,
                            span: cspan,
                        });
                        self.eat(&TokenKind::Comma);
                    }
                    self.expect(&TokenKind::RBracket, "']'")?;
                }
                other => {
                    return Err(Diagnostic::error(
                        "E_UNKNOWN_SCENARIO_FIELD",
                        format!("unknown scenario field '{}'", other),
                        Some(kspan.line),
                        Some(kspan.col),
                        Some("Valid fields: seed, init, ticks, inputs, expect, capture".to_string()),
                    ));
                }
            }
            self.eat(&TokenKind::Comma);
        }
        self.expect(&TokenKind::RBrace, "'}'")?;

        Ok(ScenarioDecl {
            name,
            seed,
            init_overrides,
            ticks,
            inputs,
            expects,
            captures,
            span,
        })
    }

    fn parse_fuzz(&mut self) -> Result<FuzzDecl, Diagnostic> {
        let span = self.expect_kw("fuzz")?;
        let (name, _) = self.expect_ident("fuzz name")?;
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut runs = 10u32;
        let mut ticks = 240u32;
        let mut actions = Vec::new();
        let mut expects = Vec::new();

        while !self.check(&TokenKind::RBrace) && !self.is_eof() {
            let (key, kspan) = self.expect_ident("fuzz field")?;
            self.expect(&TokenKind::Colon, "':'")?;
            match key.as_str() {
                "runs" => runs = self.expect_u32("fuzz runs")?,
                "ticks" => ticks = self.expect_u32("fuzz ticks")?,
                "actions" => {
                    if let PropValue::StringList(list) = self.parse_prop_value()? {
                        actions = list;
                    } else {
                        return Err(Diagnostic::error("E_PARSE_ACTIONS", "actions must be a list of strings", Some(kspan.line), Some(kspan.col), None));
                    }
                }
                "expect" => expects.extend(self.parse_expect_list()?),
                other => {
                    return Err(Diagnostic::error(
                        "E_UNKNOWN_FUZZ_FIELD",
                        format!("unknown fuzz field '{}'", other),
                        Some(kspan.line),
                        Some(kspan.col),
                        Some("Valid fields: runs, ticks, actions, expect".to_string()),
                    ));
                }
            }
            self.eat(&TokenKind::Comma);
        }
        self.expect(&TokenKind::RBrace, "'}'")?;

        Ok(FuzzDecl {
            name,
            runs,
            ticks,
            actions,
            expects,
            span,
        })
    }

    fn parse_expect_list(&mut self) -> Result<Vec<ExpectClause>, Diagnostic> {
        self.expect(&TokenKind::LBracket, "'['")?;
        let mut list = Vec::new();
        while !self.check(&TokenKind::RBracket) && !self.is_eof() {
            let (kw, espan) = self.expect_ident("expect clause")?;
            match kw.as_str() {
                "within" => {
                    let ticks = self.expect_u32("within ticks")?;
                    self.expect(&TokenKind::FatArrow, "'=>'")?;
                    let cond = self.parse_expr()?;
                    list.push(ExpectClause::Within {
                        ticks,
                        cond,
                        span: espan,
                    });
                }
                "always" => {
                    self.expect(&TokenKind::FatArrow, "'=>'")?;
                    if self.eat_kw("all_invariants_hold") {
                        list.push(ExpectClause::AllInvariantsHold { span: espan });
                    } else {
                        let cond = self.parse_expr()?;
                        list.push(ExpectClause::Always { cond, span: espan });
                    }
                }
                "no_tunneling" => {
                    self.expect(&TokenKind::LParen, "'('")?;
                    let (entity, _) = self.expect_ident("entity name")?;
                    self.expect(&TokenKind::RParen, "')'")?;
                    list.push(ExpectClause::NoTunneling {
                        entity,
                        span: espan,
                    });
                }
                other => {
                    return Err(Diagnostic::error(
                        "E_UNKNOWN_EXPECT",
                        format!("unknown expect clause '{}'", other),
                        Some(espan.line),
                        Some(espan.col),
                        Some("Valid expect clauses: within N => expr, always => expr, no_tunneling(entity)".to_string()),
                    ));
                }
            }
            self.eat(&TokenKind::Comma);
        }
        self.expect(&TokenKind::RBracket, "']'")?;
        Ok(list)
    }

    fn expect_u32(&mut self, what: &str) -> Result<u32, Diagnostic> {
        let tok = self.advance();
        match tok.kind {
            TokenKind::Int(v) if v >= 0 => Ok(v as u32),
            _ => Err(Diagnostic::error(
                "E_PARSE_UINT",
                format!("expected non-negative integer for {}, found {:?}", what, tok.kind),
                Some(tok.span.line),
                Some(tok.span.col),
                None,
            )),
        }
    }

    fn parse_block(&mut self) -> Result<Block, Diagnostic> {
        let lbrace = self.expect(&TokenKind::LBrace, "'{'")?;
        let mut stmts = Vec::new();
        let mut tail = None;

        while !self.check(&TokenKind::RBrace) && !self.is_eof() {
            if self.check_kw("while") || self.check_kw("loop") {
                let tok = self.peek();
                return Err(Diagnostic::error(
                    "E_UNBOUNDED_LOOP",
                    "unbounded loops (`while`/`loop`) are forbidden for deterministic termination",
                    Some(tok.span.line),
                    Some(tok.span.col),
                    Some("Use a statically bounded loop instead: `for i in 0..N { if cond { break } }`".to_string()),
                ));
            }
            if self.check_kw("let") {
                stmts.push(self.parse_let()?);
            } else if self.check_kw("if") {
                // Could be statement `if ...` or tail expression `if cond { a } else { b }`
                let is_if_let = matches!(self.peek_next().map(|t| &t.kind), Some(TokenKind::Ident(s)) if s == "let");
                if is_if_let {
                    stmts.push(self.parse_if_let()?);
                } else {
                    let stmt = self.parse_if_stmt()?;
                    // If this is the last item before `}` and has an else with tail expressions, treat as tail expr when appropriate
                    if self.check(&TokenKind::RBrace) {
                        if let Stmt::If { cond, then_block, else_block: Some(eb), span } = stmt {
                            if then_block.stmts.is_empty()
                                && eb.stmts.is_empty()
                                && then_block.tail.is_some()
                                && eb.tail.is_some()
                            {
                                tail = Some(Box::new(Expr::IfExpr {
                                    cond: Box::new(cond),
                                    then_expr: then_block.tail.unwrap(),
                                    else_expr: eb.tail.unwrap(),
                                    span,
                                }));
                                break;
                            }
                            stmts.push(Stmt::If { cond, then_block, else_block: Some(eb), span });
                        } else {
                            stmts.push(stmt);
                        }
                    } else {
                        stmts.push(stmt);
                    }
                }
            } else if self.check_kw("for") {
                stmts.push(self.parse_for()?);
            } else if self.check_kw("return") {
                let rspan = self.advance().span;
                let value = if self.check(&TokenKind::RBrace) || self.check(&TokenKind::Semi) {
                    None
                } else {
                    Some(self.parse_expr()?)
                };
                self.eat(&TokenKind::Semi);
                stmts.push(Stmt::Return { value, span: rspan });
            } else if self.check_kw("break") {
                let bspan = self.advance().span;
                self.eat(&TokenKind::Semi);
                stmts.push(Stmt::Break { span: bspan });
            } else {
                // Expression or assignment (`ident = expr` or `ident.field = expr`)
                let expr = self.parse_expr()?;
                if self.eat(&TokenKind::Eq) {
                    let rhs = self.parse_expr()?;
                    let span = expr.span();
                    let target = match expr {
                        Expr::Ident(name, _) => AssignTarget::Var(name),
                        Expr::Field { object, field, .. } => match *object {
                            Expr::Ident(obj_name, _) => AssignTarget::Field {
                                object: obj_name,
                                field,
                            },
                            _ => {
                                return Err(Diagnostic::error(
                                    "E_BAD_ASSIGN",
                                    "invalid assignment target",
                                    Some(span.line),
                                    Some(span.col),
                                    Some("Assign to a local variable or `state.<field>`".to_string()),
                                ));
                            }
                        },
                        _ => {
                            return Err(Diagnostic::error(
                                "E_BAD_ASSIGN",
                                "invalid assignment target",
                                Some(span.line),
                                Some(span.col),
                                None,
                            ));
                        }
                    };
                    self.eat(&TokenKind::Semi);
                    stmts.push(Stmt::Assign {
                        target,
                        value: rhs,
                        span,
                    });
                } else {
                    let had_semi = self.eat(&TokenKind::Semi);
                    if !had_semi && self.check(&TokenKind::RBrace) {
                        tail = Some(Box::new(expr));
                        break;
                    } else {
                        let span = expr.span();
                        stmts.push(Stmt::Expr { expr, span });
                    }
                }
            }
        }

        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(Block {
            stmts,
            tail,
            span: lbrace.span,
        })
    }

    fn parse_let(&mut self) -> Result<Stmt, Diagnostic> {
        let span = self.expect_kw("let")?;
        let (name, _) = self.expect_ident("variable name")?;
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(&TokenKind::Eq, "'='")?;
        let value = self.parse_expr()?;
        self.eat(&TokenKind::Semi);
        Ok(Stmt::Let {
            name,
            ty,
            value,
            span,
        })
    }

    fn parse_if_let(&mut self) -> Result<Stmt, Diagnostic> {
        let span = self.expect_kw("if")?;
        self.expect_kw("let")?;
        let (name, _) = self.expect_ident("binding name")?;
        self.expect(&TokenKind::Eq, "'='")?;
        let value = self.parse_expr()?;
        let then_block = self.parse_block()?;
        let else_block = if self.eat_kw("else") {
            Some(self.parse_block()?)
        } else {
            None
        };
        Ok(Stmt::IfLet {
            name,
            value,
            then_block,
            else_block,
            span,
        })
    }

    fn parse_if_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        let span = self.expect_kw("if")?;
        let cond = self.parse_expr()?;
        let then_block = self.parse_block()?;
        let else_block = if self.eat_kw("else") {
            if self.check_kw("if") {
                let nested = self.parse_if_stmt()?;
                let nspan = match &nested {
                    Stmt::If { span, .. } => *span,
                    _ => span,
                };
                Some(Block {
                    stmts: vec![nested],
                    tail: None,
                    span: nspan,
                })
            } else {
                Some(self.parse_block()?)
            }
        } else {
            None
        };
        Ok(Stmt::If {
            cond,
            then_block,
            else_block,
            span,
        })
    }

    fn parse_for(&mut self) -> Result<Stmt, Diagnostic> {
        let span = self.expect_kw("for")?;
        let (var, _) = self.expect_ident("loop variable")?;
        self.expect_kw("in")?;
        if self.check_kw("state") {
            self.advance();
            self.expect(&TokenKind::Dot, "'.'")?;
            let (list_field, _) = self.expect_ident("state list field")?;
            let body = self.parse_block()?;
            return Ok(Stmt::ForEach {
                var,
                list_field,
                body,
                span,
            });
        }
        let start = match self.advance() {
            Token { kind: TokenKind::Int(v), .. } => v,
            tok => {
                return Err(Diagnostic::error(
                    "E_LOOP_BOUND",
                    "for-loop start must be a constant integer literal or `state.<list>`",
                    Some(tok.span.line),
                    Some(tok.span.col),
                    Some("Example: `for i in 0..16 { ... }` or `for e in state.hazards { ... }`".to_string()),
                ));
            }
        };
        self.expect(&TokenKind::DotDot, "'..'")?;
        let end = match self.advance() {
            Token { kind: TokenKind::Int(v), .. } => v,
            tok => {
                return Err(Diagnostic::error(
                    "E_LOOP_BOUND",
                    "for-loop end must be a constant integer literal",
                    Some(tok.span.line),
                    Some(tok.span.col),
                    Some("Example: `for i in 0..16 { ... }`".to_string()),
                ));
            }
        };
        let body = self.parse_block()?;
        Ok(Stmt::ForRange {
            var,
            start,
            end,
            body,
            span,
        })
    }

    fn parse_expr(&mut self) -> Result<Expr, Diagnostic> {
        if self.check_kw("if") {
            let span = self.advance().span;
            let cond = self.parse_expr()?;
            self.expect(&TokenKind::LBrace, "'{'")?;
            let then_expr = self.parse_expr()?;
            self.expect(&TokenKind::RBrace, "'}'")?;
            self.expect_kw("else")?;
            self.expect(&TokenKind::LBrace, "'{'")?;
            let else_expr = self.parse_expr()?;
            self.expect(&TokenKind::RBrace, "'}'")?;
            return Ok(Expr::IfExpr {
                cond: Box::new(cond),
                then_expr: Box::new(then_expr),
                else_expr: Box::new(else_expr),
                span,
            });
        }
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_and()?;
        while self.eat(&TokenKind::OrOr) {
            let span = left.span();
            let right = self.parse_and()?;
            left = Expr::Binary {
                op: BinOp::Or,
                left: Box::new(left),
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_equality()?;
        while self.eat(&TokenKind::AndAnd) {
            let span = left.span();
            let right = self.parse_equality()?;
            left = Expr::Binary {
                op: BinOp::And,
                left: Box::new(left),
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    fn parse_equality(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_comparison()?;
        loop {
            let op = if self.eat(&TokenKind::EqEq) {
                BinOp::Eq
            } else if self.eat(&TokenKind::NotEq) {
                BinOp::NotEq
            } else {
                break;
            };
            let span = left.span();
            let right = self.parse_comparison()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_term()?;
        loop {
            let op = if self.eat(&TokenKind::Lt) {
                BinOp::Lt
            } else if self.eat(&TokenKind::LtEq) {
                BinOp::LtEq
            } else if self.eat(&TokenKind::Gt) {
                BinOp::Gt
            } else if self.eat(&TokenKind::GtEq) {
                BinOp::GtEq
            } else {
                break;
            };
            let span = left.span();
            let right = self.parse_term()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    fn parse_term(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_factor()?;
        loop {
            let op = if self.eat(&TokenKind::Plus) {
                BinOp::Add
            } else if self.eat(&TokenKind::Minus) {
                BinOp::Sub
            } else {
                break;
            };
            let span = left.span();
            let right = self.parse_factor()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    fn parse_factor(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_unary()?;
        loop {
            let op = if self.eat(&TokenKind::Star) {
                BinOp::Mul
            } else if self.eat(&TokenKind::Slash) {
                BinOp::Div
            } else if self.eat(&TokenKind::Percent) {
                BinOp::Rem
            } else {
                break;
            };
            let span = left.span();
            let right = self.parse_unary()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, Diagnostic> {
        if self.check(&TokenKind::Minus) {
            let span = self.advance().span;
            let expr = self.parse_unary()?;
            return Ok(Expr::Unary {
                op: UnaryOp::Neg,
                expr: Box::new(expr),
                span,
            });
        }
        if self.check(&TokenKind::Bang) {
            let span = self.advance().span;
            let expr = self.parse_unary()?;
            return Ok(Expr::Unary {
                op: UnaryOp::Not,
                expr: Box::new(expr),
                span,
            });
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expr, Diagnostic> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.eat(&TokenKind::Dot) {
                let (field, fspan) = self.expect_ident("field or method name")?;
                if self.eat(&TokenKind::LParen) {
                    let args = self.parse_call_args()?;
                    self.expect(&TokenKind::RParen, "')'")?;
                    expr = Expr::MethodCall {
                        object: Box::new(expr),
                        method: field,
                        args,
                        span: fspan,
                    };
                } else {
                    expr = Expr::Field {
                        object: Box::new(expr),
                        field,
                        span: fspan,
                    };
                }
            } else if self.check(&TokenKind::Pipe) {
                // Nested pipe expression inside part args: `box(1,1,1) | at(0, 1, 0)`
                let first = match expr {
                    Expr::Call { name, args, span } => PipeCall { name, args, span },
                    Expr::Pipe { stages, .. } => {
                        let mut all = stages;
                        while self.eat(&TokenKind::Pipe) {
                            all.push(self.parse_pipe_call()?);
                        }
                        let span = all[0].span;
                        expr = Expr::Pipe { stages: all, span };
                        continue;
                    }
                    other => {
                        let sp = other.span();
                        return Err(Diagnostic::error(
                            "E_PARSE_PIPE",
                            "left side of `|` must be a geometry primitive or part call",
                            Some(sp.line),
                            Some(sp.col),
                            None,
                        ));
                    }
                };
                let span = first.span;
                let mut stages = vec![first];
                while self.eat(&TokenKind::Pipe) {
                    stages.push(self.parse_pipe_call()?);
                }
                expr = Expr::Pipe { stages, span };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr, Diagnostic> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Int(v) => {
                self.advance();
                Ok(Expr::Int(v, tok.span))
            }
            TokenKind::Float(v) => {
                self.advance();
                Ok(Expr::Float(v, tok.span))
            }
            TokenKind::Str(s) => {
                self.advance();
                Ok(Expr::Str(s, tok.span))
            }
            TokenKind::Ident(ref id) if id == "true" => {
                self.advance();
                Ok(Expr::Bool(true, tok.span))
            }
            TokenKind::Ident(ref id) if id == "false" => {
                self.advance();
                Ok(Expr::Bool(false, tok.span))
            }
            TokenKind::Ident(id) => {
                self.advance();
                if self.eat(&TokenKind::LParen) {
                    let args = self.parse_call_args()?;
                    self.expect(&TokenKind::RParen, "')'")?;
                    Ok(Expr::Call {
                        name: id,
                        args,
                        span: tok.span,
                    })
                } else {
                    Ok(Expr::Ident(id, tok.span))
                }
            }
            TokenKind::LBracket => {
                self.advance();
                if self.eat(&TokenKind::RBracket) {
                    return Ok(Expr::EmptyList(tok.span));
                }
                let mut items = Vec::new();
                while !self.check(&TokenKind::RBracket) && !self.is_eof() {
                    items.push(self.parse_expr()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBracket, "']'")?;
                Ok(Expr::List(items, tok.span))
            }
            TokenKind::LParen => {
                self.advance();
                let first = self.parse_expr()?;
                if self.eat(&TokenKind::Comma) {
                    let second = self.parse_expr()?;
                    if self.eat(&TokenKind::Comma) {
                        let third = self.parse_expr()?;
                        self.expect(&TokenKind::RParen, "')'")?;
                        Ok(Expr::Vec3(
                            Box::new(first),
                            Box::new(second),
                            Box::new(third),
                            tok.span,
                        ))
                    } else {
                        self.expect(&TokenKind::RParen, "')'")?;
                        Ok(Expr::Vec2(Box::new(first), Box::new(second), tok.span))
                    }
                } else {
                    self.expect(&TokenKind::RParen, "')'")?;
                    Ok(first)
                }
            }
            _ => Err(Diagnostic::error(
                "E_PARSE_EXPR",
                format!("unexpected token {:?} in expression", tok.kind),
                Some(tok.span.line),
                Some(tok.span.col),
                None,
            )),
        }
    }
}
