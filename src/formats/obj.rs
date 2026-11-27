//! Wavefront OBJ with MTL materials: diffuse colour, opacity and the
//! diffuse texture. Polygons are split into triangles as fans. Vertex
//! colours after the position (`v x y z r g b`) are read too.

use std::collections::HashMap;
use std::path::Path;

use super::{LoadError, decode_texture, invalid, parse_f32};
use crate::math::Vec3;
use crate::mesh::{self, Material, Mesh};

/// Materials by name from MTL text, with texture paths still unresolved.
pub fn parse_mtl(text: &str) -> Vec<(String, [f32; 4], Option<String>)> {
    let mut out: Vec<(String, [f32; 4], Option<String>)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let mut it = line.split_ascii_whitespace();
        let Some(key) = it.next() else { continue };
        let rest: Vec<&str> = it.collect();
        let num = |i: usize| rest.get(i).and_then(|s| s.parse::<f32>().ok());
        match key {
            "newmtl" => out.push((rest.join(" "), [0.8, 0.8, 0.8, 1.0], None)),
            "Kd" => {
                if let (Some(m), Some(r)) = (out.last_mut(), num(0)) {
                    let g = num(1).unwrap_or(r);
                    let b = num(2).unwrap_or(r);
                    m.1 = [r, g, b, m.1[3]];
                }
            }
            "d" => {
                if let (Some(m), Some(d)) = (out.last_mut(), num(0)) {
                    m.1[3] = d.clamp(0.0, 1.0);
                }
            }
            "Tr" => {
                if let (Some(m), Some(t)) = (out.last_mut(), num(0)) {
                    m.1[3] = (1.0 - t).clamp(0.0, 1.0);
                }
            }
            "map_Kd" => {
                if let Some(m) = out.last_mut() {
                    // Options such as "-s 1 1 1" come before the file name.
                    let mut file = Vec::new();
                    let mut i = 0;
                    while i < rest.len() {
                        if rest[i].starts_with('-') && file.is_empty() {
                            i += match rest[i] {
                                "-s" | "-o" | "-t" => 4,
                                "-mm" => 3,
                                _ => 2,
                            };
                        } else {
                            file.push(rest[i]);
                            i += 1;
                        }
                    }
                    if !file.is_empty() {
                        m.2 = Some(file.join(" ").replace('\\', "/"));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// A 1-based (or negative, counted from the end) OBJ index.
fn resolve(token: &str, len: usize) -> Option<usize> {
    let i: i64 = token.parse().ok()?;
    let r = if i > 0 { i - 1 } else { len as i64 + i };
    (r >= 0 && (r as usize) < len).then_some(r as usize)
}

pub fn parse(bytes: &[u8], dir: Option<&Path>, progress: &dyn Fn(f32)) -> Result<Mesh, LoadError> {
    let text = String::from_utf8_lossy(bytes);
    let total = text.len().max(1);
    let mut v: Vec<Vec3> = Vec::new();
    let mut vc: Vec<[u8; 4]> = Vec::new();
    let mut vt: Vec<[f32; 2]> = Vec::new();
    // Output vertices: (position, uv) pairs.
    let mut ids: mesh::FastMap<(u32, u32), u32> = mesh::FastMap::default();
    let mut out_v: Vec<(u32, u32)> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut tri_material: Vec<u32> = Vec::new();
    let mut material_names: Vec<String> = Vec::new();
    let mut current = u32::MAX;
    let mut mtllibs: Vec<String> = Vec::new();
    let mut polygon: Vec<u32> = Vec::new();
    let mut done = 0usize;

    for (n, line) in text.lines().enumerate() {
        done += line.len() + 1;
        if n % (1 << 16) == 0 {
            progress(done as f32 / total as f32 * 0.85);
        }
        let line = line.trim_start();
        let mut it = line.split_ascii_whitespace();
        match it.next() {
            Some("v") => {
                let mut p = [0.0f32; 3];
                for c in &mut p {
                    *c = parse_f32(it.next().ok_or_else(|| invalid("a vertex is cut short"))?)?;
                }
                v.push(p);
                let rgb: Vec<f32> = it.take(3).filter_map(|s| s.parse().ok()).collect();
                if rgb.len() == 3 {
                    vc.resize(v.len() - 1, [255; 4]);
                    let b = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
                    vc.push([b(rgb[0]), b(rgb[1]), b(rgb[2]), 255]);
                }
            }
            Some("vt") => {
                let u = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let w = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                // OBJ's origin is bottom left; textures here are top left.
                vt.push([u, 1.0 - w]);
            }
            Some("f") => {
                polygon.clear();
                for corner in it {
                    let mut parts = corner.split('/');
                    let pi = parts
                        .next()
                        .and_then(|s| resolve(s, v.len()))
                        .ok_or_else(|| invalid("a face points at a vertex that does not exist"))?;
                    let ti = parts.next().and_then(|s| resolve(s, vt.len())).map_or(u32::MAX, |t| t as u32);
                    let key = (pi as u32, ti);
                    let id = *ids.entry(key).or_insert_with(|| {
                        out_v.push(key);
                        out_v.len() as u32 - 1
                    });
                    polygon.push(id);
                }
                for k in 1..polygon.len().saturating_sub(1) {
                    indices.extend_from_slice(&[polygon[0], polygon[k], polygon[k + 1]]);
                    tri_material.push(current);
                }
            }
            Some("usemtl") => {
                let name = it.collect::<Vec<_>>().join(" ");
                current = match material_names.iter().position(|m| *m == name) {
                    Some(i) => i as u32,
                    None => {
                        material_names.push(name);
                        material_names.len() as u32 - 1
                    }
                };
            }
            Some("mtllib") => mtllibs.push(it.collect::<Vec<_>>().join(" ")),
            _ => {}
        }
    }
    if indices.is_empty() {
        return Err(LoadError::Empty);
    }

    let positions: Vec<Vec3> = out_v.iter().map(|&(p, _)| v[p as usize]).collect();
    let mut mesh = Mesh::new(positions, Vec::new());
    mesh.y_up = true;
    if out_v.iter().any(|&(_, t)| t != u32::MAX) {
        mesh.uvs = Some(out_v.iter().map(|&(_, t)| vt.get(t as usize).copied().unwrap_or([0.0, 0.0])).collect());
    }
    if !vc.is_empty() {
        vc.resize(v.len(), [255; 4]);
        mesh.colors = Some(out_v.iter().map(|&(p, _)| vc[p as usize]).collect());
    }

    // Materials from the MTL files beside the OBJ.
    let mut library: Vec<(String, [f32; 4], Option<String>)> = Vec::new();
    if let Some(dir) = dir {
        for lib in &mtllibs {
            if let Ok(text) = std::fs::read_to_string(dir.join(lib)) {
                library.extend(parse_mtl(&text));
            }
        }
    }
    if !material_names.is_empty() {
        let mut texture_ids: HashMap<String, Option<usize>> = HashMap::new();
        for name in &material_names {
            let found = library.iter().find(|m| &m.0 == name);
            let color = found.map_or([0.8, 0.8, 0.8, 1.0], |m| m.1);
            let texture = match (found.and_then(|m| m.2.clone()), dir) {
                (Some(file), Some(dir)) => *texture_ids.entry(file.clone()).or_insert_with(|| {
                    let tex = std::fs::read(dir.join(&file)).ok().and_then(|b| decode_texture(&b))?;
                    mesh.textures.push(tex);
                    Some(mesh.textures.len() - 1)
                }),
                _ => None,
            };
            mesh.materials.push(Material { color, texture });
        }
        // Without any MTL file found, the names alone say nothing about colour.
        if library.is_empty() {
            mesh.materials.clear();
            mesh.indices = indices;
        } else {
            let (sorted, parts) = mesh::group_by_material(&indices, &tri_material);
            mesh.indices = sorted;
            mesh.parts = parts;
        }
    } else {
        mesh.indices = indices;
    }
    progress(1.0);
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::tests::cube;

    pub fn obj_text(mesh: &Mesh) -> String {
        let mut s = String::from("# test\no cube\n");
        for p in &mesh.positions {
            s.push_str(&format!("v {} {} {}\n", p[0], p[1], p[2]));
        }
        for t in mesh.indices.chunks_exact(3) {
            s.push_str(&format!("f {} {} {}\n", t[0] + 1, t[1] + 1, t[2] + 1));
        }
        s
    }

    #[test]
    fn cube_parses_y_up() {
        let mesh = parse(obj_text(&cube()).as_bytes(), None, &|_| {}).unwrap();
        assert_eq!(mesh.triangle_count(), 12);
        assert_eq!(mesh.positions.len(), 8);
        assert!(mesh.y_up);
        assert!((mesh::stats(&mesh).volume - 1.0).abs() < 1e-6);
    }

    #[test]
    fn quads_negative_indices_and_uvs() {
        let text = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nf -4/1 -3/2 -2/3 -1/4\n";
        let mesh = parse(text.as_bytes(), None, &|_| {}).unwrap();
        assert_eq!(mesh.triangle_count(), 2);
        let uvs = mesh.uvs.unwrap();
        assert_eq!(uvs[0], [0.0, 1.0]);
        assert_eq!(uvs[2], [1.0, 0.0]);
    }

    #[test]
    fn materials_from_mtl_file() {
        let dir = std::env::temp_dir().join(format!("stlv-obj-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("m.mtl"), "newmtl red\nKd 1 0 0\nnewmtl see\nKd 0 0 1\nd 0.5\n").unwrap();
        let text = "mtllib m.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl red\nf 1 2 3\nusemtl see\nf 1 3 2\nusemtl red\nf 2 3 1\n";
        let mesh = parse(text.as_bytes(), Some(&dir), &|_| {}).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(mesh.parts.len(), 2);
        assert_eq!(mesh.parts[0].count, 6);
        assert_eq!(mesh.materials[0].color, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(mesh.materials[1].color, [0.0, 0.0, 1.0, 0.5]);
    }

    #[test]
    fn diffuse_texture_is_loaded() {
        let dir = std::env::temp_dir().join(format!("stlv-objtex-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = crate::snapshot::png(2, 2, vec![10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255]).unwrap();
        std::fs::write(dir.join("wood.png"), png).unwrap();
        std::fs::write(dir.join("t.mtl"), "newmtl wood\nKd 1 1 1\nmap_Kd wood.png\n").unwrap();
        let text = "mtllib t.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl wood\nf 1/1 2/2 3/3\n";
        let mesh = parse(text.as_bytes(), Some(&dir), &|_| {}).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(mesh.textures.len(), 1);
        assert_eq!((mesh.textures[0].width, mesh.textures[0].height), (2, 2));
        assert_eq!(&mesh.textures[0].rgba[..4], &[10, 20, 30, 255]);
        assert_eq!(mesh.materials[0].texture, Some(0));
        assert!(mesh.uvs.is_some());
    }

    #[test]
    fn mtl_texture_names_skip_options() {
        let m = parse_mtl("newmtl a\nmap_Kd -s 1 1 1 tex\\wood grain.png\n");
        assert_eq!(m[0].2.as_deref(), Some("tex/wood grain.png"));
    }

    #[test]
    fn bad_face_index_is_an_error() {
        assert!(parse(b"v 0 0 0\nf 1 2 3\n", None, &|_| {}).is_err());
        assert_eq!(parse(b"v 0 0 0\n", None, &|_| {}).unwrap_err(), LoadError::Empty);
    }
}
