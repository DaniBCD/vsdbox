pub mod ast;
pub mod checker;
pub mod codegen;
pub mod ir;
pub mod lexer;
pub mod parser;
pub mod pkg;

use crate::checker::check_program;
use crate::codegen::compile_to_wasm;
use crate::ir::CompiledGame;
use crate::lexer::tokenize;
use crate::parser::Parser;
use vsdbox_abi::Diagnostic;

/// Compile a `.vsd` source string through Layer 1 (lex -> parse -> static + geometry check -> WASM codegen).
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
    let mut checked = check_program(program).map_err(|ds| ds.into_iter().map(attach_file).collect::<Vec<_>>())?;
    let wasm = compile_to_wasm(&mut checked).map_err(|d| vec![attach_file(d)])?;

    Ok(CompiledGame {
        world: checked.world,
        parts: checked.parts,
        part_aabbs: checked.part_aabbs,
        part_order: checked.part_order,
        geometry_reports: checked.geometry_reports,
        spatial_warnings: checked.spatial_warnings,
        prefabs: checked.prefabs,
        entities: checked.entities,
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
    })
}
