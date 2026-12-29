mod mcp;

use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::Instant;
use vsdbox_abi::{CheckReport, VerifyReport};
use vsdbox_render::{render_snapshot_to_png, resolve_camera, RenderOptions};

const COMPACT_SPEC: &str = include_str!("../../../spec/SPEC.md");

#[derive(Parser)]
#[command(
    name = "vsdbox",
    version,
    about = "Verifiable 3D physics sandbox & unified agent-first DSL (.vsd)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Print the compact (~1.3k token) .vsd DSL specification for AI agents
    Spec,
    /// Run Layer 1 static analysis, 3D geometry checks, and WASM compilation
    Check {
        /// Path to the .vsd source file
        file: PathBuf,
        /// Emit compact JSON diagnostics (agent-friendly)
        #[arg(long)]
        json: bool,
        /// Optional path to export compiled 3D scene geometry as GLB
        #[arg(long)]
        out_glb: Option<PathBuf>,
        /// Optional path to write the compiled deterministic .wasm module
        #[arg(long)]
        out_wasm: Option<PathBuf>,
    },
    /// Run Layer 1 + Layer 2 deterministic Rapier3D headless verification (contracts, scenarios, fuzz)
    Verify {
        /// Path to the .vsd source file
        file: PathBuf,
        /// Emit compact JSON verification report (agent-friendly)
        #[arg(long)]
        json: bool,
        /// Optional directory to render declared `capture:` frames as PNGs during scenario runs
        #[arg(long)]
        capture_dir: Option<PathBuf>,
    },
    /// Simulate up to a specific tick and render a headless PNG from a camera (zero GPU required)
    Render {
        /// Path to the .vsd source file
        file: PathBuf,
        /// Named camera declared in the .vsd file (defaults to first camera or overview)
        #[arg(long)]
        cam: Option<String>,
        /// Simulation tick to render (runs first matching scenario inputs up to this tick)
        #[arg(long, default_value_t = 0)]
        at: u32,
        /// Optional scenario name whose inputs should drive the simulation up to --at
        #[arg(long)]
        scenario: Option<String>,
        /// Output PNG file path
        #[arg(long, default_value = "render.png")]
        out: PathBuf,
        /// Image width in pixels
        #[arg(long, default_value_t = 800)]
        width: u32,
        /// Image height in pixels
        #[arg(long, default_value_t = 450)]
        height: u32,
        /// Disable the unified HUD overlay in the rendered PNG
        #[arg(long)]
        no_hud: bool,
        /// Emit JSON report with separate compile/sim/draw/encode timings
        #[arg(long)]
        json: bool,
    },
    /// Render an animated headless GIF clip of a scenario or tick range (zero GPU, zero ffmpeg)
    Clip {
        /// Path to a .vsd source file or .vsdpkg cartridge
        file: PathBuf,
        /// Named camera declared in the .vsd file (defaults to first camera or overview)
        #[arg(long)]
        cam: Option<String>,
        /// Optional scenario name whose inputs drive the clip (defaults to first scenario)
        #[arg(long)]
        scenario: Option<String>,
        /// Starting simulation tick (inclusive)
        #[arg(long, default_value_t = 0)]
        from: u32,
        /// Ending simulation tick (inclusive; defaults to scenario length, capped at 360)
        #[arg(long)]
        to: Option<u32>,
        /// Output frames per second (1..30)
        #[arg(long, default_value_t = 15)]
        fps: u32,
        /// Frame width in pixels
        #[arg(long, default_value_t = 480)]
        width: u32,
        /// Frame height in pixels
        #[arg(long, default_value_t = 270)]
        height: u32,
        /// Output animated GIF file path
        #[arg(long, default_value = "clip.gif")]
        out: PathBuf,
        /// Disable the unified HUD overlay in the rendered clip
        #[arg(long)]
        no_hud: bool,
        /// Emit JSON report with timings and file size
        #[arg(long)]
        json: bool,
    },
    /// Package a verified .vsd game into a self-contained .vsdpkg cartridge (WASM + GLB + verification manifest)
    Pack {
        /// Path to the .vsd source file
        file: PathBuf,
        /// Output .vsdpkg file path
        #[arg(long)]
        out: PathBuf,
        /// Allow packing even if scenarios/fuzzing are skipped or fail
        #[arg(long)]
        allow_unverified: bool,
        /// Emit JSON manifest after packing
        #[arg(long)]
        json: bool,
    },
    /// Inspect the manifest and verification certificate of a .vsdpkg cartridge
    Inspect {
        /// Path to the .vsdpkg cartridge
        file: PathBuf,
        /// Emit JSON manifest
        #[arg(long)]
        json: bool,
    },
    /// Launch the native Desktop Bevy Launcher (or play a specific .vsd / .vsdpkg file directly)
    Play {
        /// Optional path to a .vsd or .vsdpkg file (omit to open the Games & Mods Library)
        file: Option<PathBuf>,
        /// Watch the .vsd file and hot-reload on save
        #[arg(long)]
        watch: bool,
    },
    /// Start the MCP server over stdio (for Claude Code, Codex, Cursor, etc.)
    Mcp,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Commands::Spec => {
            print!("{}", COMPACT_SPEC);
            ExitCode::SUCCESS
        }
        Commands::Check {
            file,
            json,
            out_glb,
            out_wasm,
        } => run_check(file, json, out_glb, out_wasm),
        Commands::Verify {
            file,
            json,
            capture_dir,
        } => run_verify(file, json, capture_dir),
        Commands::Render {
            file,
            cam,
            at,
            scenario,
            out,
            width,
            height,
            no_hud,
            json,
        } => run_render(file, cam, at, scenario, out, width, height, no_hud, json),
        Commands::Clip {
            file,
            cam,
            scenario,
            from,
            to,
            fps,
            width,
            height,
            out,
            no_hud,
            json,
        } => run_clip(file, cam, scenario, from, to, fps, width, height, out, no_hud, json),
        Commands::Pack {
            file,
            out,
            allow_unverified,
            json,
        } => run_pack(file, out, allow_unverified, json),
        Commands::Inspect { file, json } => run_inspect(file, json),
        Commands::Play { file, watch } => run_play(file, watch),
        Commands::Mcp => match mcp::run_mcp_stdio() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("mcp error: {}", e);
                ExitCode::FAILURE
            }
        },
    }
}

fn run_check(
    file: PathBuf,
    json: bool,
    out_glb: Option<PathBuf>,
    out_wasm: Option<PathBuf>,
) -> ExitCode {
    let fname = file.display().to_string();
    let t0 = Instant::now();
    match vsdbox_dsl::compile_file(&file) {
        Ok(game) => {
            let compile_ms = t0.elapsed().as_millis() as u64;

            if let Some(glb_path) = out_glb {
                let ordered: Vec<(&str, &vsdbox_geom::GeomMesh)> = game
                    .part_order
                    .iter()
                    .filter_map(|name| game.parts.get(name).map(|m| (name.as_str(), m)))
                    .collect();
                let glb = vsdbox_geom::export_scene_glb(&ordered);
                if let Err(e) = std::fs::write(&glb_path, glb) {
                    eprintln!("error: failed to write GLB '{}': {}", glb_path.display(), e);
                    return ExitCode::FAILURE;
                }
            }
            if let Some(wasm_path) = out_wasm {
                if let Err(e) = std::fs::write(&wasm_path, &game.wasm) {
                    eprintln!("error: failed to write WASM '{}': {}", wasm_path.display(), e);
                    return ExitCode::FAILURE;
                }
            }

            let rep = CheckReport {
                verdict: "PASS".to_string(),
                compile_ms,
                wasm_bytes: game.wasm.len(),
                geometry: game.geometry_reports,
                spatial_warnings: game.spatial_warnings,
                diagnostics: Vec::new(),
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else {
                println!(
                    "PASS {} ({} ms, {} bytes WASM, {} parts)",
                    fname,
                    rep.compile_ms,
                    rep.wasm_bytes,
                    rep.geometry.len()
                );
                for g in &rep.geometry {
                    println!(
                        "  - {}: F={} V={} WT={} vol={} bbox={:?}..{:?}",
                        g.part, g.faces, g.verts, g.wt, g.vol, g.bbox[0], g.bbox[1]
                    );
                    for w in &g.warnings {
                        println!("    warning: {}", w);
                    }
                }
                for w in &rep.spatial_warnings {
                    println!("  spatial warning: {}", w);
                }
            }
            ExitCode::SUCCESS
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
            if json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else {
                eprintln!("FAIL {}", fname);
                for d in &rep.diagnostics {
                    let loc_file = d.file.as_deref().unwrap_or(&fname);
                    eprintln!(
                        "  [{}] {}:{}:{} - {}",
                        d.code,
                        loc_file,
                        d.line.unwrap_or(0),
                        d.col.unwrap_or(0),
                        d.message
                    );
                    if let Some(hint) = &d.fix_hint {
                        eprintln!("    hint: {}", hint);
                    }
                }
            }
            ExitCode::FAILURE
        }
    }
}

fn run_verify(file: PathBuf, json: bool, capture_dir: Option<PathBuf>) -> ExitCode {
    let fname = file.display().to_string();
    let t0 = Instant::now();
    let game = match vsdbox_dsl::compile_file(&file) {
        Ok(g) => g,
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
            if json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else {
                eprintln!("FAIL {} (compile error)", fname);
                for d in &rep.diagnostics {
                    let loc_file = d.file.as_deref().unwrap_or(&fname);
                    eprintln!(
                        "  [{}] {}:{}:{} - {}",
                        d.code,
                        loc_file,
                        d.line.unwrap_or(0),
                        d.col.unwrap_or(0),
                        d.message
                    );
                }
            }
            return ExitCode::FAILURE;
        }
    };

    let compile_ms = t0.elapsed().as_millis() as u64;
    let mut rendered_files = Vec::new();
    let rep = if let Some(dir) = capture_dir {
        vsdbox_sim::verify_game_with_captures(&game, compile_ms, |cap, snap| {
            let cam = resolve_camera(&game, Some(&cap.camera));
            let out_path = dir.join(&cap.filename);
            if render_snapshot_to_png(&game, snap, &cam, RenderOptions::default(), &out_path).is_ok() {
                rendered_files.push(out_path.display().to_string());
            }
        })
    } else {
        vsdbox_sim::verify_game(&game, compile_ms)
    };

    if json {
        println!("{}", serde_json::to_string_pretty(&rep).unwrap());
    } else {
        println!(
            "{} {} (compile {} ms, sim {} ms, {} bytes WASM)",
            rep.verdict, fname, rep.compile_ms, rep.sim_ms, rep.wasm_bytes
        );
        for sc in &rep.scenarios {
            println!(
                "  scenario '{}': {} (ticks={}, max_fuel={}, hash={}) hud={:?}",
                sc.name, sc.status, sc.ticks_run, sc.max_fuel_used, sc.state_hash, sc.hud
            );
            if let Some(err) = &sc.error {
                eprintln!("    [{}] {}", err.code, err.details);
                if let Some(hint) = &err.fix_hint {
                    eprintln!("    hint: {}", hint);
                }
            }
        }
        for fz in &rep.fuzz {
            println!(
                "  fuzz '{}': {} ({}/{} runs passed, max_fuel={})",
                fz.name, fz.status, fz.passed, fz.runs, fz.max_fuel_used
            );
            if let Some(fail) = &fz.first_failure {
                if let Some(err) = &fail.error {
                    eprintln!(
                        "    first failure at tick {}: [{}] {}",
                        fail.ticks_run, err.code, err.details
                    );
                }
            }
        }
        for path in &rendered_files {
            println!("  captured: {}", path);
        }
    }

    if rep.verdict == "PASS" {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[allow(clippy::too_many_arguments)]
fn run_render(
    file: PathBuf,
    cam: Option<String>,
    at: u32,
    scenario: Option<String>,
    out: PathBuf,
    width: u32,
    height: u32,
    no_hud: bool,
    json: bool,
) -> ExitCode {
    let fname = file.display().to_string();
    let t_total = Instant::now();
    let t_compile = Instant::now();
    let game = match vsdbox_dsl::compile_file(&file) {
        Ok(g) => g,
        Err(diags) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({ "status": "FAIL", "diagnostics": diags })
                );
            } else {
                for d in diags {
                    let loc_file = d.file.as_deref().unwrap_or(&fname);
                    eprintln!(
                        "  [{}] {}:{}:{} - {}",
                        d.code,
                        loc_file,
                        d.line.unwrap_or(0),
                        d.col.unwrap_or(0),
                        d.message
                    );
                }
            }
            return ExitCode::FAILURE;
        }
    };
    let compile_ms = t_compile.elapsed().as_millis() as u64;

    let t_sim = Instant::now();
    let snap = match vsdbox_sim::simulate_to_tick(&game, at, scenario.as_deref()) {
        Ok(s) => s,
        Err(e) => {
            if json {
                println!("{}", serde_json::json!({ "status": "FAIL", "error": e }));
            } else {
                eprintln!("sim error [{}]: {}", e.code, e.details);
            }
            return ExitCode::FAILURE;
        }
    };
    let sim_ms = t_sim.elapsed().as_millis() as u64;

    let cam_cfg = resolve_camera(&game, cam.as_deref());
    let opts = RenderOptions {
        width,
        height,
        show_hud: !no_hud,
    };
    let timings =
        match vsdbox_render::render_snapshot_to_png_timed(&game, &snap, &cam_cfg, opts, &out) {
            Ok(t) => t,
            Err(e) => {
                if json {
                    println!("{}", serde_json::json!({ "status": "FAIL", "error": e }));
                } else {
                    eprintln!("render error: {}", e);
                }
                return ExitCode::FAILURE;
            }
        };
    let total_ms = t_total.elapsed().as_millis() as u64;

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "status": "OK",
                "out": out.display().to_string(),
                "camera": cam_cfg.name,
                "tick": snap.tick,
                "width": width,
                "height": height,
                "compile_ms": compile_ms,
                "sim_ms": sim_ms,
                "draw_ms": timings.draw_ms,
                "encode_ms": timings.encode_ms,
                "total_ms": total_ms,
                "hud": snap.hud,
            }))
            .unwrap()
        );
    } else {
        println!(
            "RENDERED {} (cam='{}', tick={}, {}x{}, compile={}ms sim={}ms draw={}ms encode={}ms total={}ms) hud={:?}",
            out.display(),
            cam_cfg.name,
            snap.tick,
            width,
            height,
            compile_ms,
            sim_ms,
            timings.draw_ms,
            timings.encode_ms,
            total_ms,
            snap.hud
        );
    }
    ExitCode::SUCCESS
}

#[allow(clippy::too_many_arguments)]
fn run_clip(
    file: PathBuf,
    cam: Option<String>,
    scenario: Option<String>,
    from: u32,
    to: Option<u32>,
    fps: u32,
    width: u32,
    height: u32,
    out: PathBuf,
    no_hud: bool,
    json: bool,
) -> ExitCode {
    let fname = file.display().to_string();
    let t_total = Instant::now();
    let t_compile = Instant::now();

    let is_pkg = file
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.eq_ignore_ascii_case("vsdpkg"))
        .unwrap_or(false);

    let game = if is_pkg {
        match std::fs::read(&file).and_then(|bytes| {
            vsdbox_dsl::pkg::unpack_vsdpkg(&bytes)
                .map(|(_, g, _)| g)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        }) {
            Ok(g) => g,
            Err(e) => {
                if json {
                    println!(
                        "{}",
                        serde_json::json!({ "status": "FAIL", "error": e.to_string() })
                    );
                } else {
                    eprintln!("clip error: failed to open '{}': {}", fname, e);
                }
                return ExitCode::FAILURE;
            }
        }
    } else {
        match vsdbox_dsl::compile_file(&file) {
            Ok(g) => g,
            Err(diags) => {
                if json {
                    println!(
                        "{}",
                        serde_json::json!({ "status": "FAIL", "diagnostics": diags })
                    );
                } else {
                    for d in diags {
                        let loc_file = d.file.as_deref().unwrap_or(&fname);
                        eprintln!(
                            "  [{}] {}:{}:{} - {}",
                            d.code,
                            loc_file,
                            d.line.unwrap_or(0),
                            d.col.unwrap_or(0),
                            d.message
                        );
                    }
                }
                return ExitCode::FAILURE;
            }
        }
    };
    let compile_ms = t_compile.elapsed().as_millis() as u64;

    let fps_clamped = fps.clamp(1, 30);
    let default_to = {
        let sc = match scenario.as_deref() {
            Some(n) => game.scenarios.iter().find(|s| s.name == n),
            None => game.scenarios.first(),
        };
        sc.map(|s| s.ticks.min(360)).unwrap_or(180)
    };
    let to_tick = to.unwrap_or(default_to).max(from);
    let step_ticks = (game.world.tick_hz.max(1) / fps_clamped).max(1);
    let delay_cs = (100u32 / fps_clamped).clamp(2, 100) as u16;

    let t_sim = Instant::now();
    let snaps = match vsdbox_sim::simulate_clip_snapshots(
        &game,
        scenario.as_deref(),
        from,
        to_tick,
        step_ticks,
    ) {
        Ok(s) => s,
        Err(e) => {
            if json {
                println!("{}", serde_json::json!({ "status": "FAIL", "error": e }));
            } else {
                eprintln!("sim error [{}]: {}", e.code, e.details);
            }
            return ExitCode::FAILURE;
        }
    };
    let sim_ms = t_sim.elapsed().as_millis() as u64;

    let cam_cfg = resolve_camera(&game, cam.as_deref());
    let w = width.clamp(64, 1920);
    let h = height.clamp(64, 1080);
    let opts = RenderOptions {
        width: w,
        height: h,
        show_hud: !no_hud,
    };

    let t_draw = Instant::now();
    let mut frames = Vec::with_capacity(snaps.len());
    for snap in &snaps {
        frames.push(vsdbox_render::render_snapshot_rgba(
            &game, snap, &cam_cfg, opts,
        ));
    }
    let draw_ms = t_draw.elapsed().as_millis() as u64;

    let t_enc = Instant::now();
    let bytes_written = match vsdbox_render::gif::encode_gif_file(
        w as u16,
        h as u16,
        delay_cs,
        &frames,
        &out,
    ) {
        Ok(n) => n,
        Err(e) => {
            if json {
                println!("{}", serde_json::json!({ "status": "FAIL", "error": e }));
            } else {
                eprintln!("gif encode error: {}", e);
            }
            return ExitCode::FAILURE;
        }
    };
    let encode_ms = t_enc.elapsed().as_millis() as u64;
    let total_ms = t_total.elapsed().as_millis() as u64;

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "status": "OK",
                "out": out.display().to_string(),
                "camera": cam_cfg.name,
                "from_tick": from,
                "to_tick": to_tick,
                "fps": fps_clamped,
                "frames": frames.len(),
                "width": w,
                "height": h,
                "bytes": bytes_written,
                "compile_ms": compile_ms,
                "sim_ms": sim_ms,
                "draw_ms": draw_ms,
                "encode_ms": encode_ms,
                "total_ms": total_ms,
            }))
            .unwrap()
        );
    } else {
        println!(
            "CLIP {} (cam='{}', ticks={}..{}, {} frames @ {}fps, {}x{}, {:.1} KB, compile={}ms sim={}ms draw={}ms encode={}ms total={}ms)",
            out.display(),
            cam_cfg.name,
            from,
            to_tick,
            frames.len(),
            fps_clamped,
            w,
            h,
            bytes_written as f64 / 1024.0,
            compile_ms,
            sim_ms,
            draw_ms,
            encode_ms,
            total_ms,
        );
    }
    ExitCode::SUCCESS
}

fn run_pack(file: PathBuf, out: PathBuf, allow_unverified: bool, json: bool) -> ExitCode {
    let fname = file.display().to_string();
    let t0 = Instant::now();
    let game = match vsdbox_dsl::compile_file(&file) {
        Ok(g) => g,
        Err(diags) => {
            for d in diags {
                let loc_file = d.file.as_deref().unwrap_or(&fname);
                eprintln!(
                    "  [{}] {}:{}:{} - {}",
                    d.code,
                    loc_file,
                    d.line.unwrap_or(0),
                    d.col.unwrap_or(0),
                    d.message
                );
            }
            return ExitCode::FAILURE;
        }
    };
    let compile_ms = t0.elapsed().as_millis() as u64;

    let rep = vsdbox_sim::verify_game(&game, compile_ms);
    let verified = rep.verdict == "PASS";
    if !verified && !allow_unverified {
        eprintln!(
            "error: verification failed for '{}' (pass --allow-unverified to pack anyway)",
            fname
        );
        return ExitCode::FAILURE;
    }

    let mut hashes = std::collections::BTreeMap::new();
    for sc in &rep.scenarios {
        hashes.insert(sc.name.clone(), sc.state_hash.clone());
    }

    let (manifest, bytes) = match vsdbox_dsl::pkg::pack_vsdpkg(&game, verified, hashes) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("pack error: {}", e);
            return ExitCode::FAILURE;
        }
    };
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    if let Err(e) = std::fs::write(&out, &bytes) {
        eprintln!("error: failed to write '{}': {}", out.display(), e);
        return ExitCode::FAILURE;
    }

    if json {
        println!("{}", serde_json::to_string_pretty(&manifest).unwrap());
    } else {
        println!(
            "PACKED {} ({} bytes total: {} B WASM, {} B GLB, verdict={}, hash={})",
            out.display(),
            bytes.len(),
            manifest.wasm_bytes,
            manifest.glb_bytes,
            manifest.verdict,
            manifest.package_hash
        );
    }
    ExitCode::SUCCESS
}

fn run_inspect(file: PathBuf, json: bool) -> ExitCode {
    let bytes = match std::fs::read(&file) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: failed to read '{}': {}", file.display(), e);
            return ExitCode::FAILURE;
        }
    };
    let manifest = match vsdbox_dsl::pkg::inspect_vsdpkg(&bytes) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("inspect error: {}", e);
            return ExitCode::FAILURE;
        }
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&manifest).unwrap());
    } else {
        println!(
            "vsdpkg '{}' (format v{}, abi {}, verdict={})",
            manifest.title, manifest.format_version, manifest.abi_version, manifest.verdict
        );
        println!(
            "  tick_hz={} seed={} parts={} entities={} wasm={}B glb={}B hash={}",
            manifest.tick_hz,
            manifest.seed,
            manifest.parts_count,
            manifest.entities_count,
            manifest.wasm_bytes,
            manifest.glb_bytes,
            manifest.package_hash
        );
        for (sc, h) in &manifest.scenario_hashes {
            println!("  scenario '{}': state_hash={}", sc, h);
        }
    }
    ExitCode::SUCCESS
}

fn run_play(file: Option<PathBuf>, watch: bool) -> ExitCode {
    let client_bin_name = format!("vsdbox-client{}", std::env::consts::EXE_SUFFIX);
    // Look for sibling `vsdbox-client` (`.exe` on Windows) next to current executable, or on PATH.
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(&client_bin_name)));
    let bin = sibling
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(&client_bin_name));

    let mut cmd = Command::new(&bin);
    if let Some(f) = file {
        cmd.arg(f);
    }
    if watch {
        cmd.arg("--watch");
    }
    match cmd.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => ExitCode::from(status.code().unwrap_or(1) as u8),
        Err(e) => {
            eprintln!(
                "error: failed to launch desktop client '{}': {}\nBuild it with: cargo build --bin vsdbox-client",
                bin.display(),
                e
            );
            ExitCode::FAILURE
        }
    }
}
