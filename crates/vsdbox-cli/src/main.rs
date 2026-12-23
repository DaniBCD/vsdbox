mod mcp;

use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;
use vsdbox_abi::{CheckReport, VerifyReport};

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
        Commands::Verify { file, json } => run_verify(file, json),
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
    let src = match std::fs::read_to_string(&file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: failed to read '{}': {}", fname, e);
            return ExitCode::FAILURE;
        }
    };

    let t0 = Instant::now();
    match vsdbox_dsl::compile_source(&src, Some(&fname)) {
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
                    eprintln!(
                        "  [{}] {}:{} - {}",
                        d.code,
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

fn run_verify(file: PathBuf, json: bool) -> ExitCode {
    let fname = file.display().to_string();
    let src = match std::fs::read_to_string(&file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: failed to read '{}': {}", fname, e);
            return ExitCode::FAILURE;
        }
    };

    let t0 = Instant::now();
    let game = match vsdbox_dsl::compile_source(&src, Some(&fname)) {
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
                    eprintln!(
                        "  [{}] {}:{} - {}",
                        d.code,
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
    let rep = vsdbox_sim::verify_game(&game, compile_ms);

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
                    eprintln!("    first failure at tick {}: [{}] {}", fail.ticks_run, err.code, err.details);
                }
            }
        }
    }

    if rep.verdict == "PASS" {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
