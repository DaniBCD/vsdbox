use crate::ir::CompiledGame;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const VSDPKG_MAGIC: &[u8; 4] = b"VSDP";
pub const VSDPKG_VERSION: u32 = 1;
pub const ABI_VERSION: &str = "vsdbox-abi-v1";

const CHUNK_META: [u8; 4] = *b"META";
const CHUNK_GAME: [u8; 4] = *b"GAME";
const CHUNK_WASM: [u8; 4] = *b"WASM";
const CHUNK_GLB: [u8; 4] = *b"GLB ";

/// Self-describing verification certificate and metadata stored in a `.vsdpkg` cartridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VsdPackageManifest {
    pub format_version: u32,
    pub abi_version: String,
    pub title: String,
    pub tick_hz: u32,
    pub seed: u64,
    pub wasm_bytes: usize,
    pub glb_bytes: usize,
    pub parts_count: usize,
    pub entities_count: usize,
    pub verified: bool,
    pub verdict: String,
    pub scenario_hashes: BTreeMap<String, String>,
    pub package_hash: String,
}

fn fnv1a_64(slices: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for slice in slices {
        for &b in *slice {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

fn write_chunk(out: &mut Vec<u8>, tag: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&tag);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
}

/// Pack a compiled (and optionally verified) game into a self-contained `.vsdpkg` binary cartridge.
///
/// Binary layout:
/// - Header: `b"VSDP"` (4B) + `version: u32 LE` (4B)
/// - Chunks: `[tag: 4B][len: u32 LE][payload: len B]`
///   - `META`: JSON `VsdPackageManifest`
///   - `GAME`: JSON `CompiledGame` (scene, prefabs, meshes, state layout, contracts)
///   - `WASM`: raw deterministic `wasm32` bytecode
///   - `GLB `: raw binary glTF 2.0 3D scene
pub fn pack_vsdpkg(
    game: &CompiledGame,
    verified: bool,
    scenario_hashes: BTreeMap<String, String>,
) -> Result<(VsdPackageManifest, Vec<u8>), String> {
    let ordered_parts: Vec<(&str, &vsdbox_geom::GeomMesh)> = game
        .part_order
        .iter()
        .filter_map(|name| game.parts.get(name).map(|m| (name.as_str(), m)))
        .collect();
    let glb_bytes = vsdbox_geom::export_scene_glb(&ordered_parts);
    let game_json = serde_json::to_vec(game).map_err(|e| format!("serialize game error: {}", e))?;

    let digest = fnv1a_64(&[&game_json, &game.wasm, &glb_bytes]);
    let manifest = VsdPackageManifest {
        format_version: VSDPKG_VERSION,
        abi_version: ABI_VERSION.to_string(),
        title: game.world.title.clone(),
        tick_hz: game.world.tick_hz,
        seed: game.world.seed,
        wasm_bytes: game.wasm.len(),
        glb_bytes: glb_bytes.len(),
        parts_count: game.parts.len(),
        entities_count: game.entities.len(),
        verified,
        verdict: if verified { "PASS" } else { "UNVERIFIED" }.to_string(),
        scenario_hashes,
        package_hash: format!("{:016x}", digest),
    };
    let meta_json =
        serde_json::to_vec(&manifest).map_err(|e| format!("serialize manifest error: {}", e))?;

    let mut out = Vec::with_capacity(8 + meta_json.len() + game_json.len() + game.wasm.len() + glb_bytes.len() + 32);
    out.extend_from_slice(VSDPKG_MAGIC);
    out.extend_from_slice(&VSDPKG_VERSION.to_le_bytes());
    write_chunk(&mut out, CHUNK_META, &meta_json);
    write_chunk(&mut out, CHUNK_GAME, &game_json);
    write_chunk(&mut out, CHUNK_WASM, &game.wasm);
    write_chunk(&mut out, CHUNK_GLB, &glb_bytes);

    Ok((manifest, out))
}

fn parse_chunks(bytes: &[u8]) -> Result<Vec<([u8; 4], &[u8])>, String> {
    if bytes.len() < 8 || &bytes[0..4] != VSDPKG_MAGIC {
        return Err("invalid .vsdpkg file: bad magic header (expected 'VSDP')".to_string());
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    if version != VSDPKG_VERSION {
        return Err(format!(
            "unsupported .vsdpkg version {} (expected {})",
            version, VSDPKG_VERSION
        ));
    }
    let mut pos = 8usize;
    let mut chunks = Vec::new();
    while pos < bytes.len() {
        if pos + 8 > bytes.len() {
            return Err("truncated .vsdpkg chunk header".to_string());
        }
        let tag: [u8; 4] = bytes[pos..pos + 4].try_into().unwrap();
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        if pos + len > bytes.len() {
            return Err("truncated .vsdpkg chunk payload".to_string());
        }
        chunks.push((tag, &bytes[pos..pos + len]));
        pos += len;
    }
    Ok(chunks)
}

/// Read and validate only the manifest from a `.vsdpkg` cartridge.
pub fn inspect_vsdpkg(bytes: &[u8]) -> Result<VsdPackageManifest, String> {
    let chunks = parse_chunks(bytes)?;
    let meta = chunks
        .iter()
        .find(|(t, _)| *t == CHUNK_META)
        .map(|(_, d)| *d)
        .ok_or_else(|| "missing META chunk in .vsdpkg".to_string())?;
    serde_json::from_slice(meta).map_err(|e| format!("corrupt META chunk: {}", e))
}

/// Unpack a `.vsdpkg` cartridge, verify its integrity hash, and return `(manifest, CompiledGame, glb_bytes)`.
pub fn unpack_vsdpkg(bytes: &[u8]) -> Result<(VsdPackageManifest, CompiledGame, Vec<u8>), String> {
    let chunks = parse_chunks(bytes)?;
    let find_chunk = |tag: [u8; 4], name: &str| -> Result<&[u8], String> {
        chunks
            .iter()
            .find(|(t, _)| *t == tag)
            .map(|(_, d)| *d)
            .ok_or_else(|| format!("missing {} chunk in .vsdpkg", name))
    };

    let meta_bytes = find_chunk(CHUNK_META, "META")?;
    let game_bytes = find_chunk(CHUNK_GAME, "GAME")?;
    let wasm_bytes = find_chunk(CHUNK_WASM, "WASM")?;
    let glb_bytes = find_chunk(CHUNK_GLB, "GLB")?;

    let manifest: VsdPackageManifest =
        serde_json::from_slice(meta_bytes).map_err(|e| format!("corrupt META chunk: {}", e))?;
    if manifest.abi_version != ABI_VERSION {
        return Err(format!(
            "incompatible ABI '{}' (runtime supports '{}')",
            manifest.abi_version, ABI_VERSION
        ));
    }

    let actual_hash = format!("{:016x}", fnv1a_64(&[game_bytes, wasm_bytes, glb_bytes]));
    if actual_hash != manifest.package_hash {
        return Err(format!(
            "package integrity check failed: expected {}, got {}",
            manifest.package_hash, actual_hash
        ));
    }

    let mut game: CompiledGame =
        serde_json::from_slice(game_bytes).map_err(|e| format!("corrupt GAME chunk: {}", e))?;
    game.wasm = wasm_bytes.to_vec();

    Ok((manifest, game, glb_bytes.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile_source;

    #[test]
    fn vsdpkg_roundtrip_and_tamper_detection() {
        let src = r##"
world { title: "Pkg Test" tick_hz: 60 seed: 9 }
part cube = box(1, 1, 1) | mat("#ff0000")
prefab p { mesh: cube body: static collider: box }
entity e: p at (0, 0, 0)
"##;
        let game = compile_source(src, Some("pkg_test.vsd")).expect("compile ok");
        let mut hashes = BTreeMap::new();
        hashes.insert("smoke".to_string(), "deadbeef00000001".to_string());

        let (manifest, mut pkg_bytes) = pack_vsdpkg(&game, true, hashes).expect("pack ok");
        assert!(manifest.verified);
        assert_eq!(manifest.title, "Pkg Test");

        let inspected = inspect_vsdpkg(&pkg_bytes).expect("inspect ok");
        assert_eq!(inspected, manifest);

        let (m2, unpacked_game, glb) = unpack_vsdpkg(&pkg_bytes).expect("unpack ok");
        assert_eq!(m2.package_hash, manifest.package_hash);
        assert_eq!(unpacked_game.wasm, game.wasm);
        assert_eq!(&glb[0..4], b"glTF");

        // Tampering with a single byte must fail integrity check
        let last = pkg_bytes.len() - 1;
        pkg_bytes[last] ^= 0xff;
        let err = unpack_vsdpkg(&pkg_bytes).expect_err("tampered pkg must fail");
        assert!(err.contains("integrity check failed"));
    }
}
