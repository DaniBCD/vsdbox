use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::time::Instant;
use vsdbox_abi::{CheckReport, VerifyReport};
use vsdbox_render::{render_snapshot_to_png, resolve_camera, RenderOptions};

const COMPACT_SPEC: &str = include_str!("../../../spec/SPEC.md");

/// Minimal JSON-RPC 2.0 stdio MCP server exposing `vsdbox_spec`, `vsdbox_check`, `vsdbox_verify`, and `vsdbox_render`.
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
                            "description": "Return the compact (~1.3k token) .vsd language specification for AI agents.",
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
                                    "height": { "type": "integer", "description": "Height in pixels (default 450)" }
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

fn load_source_from_args(args: &Value) -> Result<(String, Option<String>), String> {
    if let Some(src) = args.get("source").and_then(|s| s.as_str()) {
        return Ok((src.to_string(), Some("<inline>.vsd".to_string())));
    }
    if let Some(path) = args.get("path").and_then(|p| p.as_str()) {
        let content = std::fs::read_to_string(Path::new(path))
            .map_err(|e| format!("failed to read '{}': {}", path, e))?;
        return Ok((content, Some(path.to_string())));
    }
    Err("provide either `path` or `source`".to_string())
}

fn handle_tool_call(name: &str, args: &Value) -> String {
    match name {
        "vsdbox_spec" => COMPACT_SPEC.to_string(),
        "vsdbox_check" => {
            let (src, fname) = match load_source_from_args(args) {
                Ok(v) => v,
                Err(msg) => return json!({ "verdict": "FAIL", "error": msg }).to_string(),
            };
            let t0 = Instant::now();
            match vsdbox_dsl::compile_source(&src, fname.as_deref()) {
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
            let (src, fname) = match load_source_from_args(args) {
                Ok(v) => v,
                Err(msg) => return json!({ "verdict": "FAIL", "error": msg }).to_string(),
            };
            let cap_dir = args.get("capture_dir").and_then(|s| s.as_str()).map(Path::new);
            let t0 = Instant::now();
            match vsdbox_dsl::compile_source(&src, fname.as_deref()) {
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
            let (src, fname) = match load_source_from_args(args) {
                Ok(v) => v,
                Err(msg) => return json!({ "status": "FAIL", "error": msg }).to_string(),
            };
            let out_str = match args.get("out").and_then(|s| s.as_str()) {
                Some(s) => s,
                None => return json!({ "status": "FAIL", "error": "missing required `out` path" }).to_string(),
            };
            let cam_name = args.get("cam").and_then(|s| s.as_str());
            let at = args.get("at").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let width = args.get("width").and_then(|v| v.as_u64()).unwrap_or(800) as u32;
            let height = args.get("height").and_then(|v| v.as_u64()).unwrap_or(450) as u32;

            let game = match vsdbox_dsl::compile_source(&src, fname.as_deref()) {
                Ok(g) => g,
                Err(diags) => return json!({ "status": "FAIL", "diagnostics": diags }).to_string(),
            };
            let snap = match vsdbox_sim::simulate_to_tick(&game, at, None) {
                Ok(s) => s,
                Err(e) => return json!({ "status": "FAIL", "error": e }).to_string(),
            };
            let cam_cfg = resolve_camera(&game, cam_name);
            match render_snapshot_to_png(&game, &snap, &cam_cfg, RenderOptions { width, height }, Path::new(out_str)) {
                Ok(()) => json!({
                    "status": "OK",
                    "out": out_str,
                    "camera": cam_cfg.name,
                    "tick": snap.tick,
                    "width": width,
                    "height": height,
                    "hud": snap.hud
                })
                .to_string(),
                Err(e) => json!({ "status": "FAIL", "error": e }).to_string(),
            }
        }
        other => json!({ "verdict": "FAIL", "error": format!("unknown tool '{}'", other) }).to_string(),
    }
}
