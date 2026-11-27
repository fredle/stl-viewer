//! OFF (Object File Format): a vertex list and polygon list, optionally with
//! a colour after each face.

use std::collections::HashMap;

use super::{LoadError, invalid, parse_f32};
use crate::mesh::{self, Material, Mesh};

pub fn parse(bytes: &[u8], progress: &dyn Fn(f32)) -> Result<Mesh, LoadError> {
    let text = String::from_utf8_lossy(bytes);
    // Lines without comments, so a face's trailing colour stays on its line.
    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .collect();
    let mut at = 0;
    let first = lines.first().ok_or_else(|| invalid("the file is empty"))?;
    let mut counts: Vec<&str> = Vec::new();
    if first.ends_with("OFF") || first.starts_with("OFF") {
        // "OFF" alone, or "OFF nv nf ne" on one line.
        counts = first.split_ascii_whitespace().skip(1).collect();
        at = 1;
    }
    if counts.is_empty() {
        counts = lines.get(at).ok_or_else(|| invalid("the counts are missing"))?.split_ascii_whitespace().collect();
        at += 1;
    }
    let count = |i: usize| -> Result<usize, LoadError> {
        counts.get(i).and_then(|s| s.parse().ok()).ok_or_else(|| invalid("the counts line is not numbers"))
    };
    let (nv, nf) = (count(0)?, count(1)?);
    let mut positions = Vec::with_capacity(nv);
    for i in 0..nv {
        let line = lines.get(at + i).ok_or_else(|| invalid("there are fewer vertices than it says"))?;
        let mut it = line.split_ascii_whitespace();
        let mut p = [0.0f32; 3];
        for c in &mut p {
            *c = parse_f32(it.next().ok_or_else(|| invalid("a vertex is cut short"))?)?;
        }
        positions.push(p);
    }
    at += nv;
    let mut indices = Vec::new();
    let mut tri_colour: Vec<Option<[u8; 4]>> = Vec::new();
    for f in 0..nf {
        let Some(line) = lines.get(at + f) else { break };
        let w: Vec<&str> = line.split_ascii_whitespace().collect();
        let n: usize = w.first().and_then(|s| s.parse().ok()).ok_or_else(|| invalid("a face has no corner count"))?;
        if w.len() < 1 + n {
            return Err(invalid("a face is cut short"));
        }
        let ids: Vec<u32> = w[1..=n].iter().map(|s| s.parse::<u32>().unwrap_or(u32::MAX)).collect();
        if ids.iter().any(|&i| i as usize >= nv) {
            return Err(invalid("a face points at a vertex that does not exist"));
        }
        let extra: Vec<f32> = w[1 + n..].iter().filter_map(|s| s.parse().ok()).collect();
        let colour = (extra.len() >= 3).then(|| {
            // Integers run 0 to 255, decimals 0 to 1.
            let ints = w[1 + n..].iter().all(|s| !s.contains('.'));
            let b = |v: f32| if ints { v.clamp(0.0, 255.0) as u8 } else { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };
            let a = extra.get(3).map_or(255, |&a| b(a));
            [b(extra[0]), b(extra[1]), b(extra[2]), a]
        });
        for k in 1..n.saturating_sub(1) {
            indices.extend_from_slice(&[ids[0], ids[k], ids[k + 1]]);
            tri_colour.push(colour);
        }
        if f % (1 << 15) == 0 {
            progress(f as f32 / nf.max(1) as f32);
        }
    }
    if indices.is_empty() {
        return Err(LoadError::Empty);
    }
    let mut mesh = Mesh::new(positions, Vec::new());
    if tri_colour.iter().any(Option::is_some) {
        let mut ids: HashMap<[u8; 4], u32> = HashMap::new();
        let tri_material: Vec<u32> = tri_colour
            .iter()
            .map(|c| match c {
                None => u32::MAX,
                Some(c) => {
                    let next = ids.len() as u32;
                    *ids.entry(*c).or_insert_with(|| {
                        mesh.materials.push(Material { color: c.map(|v| v as f32 / 255.0), texture: None });
                        next
                    })
                }
            })
            .collect();
        let (sorted, parts) = mesh::group_by_material(&indices, &tri_material);
        mesh.indices = sorted;
        mesh.parts = parts;
    } else {
        mesh.indices = indices;
    }
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::tests::{cube, tetrahedron};

    fn off_text(mesh: &Mesh) -> String {
        let mut s = format!("OFF\n# made up\n{} {} 0\n", mesh.positions.len(), mesh.triangle_count());
        for p in &mesh.positions {
            s.push_str(&format!("{} {} {}\n", p[0], p[1], p[2]));
        }
        for t in mesh.indices.chunks_exact(3) {
            s.push_str(&format!("3 {} {} {}\n", t[0], t[1], t[2]));
        }
        s
    }

    #[test]
    fn cube_and_tetrahedron() {
        let mesh = parse(off_text(&cube()).as_bytes(), &|_| {}).unwrap();
        assert_eq!(mesh.triangle_count(), 12);
        assert!((mesh::stats(&mesh).volume - 1.0).abs() < 1e-6);
        let mesh = parse(off_text(&tetrahedron()).as_bytes(), &|_| {}).unwrap();
        assert!((mesh::stats(&mesh).volume - 1.0 / 6.0).abs() < 1e-6);
    }

    #[test]
    fn quad_with_colour() {
        let text = "OFF 4 1 0\n0 0 0\n1 0 0\n1 1 0\n0 1 0\n4 0 1 2 3 255 0 0\n";
        let mesh = parse(text.as_bytes(), &|_| {}).unwrap();
        assert_eq!(mesh.triangle_count(), 2);
        assert_eq!(mesh.materials[0].color, [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn broken_counts_are_rejected() {
        assert!(parse(b"OFF\nx y z\n", &|_| {}).is_err());
        assert!(parse(b"OFF\n3 1 0\n0 0 0\n", &|_| {}).is_err());
        assert!(parse(b"OFF\n3 1 0\n0 0 0\n1 0 0\n0 1 0\n3 0 1 7\n", &|_| {}).is_err());
    }
}
