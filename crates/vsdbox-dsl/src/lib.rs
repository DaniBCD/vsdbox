pub mod ast;
pub mod checker;
pub mod codegen;
pub mod ir;
pub mod lexer;
pub mod parser;
pub mod pkg;

use crate::ast::{Program, TopItem};
use crate::checker::check_program;
use crate::codegen::compile_to_wasm;
use crate::ir::CompiledGame;
use crate::lexer::tokenize;
use crate::parser::Parser;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use vsdbox_abi::Diagnostic;

fn compile_program(
    program: Program,
    default_file: Option<&str>,
) -> Result<(CompiledGame, Vec<PathBuf>), Vec<Diagnostic>> {
    let attach_file = |mut d: Diagnostic| {
        if d.file.is_none() {
            d.file = default_file.map(|s| s.to_string());
        }
        d
    };

    let mut checked = check_program(program)
        .map_err(|ds| ds.into_iter().map(attach_file).collect::<Vec<_>>())?;
    let wasm = compile_to_wasm(&mut checked).map_err(|d| vec![attach_file(d)])?;
    let asset_deps = checked.asset_deps;

    Ok((
        CompiledGame {
            world: checked.world,
            parts: checked.parts,
            rigs: checked.rigs,
            textures: checked.textures,
            part_aabbs: checked.part_aabbs,
            part_order: checked.part_order,
            geometry_reports: checked.geometry_reports,
            spatial_warnings: checked.spatial_warnings,
            prefabs: checked.prefabs,
            entities: checked.entities,
            groups: checked.groups,
            hud_widgets: checked.hud_widgets,
            joints: checked.joints,
            player: checked.player,
            cameras: checked.cameras,
            lights: checked.lights,
            state_slots: checked.state_slots,
            strings: checked.strings,
            contracts: checked.contracts,
            scenarios: checked.scenarios,
            fuzzes: checked.fuzzes,
            wasm,
        },
        asset_deps,
    ))
}

/// Compile a single in-memory `.vsd` source string through Layer 1.
/// For multi-file games using `import "..."`, use [`compile_file`] or [`compile_file_with_deps`].
pub fn compile_source(src: &str, filename: Option<&str>) -> Result<CompiledGame, Vec<Diagnostic>> {
    let attach_file = |mut d: Diagnostic| {
        if d.file.is_none() {
            d.file = filename.map(|s| s.to_string());
        }
        d
    };

    let tokens = tokenize(src).map_err(|d| vec![attach_file(d)])?;
    let mut parser = Parser::new(tokens);
    let program = parser.parse_program().map_err(|d| vec![attach_file(d)])?;

    for item in &program.items {
        if let TopItem::Import(imp) = item {
            return Err(vec![attach_file(Diagnostic::error(
                "E_IMPORT_REQUIRES_FILE",
                format!(
                    "`import \"{}\"` requires compiling from a file path on disk",
                    imp.path
                ),
                Some(imp.span.line),
                Some(imp.span.col),
                Some("Pass a file path (e.g. `vsdbox check main.vsd`) instead of inline source".to_string()),
            ))]);
        }
    }

    compile_program(program, filename).map(|(g, _)| g)
}

/// Compile a `.vsd` entry file on disk, recursively resolving all `import "..."` modules.
pub fn compile_file(path: &Path) -> Result<CompiledGame, Vec<Diagnostic>> {
    let (game, _deps) = compile_file_with_deps(path)?;
    Ok(game)
}

/// Compile a `.vsd` entry file on disk, returning both the compiled game and the ordered list
/// of all files loaded (root + all transitive `import`s + imported `.glb` assets) for hot-reload.
pub fn compile_file_with_deps(path: &Path) -> Result<(CompiledGame, Vec<PathBuf>), Vec<Diagnostic>> {
    let mut merged_items = Vec::new();
    let mut merged_item_files = Vec::new();
    let mut loaded = HashSet::new();
    let mut active_stack = Vec::new();
    let mut dep_order = Vec::new();

    load_module_recursive(
        path,
        None,
        &mut merged_items,
        &mut merged_item_files,
        &mut loaded,
        &mut active_stack,
        &mut dep_order,
    )?;

    let root_label = path.display().to_string();
    let (game, asset_deps) = compile_program(
        Program {
            items: merged_items,
            item_files: merged_item_files,
        },
        Some(&root_label),
    )?;
    for dep in asset_deps {
        if !dep_order.contains(&dep) {
            dep_order.push(dep);
        }
    }
    Ok((game, dep_order))
}

fn resolve_import_path(base_dir: &Path, raw: &str) -> PathBuf {
    let direct = base_dir.join(raw);
    if direct.is_file() {
        return direct;
    }
    if direct.extension().is_none() {
        let with_ext = direct.with_extension("vsd");
        if with_ext.is_file() {
            return with_ext;
        }
    }
    direct
}

fn load_module_recursive(
    path: &Path,
    import_site: Option<(&str, usize, usize)>,
    out_items: &mut Vec<TopItem>,
    out_item_files: &mut Vec<Option<String>>,
    loaded: &mut HashSet<PathBuf>,
    active_stack: &mut Vec<PathBuf>,
    dep_order: &mut Vec<PathBuf>,
) -> Result<(), Vec<Diagnostic>> {
    let display_path = path.display().to_string();
    let canonical = match std::fs::canonicalize(path) {
        Ok(c) => c,
        Err(e) => {
            let (file, line, col) = match import_site {
                Some((f, l, c)) => (Some(f.to_string()), Some(l), Some(c)),
                None => (Some(display_path.clone()), None, None),
            };
            let mut diag = Diagnostic::error(
                "E_IMPORT_NOT_FOUND",
                format!("cannot open '{}': {}", display_path, e),
                line,
                col,
                Some("Check that the imported file path exists relative to the importing `.vsd` file".to_string()),
            );
            diag.file = file;
            return Err(vec![diag]);
        }
    };

    if active_stack.contains(&canonical) {
        let mut chain: Vec<String> = active_stack
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        chain.push(canonical.display().to_string());
        let (file, line, col) = match import_site {
            Some((f, l, c)) => (Some(f.to_string()), Some(l), Some(c)),
            None => (Some(display_path.clone()), None, None),
        };
        let mut diag = Diagnostic::error(
            "E_IMPORT_CYCLE",
            format!("cyclic import detected: {}", chain.join(" -> ")),
            line,
            col,
            Some("Break the cycle by extracting shared parts/functions into a common module".to_string()),
        );
        diag.file = file;
        return Err(vec![diag]);
    }

    // Diamond imports: include each canonical file at most once (at first encounter)
    if loaded.contains(&canonical) {
        return Ok(());
    }

    let attach_file = |mut d: Diagnostic| {
        if d.file.is_none() {
            d.file = Some(display_path.clone());
        }
        d
    };

    let src = std::fs::read_to_string(&canonical).map_err(|e| {
        vec![attach_file(Diagnostic::error(
            "E_IMPORT_READ",
            format!("failed to read '{}': {}", display_path, e),
            None,
            None,
            None,
        ))]
    })?;

    let tokens = tokenize(&src).map_err(|d| vec![attach_file(d)])?;
    let mut parser = Parser::new(tokens);
    let program = parser.parse_program().map_err(|d| vec![attach_file(d)])?;

    active_stack.push(canonical.clone());
    loaded.insert(canonical.clone());
    dep_order.push(canonical.clone());

    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));

    for item in program.items {
        match item {
            TopItem::Import(imp) => {
                if imp.path.trim().is_empty() {
                    return Err(vec![attach_file(Diagnostic::error(
                        "E_IMPORT_EMPTY",
                        "import path cannot be empty".to_string(),
                        Some(imp.span.line),
                        Some(imp.span.col),
                        Some("Provide a relative path like `import \"arena.vsd\"`".to_string()),
                    ))]);
                }
                let target = resolve_import_path(base_dir, &imp.path);
                load_module_recursive(
                    &target,
                    Some((&display_path, imp.span.line, imp.span.col)),
                    out_items,
                    out_item_files,
                    loaded,
                    active_stack,
                    dep_order,
                )?;
            }
            other => {
                out_items.push(other);
                out_item_files.push(Some(display_path.clone()));
            }
        }
    }

    active_stack.pop();
    Ok(())
}
