//! glTF 2.0, as `.glb` or `.gltf` with embedded or side-by-side buffers:
//! the default scene's meshes with node transforms, base colours, vertex
//! colours and base-colour textures. glTF works in metres, Y up.

use std::borrow::Cow;
use std::path::Path;

use base64::Engine;
use serde_json::Value;

use super::{LoadError, decode_texture, invalid, linear_to_srgb};
use crate::math::{self, Mat4, Vec3};
use crate::mesh::{Material, Mesh, Part};

/// Splits a GLB container into its JSON and binary chunks.
pub fn split_glb(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>), LoadError> {
    let u32_at = |at: usize| -> Option<u32> { Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?)) };
    if u32_at(4) != Some(2) {
        return Err(invalid("only glTF 2.0 files can be opened"));
    }
    let mut at = 12;
    let (mut json, mut bin) = (None, None);
    while let (Some(len), Some(kind)) = (u32_at(at), u32_at(at + 4)) {
        let start = at + 8;
        let data = bytes.get(start..start + len as usize).ok_or_else(|| invalid("a chunk is cut short"))?;
        match kind {
            0x4E4F_534A => json = Some(data),
            0x004E_4942 => bin = Some(data),
            _ => {}
        }
        at = start + (len as usize).div_ceil(4) * 4;
    }
    Ok((json.ok_or_else(|| invalid("it has no JSON chunk"))?, bin))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The bytes a `uri` points at: a data URI or a file beside the model.
fn load_uri(uri: &str, dir: Option<&Path>) -> Option<Vec<u8>> {
    if let Some(rest) = uri.strip_prefix("data:") {
        let (_, data) = rest.split_once(";base64,")?;
        return base64::engine::general_purpose::STANDARD.decode(data).ok();
    }
    std::fs::read(dir?.join(percent_decode(uri))).ok()
}

struct Doc<'a> {
    json: Value,
    buffers: Vec<Cow<'a, [u8]>>,
}

impl Doc<'_> {
    fn view(&self, index: usize) -> Result<(&[u8], usize), LoadError> {
        let v = &self.json["bufferViews"][index];
        let buffer = v["buffer"].as_u64().ok_or_else(|| invalid("a buffer view has no buffer"))? as usize;
        let data = self.buffers.get(buffer).ok_or_else(|| invalid("a buffer is missing"))?;
        let offset = v["byteOffset"].as_u64().unwrap_or(0) as usize;
        let length = v["byteLength"].as_u64().unwrap_or(0) as usize;
        let slice = data.get(offset..offset + length).ok_or_else(|| invalid("a buffer view runs past its buffer"))?;
        Ok((slice, v["byteStride"].as_u64().unwrap_or(0) as usize))
    }

    /// An accessor's values as floats, `components` per element.
    fn floats(&self, index: usize) -> Result<(Vec<f32>, usize), LoadError> {
        let a = &self.json["accessors"][index];
        let count = a["count"].as_u64().ok_or_else(|| invalid("an accessor has no count"))? as usize;
        let components = match a["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            _ => return Err(invalid("an accessor has an unknown type")),
        };
        let ctype = a["componentType"].as_u64().unwrap_or(0);
        let size = match ctype {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(invalid("an accessor has an unknown component type")),
        };
        let normalized = a["normalized"].as_bool().unwrap_or(false);
        let mut out = vec![0.0f32; count * components];
        let Some(view) = a["bufferView"].as_u64() else {
            // No data: all zeros (sparse accessors are not read).
            return Ok((out, components));
        };
        let (data, stride) = self.view(view as usize)?;
        let offset = a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let stride = if stride == 0 { size * components } else { stride };
        for (i, chunk) in out.chunks_exact_mut(components).enumerate() {
            for (c, v) in chunk.iter_mut().enumerate() {
                let at = offset + i * stride + c * size;
                let b = data.get(at..at + size).ok_or_else(|| invalid("an accessor runs past its data"))?;
                *v = match ctype {
                    5126 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                    5121 if normalized => b[0] as f32 / 255.0,
                    5121 => b[0] as f32,
                    5120 if normalized => (b[0] as i8 as f32 / 127.0).max(-1.0),
                    5120 => b[0] as i8 as f32,
                    5123 if normalized => u16::from_le_bytes([b[0], b[1]]) as f32 / 65535.0,
                    5123 => u16::from_le_bytes([b[0], b[1]]) as f32,
                    5122 if normalized => (i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0).max(-1.0),
                    5122 => i16::from_le_bytes([b[0], b[1]]) as f32,
                    _ => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
                };
            }
        }
        Ok((out, components))
    }

    fn indices(&self, index: usize) -> Result<Vec<u32>, LoadError> {
        let a = &self.json["accessors"][index];
        let count = a["count"].as_u64().unwrap_or(0) as usize;
        let ctype = a["componentType"].as_u64().unwrap_or(0);
        let size = match ctype {
            5121 => 1,
            5123 => 2,
            5125 => 4,
            _ => return Err(invalid("indices have an unknown type")),
        };
        let view = a["bufferView"].as_u64().ok_or_else(|| invalid("indices have no data"))? as usize;
        let (data, stride) = self.view(view)?;
        let offset = a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let stride = if stride == 0 { size } else { stride };
        (0..count)
            .map(|i| {
                let at = offset + i * stride;
                let b = data.get(at..at + size).ok_or_else(|| invalid("indices run past their data"))?;
                Ok(match size {
                    1 => b[0] as u32,
                    2 => u16::from_le_bytes([b[0], b[1]]) as u32,
                    _ => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                })
            })
            .collect()
    }
}

fn node_matrix(node: &Value) -> Mat4 {
    if let Some(m) = node["matrix"].as_array().filter(|m| m.len() == 16) {
        let mut out = [[0.0f32; 4]; 4];
        for (i, v) in m.iter().enumerate() {
            out[i / 4][i % 4] = v.as_f64().unwrap_or(0.0) as f32;
        }
        return out;
    }
    let vec = |key: &str, n: usize, default: f32| -> Vec<f32> {
        node[key]
            .as_array()
            .map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect())
            .filter(|v: &Vec<f32>| v.len() == n)
            .unwrap_or_else(|| vec![default; n])
    };
    let t = vec("translation", 3, 0.0);
    let r = node["rotation"]
        .as_array()
        .map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect::<Vec<_>>())
        .filter(|v| v.len() == 4)
        .unwrap_or_else(|| vec![0.0, 0.0, 0.0, 1.0]);
    let s = vec("scale", 3, 1.0);
    let (x, y, z, w) = (r[0], r[1], r[2], r[3]);
    // Rotation as rows, then scaled columns.
    let rot = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ];
    let mut m = math::identity();
    for c in 0..3 {
        for row in 0..3 {
            m[c][row] = rot[row][c] * s[c];
        }
    }
    m[3][0] = t[0];
    m[3][1] = t[1];
    m[3][2] = t[2];
    m
}

fn determinant3(m: &Mat4) -> f32 {
    m[0][0] * (m[1][1] * m[2][2] - m[2][1] * m[1][2]) - m[1][0] * (m[0][1] * m[2][2] - m[2][1] * m[0][2])
        + m[2][0] * (m[0][1] * m[1][2] - m[1][1] * m[0][2])
}

#[derive(Default)]
struct Out {
    positions: Vec<Vec3>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[u8; 4]>,
    indices: Vec<u32>,
    parts: Vec<Part>,
    any_uv: bool,
    any_color: bool,
}

fn add_mesh(doc: &Doc, mesh_index: usize, world: &Mat4, out: &mut Out, material_map: &[Option<usize>]) -> Result<(), LoadError> {
    let prims = doc.json["meshes"][mesh_index]["primitives"].as_array().cloned().unwrap_or_default();
    let flip = determinant3(world) < 0.0;
    for prim in prims {
        let mode = prim["mode"].as_u64().unwrap_or(4);
        if !(4..=6).contains(&mode) {
            continue;
        }
        let Some(pos) = prim["attributes"]["POSITION"].as_u64() else { continue };
        let (p, _) = doc.floats(pos as usize)?;
        let n = p.len() / 3;
        let base = out.positions.len() as u32;
        out.positions.extend(p.chunks_exact(3).map(|c| math::transform_point(world, [c[0], c[1], c[2]])));
        match prim["attributes"]["TEXCOORD_0"].as_u64() {
            Some(uv) => {
                let (t, _) = doc.floats(uv as usize)?;
                out.uvs.resize(base as usize, [0.0; 2]);
                out.uvs.extend(t.chunks_exact(2).take(n).map(|c| [c[0], c[1]]));
                out.uvs.resize(out.positions.len(), [0.0; 2]);
                out.any_uv = true;
            }
            None => out.uvs.resize(out.positions.len(), [0.0; 2]),
        }
        match prim["attributes"]["COLOR_0"].as_u64() {
            Some(ci) => {
                let (c, k) = doc.floats(ci as usize)?;
                let b = |v: f32| (linear_to_srgb(v) * 255.0).round() as u8;
                out.colors.resize(base as usize, [255; 4]);
                out.colors.extend(c.chunks_exact(k).take(n).map(|c| {
                    let a = if k == 4 { (c[3].clamp(0.0, 1.0) * 255.0).round() as u8 } else { 255 };
                    [b(c[0]), b(c[1]), b(c[2]), a]
                }));
                out.colors.resize(out.positions.len(), [255; 4]);
                out.any_color = true;
            }
            None => out.colors.resize(out.positions.len(), [255; 4]),
        }
        let local: Vec<u32> = match prim["indices"].as_u64() {
            Some(i) => doc.indices(i as usize)?,
            None => (0..n as u32).collect(),
        };
        if local.iter().any(|&i| i as usize >= n) {
            return Err(invalid("a triangle points at a vertex that does not exist"));
        }
        let mut tris: Vec<[u32; 3]> = Vec::new();
        match mode {
            4 => tris.extend(local.chunks_exact(3).map(|t| [t[0], t[1], t[2]])),
            5 => {
                for i in 2..local.len() {
                    let t = if i % 2 == 0 { [local[i - 2], local[i - 1], local[i]] } else { [local[i - 1], local[i - 2], local[i]] };
                    tris.push(t);
                }
            }
            _ => {
                for i in 2..local.len() {
                    tris.push([local[0], local[i - 1], local[i]]);
                }
            }
        }
        let first = out.indices.len() as u32;
        for t in tris {
            let t = if flip { [t[0], t[2], t[1]] } else { t };
            out.indices.extend(t.iter().map(|i| base + i));
        }
        let material = prim["material"].as_u64().and_then(|m| material_map.get(m as usize).copied().flatten());
        out.parts.push(Part { first, count: out.indices.len() as u32 - first, material });
    }
    Ok(())
}

fn visit(doc: &Doc, node: usize, parent: &Mat4, out: &mut Out, materials: &[Option<usize>], depth: usize) -> Result<(), LoadError> {
    if depth > 64 {
        return Err(invalid("its nodes refer to each other in a loop"));
    }
    let n = &doc.json["nodes"][node];
    let world = math::mul(parent, &node_matrix(n));
    if let Some(m) = n["mesh"].as_u64() {
        add_mesh(doc, m as usize, &world, out, materials)?;
    }
    for child in n["children"].as_array().cloned().unwrap_or_default() {
        if let Some(c) = child.as_u64() {
            visit(doc, c as usize, &world, out, materials, depth + 1)?;
        }
    }
    Ok(())
}

pub fn parse(bytes: &[u8], dir: Option<&Path>, progress: &dyn Fn(f32)) -> Result<Mesh, LoadError> {
    let (json_bytes, bin) = if bytes.starts_with(b"glTF") { split_glb(bytes)? } else { (bytes, None) };
    let json: Value = serde_json::from_slice(json_bytes).map_err(|_| invalid("its JSON cannot be read"))?;
    if let Some(req) = json["extensionsRequired"].as_array()
        && req.iter().any(|e| e.as_str().is_some_and(|s| s.contains("draco") || s.contains("meshopt")))
    {
        return Err(invalid("it uses mesh compression (Draco or meshopt), which this viewer does not read yet"));
    }
    progress(0.1);
    let mut buffers: Vec<Cow<[u8]>> = Vec::new();
    for (i, b) in json["buffers"].as_array().cloned().unwrap_or_default().iter().enumerate() {
        let data = match b["uri"].as_str() {
            Some(uri) => Cow::Owned(load_uri(uri, dir).ok_or_else(|| invalid(format!("its data file \"{uri}\" is missing")))?),
            None if i == 0 => Cow::Borrowed(bin.ok_or_else(|| invalid("its binary data is missing"))?),
            None => Cow::Owned(Vec::new()),
        };
        buffers.push(data);
    }
    let doc = Doc { json, buffers };
    progress(0.3);

    // Materials, with their base-colour textures decoded once each.
    let mut mesh = Mesh::new(Vec::new(), Vec::new());
    let mut image_ids: Vec<Option<Option<usize>>> = vec![None; doc.json["images"].as_array().map_or(0, Vec::len)];
    let mut material_map = Vec::new();
    for m in doc.json["materials"].as_array().cloned().unwrap_or_default() {
        let pbr = &m["pbrMetallicRoughness"];
        let f = pbr["baseColorFactor"]
            .as_array()
            .map(|a| a.iter().map(|v| v.as_f64().unwrap_or(1.0) as f32).collect::<Vec<_>>())
            .filter(|v| v.len() == 4)
            .unwrap_or_else(|| vec![1.0; 4]);
        let color = [linear_to_srgb(f[0]), linear_to_srgb(f[1]), linear_to_srgb(f[2]), f[3]];
        let texture = pbr["baseColorTexture"]["index"]
            .as_u64()
            .and_then(|t| doc.json["textures"][t as usize]["source"].as_u64())
            .and_then(|img| {
                let img = img as usize;
                let slot = image_ids.get_mut(img)?;
                if slot.is_none() {
                    let image = &doc.json["images"][img];
                    let bytes = match (image["bufferView"].as_u64(), image["uri"].as_str()) {
                        (Some(v), _) => doc.view(v as usize).ok().map(|(b, _)| b.to_vec()),
                        (None, Some(uri)) => load_uri(uri, dir),
                        _ => None,
                    };
                    *slot = Some(bytes.and_then(|b| decode_texture(&b)).map(|t| {
                        mesh.textures.push(t);
                        mesh.textures.len() - 1
                    }));
                }
                slot.flatten()
            });
        mesh.materials.push(Material { color, texture });
        material_map.push(Some(mesh.materials.len() - 1));
    }
    progress(0.5);

    let mut out = Out::default();
    let scene = doc.json["scene"].as_u64().unwrap_or(0) as usize;
    match doc.json["scenes"][scene]["nodes"].as_array().cloned() {
        Some(nodes) => {
            for n in nodes.iter().filter_map(Value::as_u64) {
                visit(&doc, n as usize, &math::identity(), &mut out, &material_map, 0)?;
            }
        }
        None => {
            for m in 0..doc.json["meshes"].as_array().map_or(0, Vec::len) {
                add_mesh(&doc, m, &math::identity(), &mut out, &material_map)?;
            }
        }
    }
    progress(0.95);
    if out.indices.is_empty() {
        return Err(LoadError::Empty);
    }
    mesh.positions = out.positions;
    mesh.indices = out.indices;
    if out.parts.iter().any(|p| p.material.is_some()) || out.parts.len() > 1 {
        mesh.parts = out.parts;
    }
    if out.any_uv {
        mesh.uvs = Some(out.uvs);
    }
    if out.any_color {
        mesh.colors = Some(out.colors);
    }
    mesh.y_up = true;
    mesh.unit_mm = 1000.0;
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{self, tests::cube};

    /// A GLB of `m` with one material and the given node JSON.
    pub fn glb(m: &Mesh, node: &str) -> Vec<u8> {
        let mut bin = Vec::new();
        for p in &m.positions {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let pos_len = bin.len();
        for i in &m.indices {
            bin.extend_from_slice(&(*i as u16).to_le_bytes());
        }
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let json = format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{node}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1,"material":0}}]}}],
            "materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1,0,0,1]}}}}],
            "buffers":[{{"byteLength":{}}}],
            "bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{pos_len}}},{{"buffer":0,"byteOffset":{pos_len},"byteLength":{}}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":{},"type":"VEC3"}},{{"bufferView":1,"componentType":5123,"count":{},"type":"SCALAR"}}]}}"#,
            bin.len(),
            m.indices.len() * 2,
            m.positions.len(),
            m.indices.len()
        );
        let mut json = json.into_bytes();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        out.extend_from_slice(&json);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        out.extend_from_slice(&bin);
        out
    }

    #[test]
    fn glb_cube_with_material() {
        let mesh = parse(&glb(&cube(), "{\"mesh\":0}"), None, &|_| {}).unwrap();
        assert_eq!(mesh.triangle_count(), 12);
        assert!(mesh.y_up);
        assert_eq!(mesh.unit_mm, 1000.0);
        assert_eq!(mesh.materials[0].color, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(mesh.parts[0].material, Some(0));
        assert!((mesh::stats(&mesh).volume - 1.0).abs() < 1e-6);
    }

    #[test]
    fn node_transforms_apply() {
        let node = r#"{"mesh":0,"translation":[10,0,0],"scale":[2,2,2],"rotation":[0,0,0.7071068,0.7071068]}"#;
        let mesh = parse(&glb(&cube(), node), None, &|_| {}).unwrap();
        let s = mesh::stats(&mesh);
        assert!((s.volume - 8.0).abs() < 1e-3, "{}", s.volume);
        // Rotated a quarter turn about Z: x runs from 8 to 10.
        assert!((s.min[0] - 8.0).abs() < 1e-4 && (s.max[0] - 10.0).abs() < 1e-4, "{s:?}");
    }

    #[test]
    fn mirrored_node_keeps_faces_outward() {
        let mesh = parse(&glb(&cube(), r#"{"mesh":0,"scale":[-1,1,1]}"#), None, &|_| {}).unwrap();
        assert!(mesh::stats(&mesh).volume > 0.0);
    }

    #[test]
    fn gltf_with_data_uri() {
        let bin: Vec<u8> = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        let uri = base64::engine::general_purpose::STANDARD.encode(&bin);
        let json = format!(
            r#"{{"asset":{{"version":"2.0"}},"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"buffers":[{{"byteLength":36,"uri":"data:application/octet-stream;base64,{uri}"}}],"bufferViews":[{{"buffer":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}]}}"#
        );
        let mesh = parse(json.as_bytes(), None, &|_| {}).unwrap();
        assert_eq!(mesh.triangle_count(), 1);
    }

    #[test]
    fn compressed_and_broken_files_are_rejected() {
        let draco = br#"{"asset":{"version":"2.0"},"extensionsRequired":["KHR_draco_mesh_compression"]}"#;
        assert!(parse(draco, None, &|_| {}).unwrap_err().to_string().contains("Draco"));
        assert!(parse(b"{not json", None, &|_| {}).is_err());
        assert!(parse(b"glTF\x01\x00\x00\x00", None, &|_| {}).is_err());
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("a%20b.bin"), "a b.bin");
        assert_eq!(percent_decode("plain"), "plain");
    }
}
