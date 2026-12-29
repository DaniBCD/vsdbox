use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::time::Instant;
use vsdbox_abi::{CheckReport, VerifyReport};
use vsdbox_render::{render_snapshot_to_png, resolve_camera, RenderOptions};

const COMPACT_SPEC: &str = include_str!("../../../spec/SPEC.md");

/// Minimal JSON-RPC 2.0 stdio MCP server exposing `vsdbox_spec`, `vsdbox_check`, `vsdbox_verify`, `vsdbox_render`, and `vsdbox_clip`.
pub fn run_mcp_stdio() -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("parse error: {}", e) }
                });
                writeln!(stdout, "{}", err_resp)?;
                stdout.flush()?;
                continue;
            }
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");

        if id.is_none() && method.starts_with("notifications/") {
            continue;
        }

        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "vsdbox", "version": env!("CARGO_PKG_VERSION") }
                }
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": [
                        {
                            "name": "vsdbox_spec",
                            "description": "Return the compact (~1.5k token) .vsd language specification for AI agents.",
                            "inputSchema": { "type": "object", "properties": {} }
                        },
                        {
                            "name": "vsdbox_check",
                            "description": "Run Layer 1 static analysis, geometry checks (watertight, vol, bbox, gaps), and WASM compilation on a .vsd file or inline source.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "path": { "type": "string", "description": "Path to a .vsd file" },
                                    "source": { "type": "string", "description": "Inline .vsd source code (alternative to path)" }
                                }
                            }
                        },
                        {
                            "name": "vsdbox_verify",
                            "description": "Run full Layer 1 + Layer 2 deterministic headless Rapier3D physics simulation, contracts, scenarios, and fuzzing.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "path": { "type": "string", "description": "Path to a .vsd file" },
                                    "source": { "type": "string", "description": "Inline .vsd source code (alternative to path)" },
                                    "capture_dir": { "type": "string", "description": "Optional directory where scenario capture PNGs will be written" }
                                }
                            }
                        },
                        {
                            "name": "vsdbox_render",
                            "description": "Simulate a .vsd game to a specific tick and render a headless PNG image for visual inspection.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "path": { "type": "string", "description": "Path to a .vsd file" },
                                    "source": { "type": "string", "description": "Inline .vsd source code" },
                                    "cam": { "type": "string", "description": "Named camera in .vsd (optional)" },
                                    "at": { "type": "integer", "description": "Tick to simulate to (default 0)" },
                                    "out": { "type": "string", "description": "Output PNG file path" },
                                    "width": { "type": "integer", "description": "Width in pixels (default 800)" },
                                    "height": { "type": "integer", "description": "Height in pixels (default 450)" },
                                    "no_hud": { "type": "boolean", "description": "Disable unified HUD overlay in the output PNG (default false)" }
                                },
                                "required": ["out"]
                            }
                        },
                        {
                            "name": "vsdbox_clip",
                            "description": "Simulate a .vsd scenario or free-run tick range and export an animated GIF clip for visual motion inspection.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "path": { "type": "string", "description": "Path to a .vsd file" },
                                    "source": { "type": "string", "description": "Inline .vsd source code" },
                                    "scenario": { "type": "string", "description": "Scenario name to replay (defaults to first scenario if omitted)" },
                                    "cam": { "type": "string", "description": "Named camera in .vsd (optional)" },
                                    "from": { "type": "integer", "description": "Start tick (default 0)" },
                                    "to": { "type": "integer", "description": "End tick (defaults to scenario length, capped at 360)" },
                                    "fps": { "type": "integer", "description": "Output GIF frame rate 1..30 (default 15)" },
                                    "out": { "type": "string", "description": "Output GIF file path" },
                                    "width": { "type": "integer", "description": "Width in pixels (default 480)" },
                                    "height": { "type": "integer", "description": "Height in pixels (default 270)" },
                                    "no_hud": { "type": "boolean", "description": "Disable unified HUD overlay in the output GIF (default false)" }
                                },
                                "required": ["out"]
                            }
                        }
                    ]
                }
            }),
            "tools/call" => {
                let params = req.get("params").cloned().unwrap_or(Value::Null);
                let tool_name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(Value::Null);
                let text = handle_tool_call(tool_name, &args);
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": text }]
                    }
                })
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("unknown method '{}'", method) }
            }),
        };

        writeln!(stdout, "{}", response)?;
        stdout.flush()?;
    }

    Ok(())
}

fn compile_from_args(
    args: &Value,
) -> Result<Result<vsdbox_dsl::ir::CompiledGame, Vec<vsdbox_abi::Diagnostic>>, String> {
    if let Some(src) = args.get("source").and_then(|s| s.as_str()) {
        return Ok(vsdbox_dsl::compile_source(src, Some("<inline>.vsd")));
    }
    if let Some(path) = args.get("path").and_then(|p| p.as_str()) {
        return Ok(vsdbox_dsl::compile_file(Path::new(path)));
    }
    Err("provide either `path` or `source`".to_string())
}

fn handle_tool_call(name: &str, args: &Value) -> String {
    match name {
        "vsdbox_spec" => COMPACT_SPEC.to_string(),
        "vsdbox_check" => {
            let t0 = Instant::now();
            let compiled = match compile_from_args(args) {
                Ok(v) => v,
                Err(msg) => return json!({ "verdict": "FAIL", "error": msg }).to_string(),
            };
            match compiled {
                Ok(game) => {
                    let rep = CheckReport {
                        verdict: "PASS".to_string(),
                        compile_ms: t0.elapsed().as_millis() as u64,
                        wasm_bytes: game.wasm.len(),
                        geometry: game.geometry_reports,
                        spatial_warnings: game.spatial_warnings,
                        diagnostics: Vec::new(),
                    };
                    serde_json::to_string_pretty(&rep).unwrap_or_default()
                }
                Err(diags) => {
                    let rep = CheckReport {
                        verdict: "FAIL".to_string(),
                        compile_ms: t0.elapsed().as_millis() as u64,
                        wasm_bytes: 0,
                        geometry: Vec::new(),
                        spatial_warnings: Vec::new(),
                        diagnostics: diags,
                    };
                    serde_json::to_string_pretty(&rep).unwrap_or_default()
                }
            }
        }
        "vsdbox_verify" => {
            let cap_dir = args.get("capture_dir").and_then(|s| s.as_str()).map(Path::new);
            let t0 = Instant::now();
            let compiled = match compile_from_args(args) {
                Ok(v) => v,
                Err(msg) => return json!({ "verdict": "FAIL", "error": msg }).to_string(),
            };
            match compiled {
                Ok(game) => {
                    let compile_ms = t0.elapsed().as_millis() as u64;
                    let rep = if let Some(dir) = cap_dir {
                        vsdbox_sim::verify_game_with_captures(&game, compile_ms, |cap, snap| {
                            let cam = resolve_camera(&game, Some(&cap.camera));
                            let _ = render_snapshot_to_png(
                                &game,
                                snap,
                                &cam,
                                RenderOptions::default(),
                                &dir.join(&cap.filename),
                            );
                        })
                    } else {
                        vsdbox_sim::verify_game(&game, compile_ms)
                    };
                    serde_json::to_string_pretty(&rep).unwrap_or_default()
                }
                Err(diags) => {
                    let rep = VerifyReport {
                        verdict: "FAIL".to_string(),
                        compile_ms: t0.elapsed().as_millis() as u64,
                        sim_ms: 0,
                        wasm_bytes: 0,
                        geometry: Vec::new(),
                        spatial_warnings: Vec::new(),
                        diagnostics: diags,
                        scenarios: Vec::new(),
                        fuzz: Vec::new(),
                    };
                    serde_json::to_string_pretty(&rep).unwrap_or_default()
                }
            }
        }
        "vsdbox_render" => {
            let out_str = match args.get("out").and_then(|s| s.as_str()) {
                Some(s) => s,
                None => return json!({ "status": "FAIL", "error": "missing required `out` path" }).to_string(),
            };
            let cam_name = args.get("cam").and_then(|s| s.as_str());
            let at = args.get("at").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let width = args.get("width").and_then(|v| v.as_u64()).unwrap_or(800) as u32;
            let height = args.get("height").and_then(|v| v.as_u64()).unwrap_or(450) as u32;
            let no_hud = args.get("no_hud").and_then(|v| v.as_bool()).unwrap_or(false);

            let t_compile = Instant::now();
            let compiled = match compile_from_args(args) {
                Ok(v) => v,
                Err(msg) => return json!({ "status": "FAIL", "error": msg }).to_string(),
            };
            let game = match compiled {
                Ok(g) => g,
                Err(diags) => return json!({ "status": "FAIL", "diagnostics": diags }).to_string(),
            };
            let compile_ms = t_compile.elapsed().as_millis() as u64;

            let t_sim = Instant::now();
            let snap = match vsdbox_sim::simulate_to_tick(&game, at, None) {
                Ok(s) => s,
                Err(e) => return json!({ "status": "FAIL", "error": e }).to_string(),
            };
            let sim_ms = t_sim.elapsed().as_millis() as u64;

            let cam_cfg = resolve_camera(&game, cam_name);
            match vsdbox_render::render_snapshot_to_png_timed(
                &game,
                &snap,
                &cam_cfg,
                RenderOptions {
                    width,
                    height,
                    show_hud: !no_hud,
                },
                Path::new(out_str),
            ) {
                Ok(timings) => json!({
                    "status": "OK",
                    "out": out_str,
                    "camera": cam_cfg.name,
                    "tick": snap.tick,
                    "width": width,
                    "height": height,
                    "compile_ms": compile_ms,
                    "sim_ms": sim_ms,
                    "draw_ms": timings.draw_ms,
                    "encode_ms": timings.encode_ms,
                    "hud": snap.hud
                })
                .to_string(),
                Err(e) => json!({ "status": "FAIL", "error": e }).to_string(),
            }
        }
        "vsdbox_clip" => {
            let out_str = match args.get("out").and_then(|s| s.as_str()) {
                Some(s) => s,
                None => return json!({ "status": "FAIL", "error": "missing required `out` path" }).to_string(),
            };
            let scenario = args.get("scenario").and_then(|s| s.as_str());
            let cam_name = args.get("cam").and_then(|s| s.as_str());
            let from = args.get("from").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let to = args.get("to").and_then(|v| v.as_u64()).map(|v| v as u32);
            let fps = args.get("fps").and_then(|v| v.as_u64()).unwrap_or(15).clamp(1, 30) as u32;
            let width = args.get("width").and_then(|v| v.as_u64()).unwrap_or(480).clamp(64, 1920) as u32;
            let height = args.get("height").and_then(|v| v.as_u64()).unwrap_or(270).clamp(64, 1080) as u32;
            let no_hud = args.get("no_hud").and_then(|v| v.as_bool()).unwrap_or(false);

            let t_compile = Instant::now();
            let compiled = match compile_from_args(args) {
                Ok(v) => v,
                Err(msg) => return json!({ "status": "FAIL", "error": msg }).to_string(),
            };
            let game = match compiled {
                Ok(g) => g,
                Err(diags) => return json!({ "status": "FAIL", "diagnostics": diags }).to_string(),
            };
            let compile_ms = t_compile.elapsed().as_millis() as u64;

            let default_to = {
                let sc = match scenario {
                    Some(n) => game.scenarios.iter().find(|s| s.name == n),
                    None => game.scenarios.first(),
                };
                sc.map(|s| s.ticks.min(360)).unwrap_or(180)
            };
            let to_tick = to.unwrap_or(default_to).max(from);
            let step_ticks = (game.world.tick_hz.max(1) / fps).max(1);
            let delay_cs = (100u32 / fps).clamp(2, 100) as u16;

            let t_sim = Instant::now();
            let snaps = match vsdbox_sim::simulate_clip_snapshots(
                &game, scenario, from, to_tick, step_ticks,
            ) {
                Ok(s) => s,
                Err(e) => return json!({ "status": "FAIL", "error": e }).to_string(),
            };
            let sim_ms = t_sim.elapsed().as_millis() as u64;

            let cam_cfg = resolve_camera(&game, cam_name);
            let opts = RenderOptions {
                width,
                height,
                show_hud: !no_hud,
            };

            let t_draw = Instant::now();
            let mut frames = Vec::with_capacity(snaps.len());
            for snap in &snaps {
                frames.push(vsdbox_render::render_snapshot_rgba(&game, snap, &cam_cfg, opts));
            }
            let draw_ms = t_draw.elapsed().as_millis() as u64;

            let t_enc = Instant::now();
            match vsdbox_render::gif::encode_gif_file(
                width as u16,
                height as u16,
                delay_cs,
                &frames,
                Path::new(out_str),
            ) {
                Ok(bytes_written) => json!({
                    "status": "OK",
                    "out": out_str,
                    "camera": cam_cfg.name,
                    "from_tick": from,
                    "to_tick": to_tick,
                    "fps": fps,
                    "frames": frames.len(),
                    "width": width,
                    "height": height,
                    "bytes": bytes_written,
                    "compile_ms": compile_ms,
                    "sim_ms": sim_ms,
                    "draw_ms": draw_ms,
                    "encode_ms": t_enc.elapsed().as_millis() as u64
                })
                .to_string(),
                Err(e) => json!({ "status": "FAIL", "error": e }).to_string(),
            }
        }
        other => json!({ "verdict": "FAIL", "error": format!("unknown tool '{}'", other) }).to_string(),
    }
}
