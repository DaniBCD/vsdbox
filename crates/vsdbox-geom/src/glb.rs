//! Pure-Rust glTF 2.0 binary (`.glb`) importer into `GeomMesh` (zero external crates beyond `serde_json` and `png`).
//! Supports multi-material meshes, node hierarchies (`matrix` or TRS), indexed (`u8`/`u16`/`u32`) and
//! non-indexed `TRIANGLES` primitives, authored `NORMAL` & `TEXCOORD_0` attributes, embedded PNG
//! `baseColorTexture` decoding, and PBR base color / metallic / roughness / emissive / opacity.

use crate::skin::{Channel, ChannelPath, Clip, SkinData, SkinNode};
use crate::texture::TextureAsset;
use crate::{GeomMesh, Material, SurfacePattern};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

/// Result of importing a `.glb` file together with any decoded embedded PNG textures.
#[derive(Debug, Clone)]
pub struct ImportedGlb {
    pub mesh: GeomMesh,
    pub textures: Vec<TextureAsset>,
}

/// Load a binary `.glb` model from disk into a multi-material `GeomMesh` (without returning decoded textures).
pub fn import_glb_file(path: &Path) -> Result<GeomMesh, String> {
    import_glb_file_with_textures(path).map(|g| g.mesh)
}

/// Load a binary `.glb` model from disk along with its embedded PNG textures.
pub fn import_glb_file_with_textures(path: &Path) -> Result<ImportedGlb, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("failed to read GLB '{}': {}", path.display(), e))?;
    import_glb_bytes_with_textures(&bytes)
}

/// Parse a glTF 2.0 binary (`.glb`) byte slice into a multi-material `GeomMesh`.
pub fn import_glb_bytes(bytes: &[u8]) -> Result<GeomMesh, String> {
    import_glb_bytes_with_textures(bytes).map(|g| g.mesh)
}

/// Parse a glTF 2.0 binary (`.glb`) byte slice into a multi-material `GeomMesh` plus embedded PNG textures.
pub fn import_glb_bytes_with_textures(bytes: &[u8]) -> Result<ImportedGlb, String> {
    if bytes.len() < 20 {
        return Err("GLB buffer too short".to_string());
    }
    if &bytes[0..4] != b"glTF" {
        return Err("invalid GLB magic (expected 'glTF')".to_string());
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    if version != 2 {
        return Err(format!("unsupported GLB version {} (expected 2)", version));
    }

    let mut offset = 12usize;
    let mut json_chunk: Option<&[u8]> = None;
    let mut bin_chunk: Option<&[u8]> = None;

    while offset + 8 <= bytes.len() {
        let chunk_len = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let chunk_type = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap());
        offset += 8;
        if offset + chunk_len > bytes.len() {
            return Err("truncated GLB chunk".to_string());
        }
        let data = &bytes[offset..offset + chunk_len];
        match chunk_type {
            0x4E4F534A => json_chunk = Some(data), // "JSON"
            0x004E4942 => bin_chunk = Some(data),  // "BIN\0"
            _ => {}
        }
        offset += chunk_len;
    }

    let json_bytes = json_chunk.ok_or_else(|| "GLB missing JSON chunk".to_string())?;
    let bin = bin_chunk.unwrap_or(&[]);
    let root: Value =
        serde_json::from_slice(json_bytes).map_err(|e| format!("invalid GLB JSON: {}", e))?;

    let accessors = root
        .get("accessors")
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let buffer_views = root
        .get("bufferViews")
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let meshes = root
        .get("meshes")
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let nodes = root
        .get("nodes")
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let materials_json = root
        .get("materials")
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let textures_json = root
        .get("textures")
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let images_json = root
        .get("images")
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[]);

    // Decode embedded PNG images referenced by glTF textures (deduplicated by image index)
    let mut warnings: Vec<String> = Vec::new();
    let mut out_textures: Vec<TextureAsset> = Vec::new();
    let mut image_to_tex_id: HashMap<usize, u16> = HashMap::new();
    for (img_idx, img_val) in images_json.iter().enumerate() {
        let Some(bv_idx) = img_val.get("bufferView").and_then(|v| v.as_u64()) else {
            continue;
        };
        let Some(bv) = buffer_views.get(bv_idx as usize) else {
            continue;
        };
        let bv_off = bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let bv_len = bv.get("byteLength").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        if bv_off + bv_len > bin.len() || bv_len == 0 {
            warnings.push(format!("GLB image {} bufferView out of bounds", img_idx));
            continue;
        }
        let slice = &bin[bv_off..bv_off + bv_len];
        let mime = img_val.get("mimeType").and_then(|v| v.as_str()).unwrap_or("");
        let is_png = mime.eq_ignore_ascii_case("image/png")
            || (slice.len() >= 8 && &slice[0..8] == b"\x89PNG\r\n\x1a\n");
        if !is_png {
            warnings.push(format!(
                "GLB embedded image {} uses unsupported format '{}' (only embedded PNG is supported without extra crates)",
                img_idx,
                if mime.is_empty() { "unknown" } else { mime }
            ));
            continue;
        }
        match TextureAsset::from_png_bytes(slice) {
            Ok(asset) => {
                if out_textures.len() < u16::MAX as usize {
                    let tid = out_textures.len() as u16;
                    out_textures.push(asset);
                    image_to_tex_id.insert(img_idx, tid);
                }
            }
            Err(e) => {
                warnings.push(format!("GLB image {} PNG decode error: {}", img_idx, e));
            }
        }
    }

    let mut palette: Vec<Material> = materials_json
        .iter()
        .map(|mat_val| parse_gltf_material(mat_val, textures_json, &image_to_tex_id))
        .collect();
    if palette.is_empty() {
        palette.push(Material::default());
    }

    let mut out_positions: Vec<[f32; 3]> = Vec::new();
    let mut out_normals: Vec<[f32; 3]> = Vec::new();
    let mut out_uvs: Vec<[f32; 2]> = Vec::new();
    let mut all_have_normals = true;
    let mut any_has_uvs = false;
    let mut out_triangles: Vec<[u32; 3]> = Vec::new();
    let mut out_tri_mats: Vec<u16> = Vec::new();

    let clips = parse_clips(&root, accessors, buffer_views, bin, &mut warnings);
    // Skeleton data is only kept for animated files.
    let mut skel = (!clips.is_empty()).then(|| SkinData {
        nodes: parse_skin_nodes(nodes),
        joints: Vec::new(),
        inverse_bind: Vec::new(),
        clips,
        bind_positions: Vec::new(),
        bind_normals: Vec::new(),
        vertex_joints: Vec::new(),
        vertex_weights: Vec::new(),
        transform: mat4_identity(),
    });
    let skins = root.get("skins").and_then(|v| v.as_array()).map(|a| a.as_slice()).unwrap_or(&[]);

    // Determine world matrices for every node (or fall back to importing all meshes directly)
    let mut mesh_instances: Vec<(usize, [f32; 16], Option<usize>)> = Vec::new();
    if !nodes.is_empty() {
        let mut has_parent = vec![false; nodes.len()];
        for n in nodes {
            if let Some(children) = n.get("children").and_then(|c| c.as_array()) {
                for ch in children {
                    if let Some(ci) = ch.as_u64() {
                        if (ci as usize) < has_parent.len() {
                            has_parent[ci as usize] = true;
                        }
                    }
                }
            }
        }
        let scene_roots: Vec<usize> = root
            .get("scenes")
            .and_then(|s| s.as_array())
            .and_then(|arr| {
                let si = root.get("scene").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                arr.get(si)
            })
            .and_then(|sc| sc.get("nodes"))
            .and_then(|ns| ns.as_array())
            .map(|ns| {
                ns.iter()
                    .filter_map(|v| v.as_u64().map(|u| u as usize))
                    .collect()
            })
            .unwrap_or_else(|| {
                (0..nodes.len())
                    .filter(|&i| !has_parent[i])
                    .collect()
            });

        let mut stack: Vec<(usize, [f32; 16])> = scene_roots
            .into_iter()
            .filter(|&i| i < nodes.len())
            .map(|i| (i, mat4_identity()))
            .collect();
        let mut visited = 0usize;
        while let Some((ni, parent_m)) = stack.pop() {
            visited += 1;
            if visited > 4096 {
                break;
            }
            let local_m = node_local_matrix(&nodes[ni]);
            let world_m = mat4_mul(parent_m, local_m);
            if let Some(mi) = nodes[ni].get("mesh").and_then(|m| m.as_u64()) {
                mesh_instances.push((mi as usize, world_m, Some(ni)));
            }
            if let Some(children) = nodes[ni].get("children").and_then(|c| c.as_array()) {
                for ch in children {
                    if let Some(ci) = ch.as_u64() {
                        if (ci as usize) < nodes.len() {
                            stack.push((ci as usize, world_m));
                        }
                    }
                }
            }
        }
    }
    if mesh_instances.is_empty() {
        for mi in 0..meshes.len() {
            mesh_instances.push((mi, mat4_identity(), None));
        }
    }

    for (mesh_idx, world_m, node_idx) in mesh_instances {
        let Some(mesh_val) = meshes.get(mesh_idx) else {
            continue;
        };
        let Some(prims) = mesh_val.get("primitives").and_then(|p| p.as_array()) else {
            continue;
        };
        // Joints of this instance: its skin, or the node itself for rigidly attached meshes.
        let mut skin_joints: Option<(usize, usize)> = None; // (first joint, joint count)
        let mut rigid_joint: Option<u16> = None;
        if let (Some(sk), Some(ni)) = (skel.as_mut(), node_idx) {
            let skin_def = nodes[ni].get("skin").and_then(|v| v.as_u64()).and_then(|i| skins.get(i as usize));
            let first = sk.joints.len();
            if let Some(def) = skin_def {
                let ibm = def
                    .get("inverseBindMatrices")
                    .and_then(|v| v.as_u64())
                    .and_then(|i| read_accessor_f32(accessors, buffer_views, bin, i as usize))
                    .map(|(_, d)| d)
                    .unwrap_or_default();
                for (j, node) in def.get("joints").and_then(|v| v.as_array()).into_iter().flatten().enumerate() {
                    let node = node.as_u64().unwrap_or(u64::MAX) as usize;
                    if node >= nodes.len() {
                        return Err("GLB skin references a missing joint node".to_string());
                    }
                    sk.joints.push(node);
                    sk.inverse_bind.push(
                        ibm.get(j * 16..j * 16 + 16).and_then(|m| m.try_into().ok()).unwrap_or_else(mat4_identity),
                    );
                }
                skin_joints = Some((first, sk.joints.len() - first));
            } else {
                sk.joints.push(ni);
                sk.inverse_bind.push(mat4_identity());
                rigid_joint = Some(first as u16);
            }
        }
        // Skinned vertices ignore their node transform (glTF 2.0); rigid ones bake it.
        let bake_m = if skin_joints.is_some() { mat4_identity() } else { world_m };
        let flip_winding = mat4_det3(bake_m) < 0.0;
        let normal_m = mat3_normal_matrix(bake_m);

        for prim in prims {
            // Mode defaults to 4 (TRIANGLES)
            let mode = prim.get("mode").and_then(|m| m.as_u64()).unwrap_or(4);
            if mode != 4 {
                continue;
            }
            let attrs = prim.get("attributes");
            let Some(pos_acc_idx) = attrs
                .and_then(|a| a.get("POSITION"))
                .and_then(|v| v.as_u64())
            else {
                continue;
            };
            let positions = read_vec3_accessor(accessors, buffer_views, bin, pos_acc_idx as usize)?;
            if positions.is_empty() {
                continue;
            }

            let base_v = out_positions.len() as u32;
            for p in &positions {
                out_positions.push(mat4_transform_point(bake_m, *p));
            }

            if let Some(sk) = skel.as_mut() {
                let attr = |k: &str| {
                    attrs
                        .and_then(|a| a.get(k))
                        .and_then(|v| v.as_u64())
                        .and_then(|i| read_accessor_f32(accessors, buffer_views, bin, i as usize))
                        .filter(|(n, d)| *n == 4 && d.len() == positions.len() * 4)
                        .map(|(_, d)| d)
                };
                let (jd, wd) = (attr("JOINTS_0"), attr("WEIGHTS_0"));
                for (v, p) in positions.iter().enumerate() {
                    let mut joints = [0u16; 4];
                    let mut weights = [1.0f32, 0.0, 0.0, 0.0];
                    if let Some((first, count)) = skin_joints {
                        let (Some(jd), Some(wd)) = (jd.as_ref(), wd.as_ref()) else {
                            return Err("GLB skinned primitive is missing JOINTS_0 / WEIGHTS_0".to_string());
                        };
                        let sum: f32 = wd[v * 4..v * 4 + 4].iter().sum();
                        for k in 0..4 {
                            let j = jd[v * 4 + k] as usize;
                            if j >= count {
                                return Err("GLB JOINTS_0 index out of range".to_string());
                            }
                            joints[k] = (first + j) as u16;
                            weights[k] = if sum > 1e-6 { wd[v * 4 + k] / sum } else { weights[k] };
                        }
                    } else if let Some(j) = rigid_joint {
                        joints = [j, 0, 0, 0];
                    }
                    // Bind space: raw for skinned, node-local for rigid attachments.
                    sk.bind_positions.push(*p);
                    sk.vertex_joints.push(joints);
                    sk.vertex_weights.push(weights);
                }
                let raw_normals = attrs
                    .and_then(|a| a.get("NORMAL"))
                    .and_then(|v| v.as_u64())
                    .and_then(|i| read_vec3_accessor(accessors, buffer_views, bin, i as usize).ok())
                    .filter(|n| n.len() == positions.len());
                match raw_normals {
                    Some(n) => sk.bind_normals.extend(n),
                    None => sk.bind_normals.resize(sk.bind_positions.len(), [0.0, 1.0, 0.0]),
                }
            }

            // Read optional authored NORMAL attribute
            let prim_normals = attrs
                .and_then(|a| a.get("NORMAL"))
                .and_then(|v| v.as_u64())
                .and_then(|idx| read_vec3_accessor(accessors, buffer_views, bin, idx as usize).ok())
                .filter(|ns| ns.len() == positions.len());
            if let Some(ns) = prim_normals {
                if all_have_normals {
                    for n in ns {
                        out_normals.push(mat3_transform_normal(normal_m, n));
                    }
                }
            } else {
                all_have_normals = false;
                out_normals.clear();
            }

            // Read optional authored TEXCOORD_0 attribute
            let prim_uvs = attrs
                .and_then(|a| a.get("TEXCOORD_0"))
                .and_then(|v| v.as_u64())
                .and_then(|idx| read_vec2_accessor(accessors, buffer_views, bin, idx as usize).ok())
                .filter(|us| us.len() == positions.len());
            if let Some(us) = prim_uvs {
                any_has_uvs = true;
                if out_uvs.len() < base_v as usize {
                    out_uvs.resize(base_v as usize, [0.0, 0.0]);
                }
                out_uvs.extend_from_slice(&us);
            } else if any_has_uvs {
                out_uvs.resize(out_positions.len(), [0.0, 0.0]);
            }

            let indices: Vec<u32> = if let Some(idx_acc) =
                prim.get("indices").and_then(|v| v.as_u64())
            {
                read_index_accessor(accessors, buffer_views, bin, idx_acc as usize)?
            } else {
                (0..positions.len() as u32).collect()
            };

            let mat_idx = prim
                .get("material")
                .and_then(|v| v.as_u64())
                .map(|m| (m as usize).min(palette.len() - 1) as u16)
                .unwrap_or(0);

            for tri in indices.chunks_exact(3) {
                let (i0, i1, i2) = (tri[0], tri[1], tri[2]);
                if (i0 as usize) >= positions.len()
                    || (i1 as usize) >= positions.len()
                    || (i2 as usize) >= positions.len()
                {
                    continue;
                }
                if flip_winding {
                    out_triangles.push([base_v + i0, base_v + i2, base_v + i1]);
                } else {
                    out_triangles.push([base_v + i0, base_v + i1, base_v + i2]);
                }
                out_tri_mats.push(mat_idx);
            }
        }
    }

    if out_triangles.is_empty() {
        return Err("GLB contains no triangle primitives".to_string());
    }

    // The static mesh is the rest pose, so collision and checks match what is drawn.
    if let Some(sk) = skel.as_mut() {
        if !all_have_normals {
            sk.bind_normals.clear();
        }
        let (p, n) = sk.skin(None);
        out_positions = p;
        if all_have_normals {
            out_normals = n;
        }
    }

    let first_mat = palette[0];
    let mesh = GeomMesh {
        positions: out_positions,
        triangles: out_triangles,
        normals: if all_have_normals {
            out_normals
        } else {
            Vec::new()
        },
        uvs: if any_has_uvs { out_uvs } else { Vec::new() },
        material: first_mat,
        materials: palette,
        tri_materials: out_tri_mats,
        has_explicit_mat: true,
        smooth_angle_deg: 42.0,
        is_plane: false,
        warnings,
        skin: skel.map(Box::new),
    };
    Ok(ImportedGlb {
        mesh,
        textures: out_textures,
    })
}

fn linear_to_srgb_f32(c: f32) -> f32 {
    c.clamp(0.0, 1.0).powf(1.0 / 2.2)
}

fn parse_gltf_material(
    v: &Value,
    textures: &[Value],
    image_to_tex_id: &HashMap<usize, u16>,
) -> Material {
    let mut m = Material {
        pattern: SurfacePattern::Solid,
        ..Default::default()
    };
    if let Some(pbr) = v.get("pbrMetallicRoughness") {
        if let Some(bc) = pbr.get("baseColorFactor").and_then(|a| a.as_array()) {
            if bc.len() >= 3 {
                m.color = [
                    linear_to_srgb_f32(bc[0].as_f64().unwrap_or(0.8) as f32),
                    linear_to_srgb_f32(bc[1].as_f64().unwrap_or(0.8) as f32),
                    linear_to_srgb_f32(bc[2].as_f64().unwrap_or(0.8) as f32),
                ];
            }
            if bc.len() >= 4 {
                m.opacity = (bc[3].as_f64().unwrap_or(1.0) as f32).clamp(0.05, 1.0);
            }
        }
        if let Some(tex_info) = pbr.get("baseColorTexture") {
            if let Some(tex_idx) = tex_info.get("index").and_then(|i| i.as_u64()) {
                if let Some(img_idx) = textures
                    .get(tex_idx as usize)
                    .and_then(|t| t.get("source"))
                    .and_then(|s| s.as_u64())
                {
                    if let Some(&tid) = image_to_tex_id.get(&(img_idx as usize)) {
                        m.texture_id = Some(tid);
                    }
                }
            }
        }
        if let Some(met) = pbr.get("metallicFactor").and_then(|x| x.as_f64()) {
            m.metallic = (met as f32).clamp(0.0, 1.0);
        }
        if let Some(rgh) = pbr.get("roughnessFactor").and_then(|x| x.as_f64()) {
            m.roughness = (rgh as f32).clamp(0.04, 1.0);
        }
    }
    if let Some(ef) = v.get("emissiveFactor").and_then(|a| a.as_array()) {
        if ef.len() >= 3 {
            let er = ef[0].as_f64().unwrap_or(0.0) as f32;
            let eg = ef[1].as_f64().unwrap_or(0.0) as f32;
            let eb = ef[2].as_f64().unwrap_or(0.0) as f32;
            let peak = er.max(eg).max(eb);
            if peak > 0.01 {
                m.emissive = peak.clamp(0.0, 4.0);
            }
        }
    }
    m
}

fn read_vec3_accessor(
    accessors: &[Value],
    views: &[Value],
    bin: &[u8],
    acc_idx: usize,
) -> Result<Vec<[f32; 3]>, String> {
    let acc = accessors
        .get(acc_idx)
        .ok_or_else(|| format!("missing POSITION accessor {}", acc_idx))?;
    let bv_idx = acc
        .get("bufferView")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| "POSITION accessor missing bufferView".to_string())? as usize;
    let count = acc
        .get("count")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let comp_type = acc
        .get("componentType")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if comp_type != 5126 {
        return Err(format!(
            "unsupported POSITION componentType {} (expected 5126 FLOAT)",
            comp_type
        ));
    }
    let acc_off = acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let bv = views
        .get(bv_idx)
        .ok_or_else(|| format!("missing bufferView {}", bv_idx))?;
    let bv_off = bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let stride = bv.get("byteStride").and_then(|v| v.as_u64()).unwrap_or(12) as usize;
    let start = bv_off + acc_off;

    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let p = start + i * stride;
        if p + 12 > bin.len() {
            return Err("GLB POSITION buffer out of bounds".to_string());
        }
        let x = f32::from_le_bytes(bin[p..p + 4].try_into().unwrap());
        let y = f32::from_le_bytes(bin[p + 4..p + 8].try_into().unwrap());
        let z = f32::from_le_bytes(bin[p + 8..p + 12].try_into().unwrap());
        out.push([x, y, z]);
    }
    Ok(out)
}

fn read_vec2_accessor(
    accessors: &[Value],
    views: &[Value],
    bin: &[u8],
    acc_idx: usize,
) -> Result<Vec<[f32; 2]>, String> {
    let acc = accessors
        .get(acc_idx)
        .ok_or_else(|| format!("missing TEXCOORD_0 accessor {}", acc_idx))?;
    let bv_idx = acc
        .get("bufferView")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| "TEXCOORD_0 accessor missing bufferView".to_string())? as usize;
    let count = acc.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let comp_type = acc.get("componentType").and_then(|v| v.as_u64()).unwrap_or(0);
    let elem_bytes = match comp_type {
        5126 => 8usize, // FLOAT * 2
        5123 => 4usize, // UNSIGNED_SHORT * 2 (normalized)
        5121 => 2usize, // UNSIGNED_BYTE * 2 (normalized)
        other => {
            return Err(format!("unsupported TEXCOORD_0 componentType {}", other));
        }
    };
    let acc_off = acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let bv = views
        .get(bv_idx)
        .ok_or_else(|| format!("missing bufferView {}", bv_idx))?;
    let bv_off = bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let stride = bv
        .get("byteStride")
        .and_then(|v| v.as_u64())
        .map(|s| s as usize)
        .unwrap_or(elem_bytes);
    let start = bv_off + acc_off;

    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let p = start + i * stride;
        if p + elem_bytes > bin.len() {
            return Err("GLB TEXCOORD_0 buffer out of bounds".to_string());
        }
        let uv = match comp_type {
            5126 => [
                f32::from_le_bytes(bin[p..p + 4].try_into().unwrap()),
                f32::from_le_bytes(bin[p + 4..p + 8].try_into().unwrap()),
            ],
            5123 => [
                u16::from_le_bytes(bin[p..p + 2].try_into().unwrap()) as f32 / 65535.0,
                u16::from_le_bytes(bin[p + 2..p + 4].try_into().unwrap()) as f32 / 65535.0,
            ],
            5121 => [bin[p] as f32 / 255.0, bin[p + 1] as f32 / 255.0],
            _ => unreachable!(),
        };
        out.push(uv);
    }
    Ok(out)
}

fn read_index_accessor(
    accessors: &[Value],
    views: &[Value],
    bin: &[u8],
    acc_idx: usize,
) -> Result<Vec<u32>, String> {
    let acc = accessors
        .get(acc_idx)
        .ok_or_else(|| format!("missing indices accessor {}", acc_idx))?;
    let bv_idx = acc
        .get("bufferView")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| "indices accessor missing bufferView".to_string())? as usize;
    let count = acc
        .get("count")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let comp_type = acc
        .get("componentType")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let elem_size = match comp_type {
        5121 => 1usize, // UNSIGNED_BYTE
        5123 => 2usize, // UNSIGNED_SHORT
        5125 => 4usize, // UNSIGNED_INT
        other => {
            return Err(format!("unsupported index componentType {}", other));
        }
    };
    let acc_off = acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let bv = views
        .get(bv_idx)
        .ok_or_else(|| format!("missing bufferView {}", bv_idx))?;
    let bv_off = bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let stride = bv
        .get("byteStride")
        .and_then(|v| v.as_u64())
        .map(|s| s as usize)
        .unwrap_or(elem_size);
    let start = bv_off + acc_off;

    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let p = start + i * stride;
        if p + elem_size > bin.len() {
            return Err("GLB indices buffer out of bounds".to_string());
        }
        let val = match comp_type {
            5121 => bin[p] as u32,
            5123 => u16::from_le_bytes(bin[p..p + 2].try_into().unwrap()) as u32,
            5125 => u32::from_le_bytes(bin[p..p + 4].try_into().unwrap()),
            _ => unreachable!(),
        };
        out.push(val);
    }
    Ok(out)
}

// Column-major 4x4 matrix helpers (matching glTF 2.0 specification)
pub(crate) fn mat4_identity() -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0,
        0.0, 1.0, 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ]
}

pub(crate) fn mat4_mul(a: [f32; 16], b: [f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for col in 0..4 {
        for row in 0..4 {
            let mut s = 0.0;
            for k in 0..4 {
                s += a[k * 4 + row] * b[col * 4 + k];
            }
            out[col * 4 + row] = s;
        }
    }
    out
}

pub(crate) fn mat4_transform_point(m: [f32; 16], p: [f32; 3]) -> [f32; 3] {
    [
        m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
        m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
        m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
    ]
}

fn mat4_det3(m: [f32; 16]) -> f32 {
    m[0] * (m[5] * m[10] - m[9] * m[6])
        - m[4] * (m[1] * m[10] - m[9] * m[2])
        + m[8] * (m[1] * m[6] - m[5] * m[2])
}

/// Cofactor matrix (inverse-transpose up to positive determinant scale) of the upper-left 3x3,
/// column-major, for transforming surface normals cleanly under non-uniform scale.
pub(crate) fn mat3_normal_matrix(m: [f32; 16]) -> [f32; 9] {
    let a = m[0];
    let b = m[4];
    let c = m[8];
    let d = m[1];
    let e = m[5];
    let f = m[9];
    let g = m[2];
    let h = m[6];
    let i = m[10];
    let sign = if mat4_det3(m) < 0.0 { -1.0 } else { 1.0 };
    [
        (e * i - f * h) * sign,
        (f * g - d * i) * sign,
        (d * h - e * g) * sign,
        (c * h - b * i) * sign,
        (a * i - c * g) * sign,
        (b * g - a * h) * sign,
        (b * f - c * e) * sign,
        (c * d - a * f) * sign,
        (a * e - b * d) * sign,
    ]
}

pub(crate) fn mat3_transform_normal(m: [f32; 9], n: [f32; 3]) -> [f32; 3] {
    let x = m[0] * n[0] + m[3] * n[1] + m[6] * n[2];
    let y = m[1] * n[0] + m[4] * n[1] + m[7] * n[2];
    let z = m[2] * n[0] + m[5] * n[1] + m[8] * n[2];
    let len = (x * x + y * y + z * z).sqrt();
    if len > 1e-8 {
        [x / len, y / len, z / len]
    } else {
        [0.0, 1.0, 0.0]
    }
}

fn node_local_matrix(node: &Value) -> [f32; 16] {
    if let Some(arr) = node.get("matrix").and_then(|v| v.as_array()) {
        if arr.len() == 16 {
            let mut m = [0.0f32; 16];
            for (i, item) in arr.iter().enumerate() {
                m[i] = item.as_f64().unwrap_or(0.0) as f32;
            }
            return m;
        }
    }
    let t = node
        .get("translation")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() >= 3)
        .map(|a| {
            [
                a[0].as_f64().unwrap_or(0.0) as f32,
                a[1].as_f64().unwrap_or(0.0) as f32,
                a[2].as_f64().unwrap_or(0.0) as f32,
            ]
        })
        .unwrap_or([0.0, 0.0, 0.0]);
    let r = node
        .get("rotation")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() >= 4)
        .map(|a| {
            [
                a[0].as_f64().unwrap_or(0.0) as f32,
                a[1].as_f64().unwrap_or(0.0) as f32,
                a[2].as_f64().unwrap_or(0.0) as f32,
                a[3].as_f64().unwrap_or(1.0) as f32,
            ]
        })
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let s = node
        .get("scale")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() >= 3)
        .map(|a| {
            [
                a[0].as_f64().unwrap_or(1.0) as f32,
                a[1].as_f64().unwrap_or(1.0) as f32,
                a[2].as_f64().unwrap_or(1.0) as f32,
            ]
        })
        .unwrap_or([1.0, 1.0, 1.0]);

    trs_matrix(t, r, s)
}

pub(crate) fn trs_matrix(t: [f32; 3], r: [f32; 4], s: [f32; 3]) -> [f32; 16] {
    let (x, y, z, w) = (r[0], r[1], r[2], r[3]);
    let xx = x * x;
    let yy = y * y;
    let zz = z * z;
    let xy = x * y;
    let xz = x * z;
    let yz = y * z;
    let wx = w * x;
    let wy = w * y;
    let wz = w * z;

    [
        (1.0 - 2.0 * (yy + zz)) * s[0],
        (2.0 * (xy + wz)) * s[0],
        (2.0 * (xz - wy)) * s[0],
        0.0,
        (2.0 * (xy - wz)) * s[1],
        (1.0 - 2.0 * (xx + zz)) * s[1],
        (2.0 * (yz + wx)) * s[1],
        0.0,
        (2.0 * (xz + wy)) * s[2],
        (2.0 * (yz - wx)) * s[2],
        (1.0 - 2.0 * (xx + yy)) * s[2],
        0.0,
        t[0],
        t[1],
        t[2],
        1.0,
    ]
}

/// Read any accessor as `(components per element, flat f32 data)`, applying integer normalization.
fn read_accessor_f32(accessors: &[Value], views: &[Value], bin: &[u8], idx: usize) -> Option<(usize, Vec<f32>)> {
    let acc = accessors.get(idx)?;
    let ncomp = match acc.get("type")?.as_str()? {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        _ => return None,
    };
    let comp = acc.get("componentType")?.as_u64()?;
    let size = match comp {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        _ => return None,
    };
    let normalized = acc.get("normalized").and_then(|v| v.as_bool()).unwrap_or(false);
    let count = acc.get("count")?.as_u64()? as usize;
    let bv = views.get(acc.get("bufferView")?.as_u64()? as usize)?;
    let num = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_u64()).map(|x| x as usize);
    let stride = num(bv, "byteStride").unwrap_or(ncomp * size);
    let start = num(bv, "byteOffset").unwrap_or(0).checked_add(num(acc, "byteOffset").unwrap_or(0))?;
    if count > bin.len() {
        return None;
    }
    let mut out = Vec::with_capacity(count * ncomp);
    for i in 0..count {
        let at = start.checked_add(i.checked_mul(stride)?)?;
        let el = bin.get(at..at.checked_add(ncomp * size)?)?;
        for c in el.chunks_exact(size) {
            out.push(match comp {
                5126 => f32::from_le_bytes(c.try_into().ok()?),
                5125 => u32::from_le_bytes(c.try_into().ok()?) as f32,
                5123 => u16::from_le_bytes(c.try_into().ok()?) as f32 / if normalized { 65535.0 } else { 1.0 },
                5121 => c[0] as f32 / if normalized { 255.0 } else { 1.0 },
                5122 => i16::from_le_bytes(c.try_into().ok()?) as f32 / if normalized { 32767.0 } else { 1.0 },
                _ => c[0] as i8 as f32 / if normalized { 127.0 } else { 1.0 },
            });
        }
    }
    Some((ncomp, out))
}

fn parse_skin_nodes(nodes: &[Value]) -> Vec<SkinNode> {
    let arr = |n: &Value, k: &str, d: &[f32]| -> Vec<f32> {
        let mut out = d.to_vec();
        if let Some(a) = n.get(k).and_then(|v| v.as_array()) {
            for (o, v) in out.iter_mut().zip(a) {
                *o = v.as_f64().unwrap_or(*o as f64) as f32;
            }
        }
        out
    };
    let mut out: Vec<SkinNode> = nodes
        .iter()
        .map(|n| SkinNode {
            parent: None,
            translation: arr(n, "translation", &[0.0; 3]).try_into().unwrap(),
            rotation: arr(n, "rotation", &[0.0, 0.0, 0.0, 1.0]).try_into().unwrap(),
            scale: arr(n, "scale", &[1.0; 3]).try_into().unwrap(),
            matrix: n.get("matrix").map(|_| node_local_matrix(n)),
        })
        .collect();
    for (i, n) in nodes.iter().enumerate() {
        for c in n.get("children").and_then(|c| c.as_array()).into_iter().flatten() {
            if let Some(child) = c.as_u64().and_then(|c| out.get_mut(c as usize)) {
                child.parent = Some(i);
            }
        }
    }
    out
}

fn parse_clips(root: &Value, accessors: &[Value], views: &[Value], bin: &[u8], warnings: &mut Vec<String>) -> Vec<Clip> {
    let mut clips = Vec::new();
    let list = root.get("animations").and_then(|a| a.as_array()).into_iter().flatten();
    for (ai, anim) in list.enumerate() {
        let name = anim.get("name").and_then(|v| v.as_str()).map(str::to_string).unwrap_or_else(|| format!("clip{}", ai));
        let samplers = anim.get("samplers").and_then(|v| v.as_array());
        let mut channels = Vec::new();
        let mut duration = 0.0f32;
        for ch in anim.get("channels").and_then(|v| v.as_array()).into_iter().flatten() {
            let target = ch.get("target");
            let path = match target.and_then(|t| t.get("path")).and_then(|v| v.as_str()) {
                Some("translation") => ChannelPath::Translation,
                Some("rotation") => ChannelPath::Rotation,
                Some("scale") => ChannelPath::Scale,
                _ => continue, // morph target weights are not supported
            };
            let (Some(node), Some(sampler)) = (
                target.and_then(|t| t.get("node")).and_then(|v| v.as_u64()),
                ch.get("sampler").and_then(|v| v.as_u64()).and_then(|i| samplers?.get(i as usize)),
            ) else {
                continue;
            };
            let read = |k: &str| {
                sampler
                    .get(k)
                    .and_then(|v| v.as_u64())
                    .and_then(|i| read_accessor_f32(accessors, views, bin, i as usize))
            };
            let (Some((_, times)), Some((ncomp, data))) = (read("input"), read("output")) else {
                warnings.push(format!("GLB animation '{}' has an unreadable channel", name));
                continue;
            };
            let interp = sampler.get("interpolation").and_then(|v| v.as_str()).unwrap_or("LINEAR");
            let mut values: Vec<[f32; 4]> = data
                .chunks_exact(ncomp)
                .map(|c| {
                    let mut v = [0.0; 4];
                    v[..ncomp.min(4)].copy_from_slice(&c[..ncomp.min(4)]);
                    v
                })
                .collect();
            if interp == "CUBICSPLINE" {
                // Keep only the keyframe values (drop tangents) and interpolate linearly.
                values = values.chunks_exact(3).map(|c| c[1]).collect();
                warnings.push(format!("GLB animation '{}': CUBICSPLINE is approximated as LINEAR", name));
            }
            if times.is_empty() || values.len() != times.len() {
                warnings.push(format!("GLB animation '{}' has mismatched keyframes", name));
                continue;
            }
            duration = duration.max(times[times.len() - 1]);
            channels.push(Channel { node: node as usize, path, step: interp == "STEP", times, values });
        }
        if !channels.is_empty() {
            clips.push(Clip { name, duration, channels });
        }
    }
    clips
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export_scene_glb;

    #[test]
    fn glb_export_and_import_roundtrip_preserves_geometry_and_materials() {
        let mut mesh = GeomMesh::make_box(2.0, 1.0, 3.0);
        mesh.apply_material(Material {
            color: [0.85, 0.25, 0.15],
            metallic: 0.4,
            roughness: 0.35,
            ..Default::default()
        });
        let mut accent = GeomMesh::make_sphere(0.4, 12);
        accent.translate(0.0, 0.9, 0.0);
        accent.apply_material(Material {
            color: [0.2, 0.9, 1.0],
            emissive: 1.2,
            ..Default::default()
        });
        mesh.merge_with(&accent, "add");

        let glb = export_scene_glb(&[("hero", &mesh)]);
        let imported = import_glb_bytes(&glb).expect("import exported GLB");

        assert_eq!(imported.triangles.len(), mesh.triangles.len());
        assert_eq!(imported.materials.len(), 2);
        let a = mesh.aabb();
        let b = imported.aabb();
        for axis in 0..3 {
            assert!((a.min[axis] - b.min[axis]).abs() < 1e-3);
            assert!((a.max[axis] - b.max[axis]).abs() < 1e-3);
        }
    }

    #[test]
    fn glb_import_reads_normals_uvs_and_embedded_png_texture() {
        // Minimal valid 2x2 RGBA PNG embedded inside BIN chunk
        let tex = TextureAsset {
            width: 2,
            height: 2,
            rgba: vec![
                255, 40, 40, 255, 40, 255, 40, 255,
                40, 40, 255, 255, 255, 255, 40, 255,
            ],
        };
        let png_bytes = tex.to_png_bytes().expect("encode png");

        // Triangle: positions (3 * 12 = 36B), normals (36B), uvs (3 * 8 = 24B), indices (6B + 2B pad), png
        let mut bin = Vec::new();
        let positions: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        for p in positions {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let norm_off = bin.len();
        let normals: [[f32; 3]; 3] = [[0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]];
        for n in normals {
            for c in n {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let uv_off = bin.len();
        let uvs: [[f32; 2]; 3] = [[0.0, 1.0], [1.0, 1.0], [0.0, 0.0]];
        for u in uvs {
            for c in u {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let idx_off = bin.len();
        for i in [0u16, 1, 2] {
            bin.extend_from_slice(&i.to_le_bytes());
        }
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let img_off = bin.len();
        bin.extend_from_slice(&png_bytes);
        let img_len = png_bytes.len();
        while bin.len() % 4 != 0 {
            bin.push(0);
        }

        let json = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": bin.len() }],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": norm_off, "byteLength": 36 },
                { "buffer": 0, "byteOffset": uv_off, "byteLength": 24 },
                { "buffer": 0, "byteOffset": idx_off, "byteLength": 6 },
                { "buffer": 0, "byteOffset": img_off, "byteLength": img_len }
            ],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC2" },
                { "bufferView": 3, "componentType": 5123, "count": 3, "type": "SCALAR" }
            ],
            "images": [{ "bufferView": 4, "mimeType": "image/png" }],
            "textures": [{ "source": 0 }],
            "materials": [{
                "pbrMetallicRoughness": {
                    "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
                    "baseColorTexture": { "index": 0 },
                    "metallicFactor": 0.1,
                    "roughnessFactor": 0.4
                }
            }],
            "meshes": [{
                "primitives": [{
                    "attributes": { "POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2 },
                    "indices": 3,
                    "material": 0
                }]
            }],
            "nodes": [{ "mesh": 0, "translation": [0.0, 0.0, 0.0] }],
            "scenes": [{ "nodes": [0] }],
            "scene": 0
        });
        let mut json_bytes = serde_json::to_vec(&json).unwrap();
        while json_bytes.len() % 4 != 0 {
            json_bytes.push(b' ');
        }

        let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total_len);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total_len as u32).to_le_bytes());
        glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
        glb.extend_from_slice(&json_bytes);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);

        let imported = import_glb_bytes_with_textures(&glb).expect("import textured GLB");
        assert_eq!(imported.textures.len(), 1);
        assert_eq!(imported.textures[0].width, 2);
        assert_eq!(imported.mesh.materials[0].texture_id, Some(0));
        assert_eq!(imported.mesh.normals.len(), 3);
        assert_eq!(imported.mesh.uvs.len(), 3);
        assert!((imported.mesh.normals[0][2] - 1.0).abs() < 1e-4);
        assert!((imported.mesh.uvs[1][0] - 1.0).abs() < 1e-4);
        assert!((imported.mesh.uvs[1][1] - 1.0).abs() < 1e-4);
    }
}
