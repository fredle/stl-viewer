//! STL, binary and ASCII. Corners are welded into shared vertices so the
//! print check and smooth shading can see which triangles touch.

use super::{LoadError, invalid, parse_f32};
use crate::math::Vec3;
use crate::mesh::{self, Mesh};

/// Binary when the size matches the triangle count in the header, which
/// also catches binary files whose 80-byte header starts with "solid".
pub fn is_binary(bytes: &[u8]) -> bool {
    if bytes.len() < 84 {
        return false;
    }
    let n = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as u64;
    84 + n * 50 == bytes.len() as u64
}

pub fn parse(bytes: &[u8], progress: &dyn Fn(f32)) -> Result<Mesh, LoadError> {
    let corners = if is_binary(bytes) {
        binary_corners(bytes, &|f| progress(f * 0.4))?
    } else if bytes.trim_ascii_start().starts_with(b"solid") {
        ascii_corners(bytes, &|f| progress(f * 0.4))?
    } else if bytes.len() >= 84 {
        // A binary file with a wrong count: read the whole triangles there are.
        binary_corners(bytes, &|f| progress(f * 0.4))?
    } else {
        return Err(invalid("it is too short to be an STL file"));
    };
    if corners.is_empty() {
        return Err(LoadError::Empty);
    }
    let (positions, indices) = mesh::weld(&corners, &|f| progress(0.4 + f * 0.6));
    Ok(Mesh::new(positions, indices))
}

fn binary_corners(bytes: &[u8], progress: &dyn Fn(f32)) -> Result<Vec<Vec3>, LoadError> {
    let body = &bytes[84..];
    let count = body.len() / 50;
    let mut corners = Vec::with_capacity(count * 3);
    let f = |b: &[u8], at: usize| f32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    for (t, rec) in body.chunks_exact(50).enumerate() {
        for v in 0..3 {
            let at = 12 + v * 12;
            let p = [f(rec, at), f(rec, at + 4), f(rec, at + 8)];
            if !p.iter().all(|c| c.is_finite()) {
                return Err(invalid("a corner has a coordinate that is not a number"));
            }
            corners.push(p);
        }
        if t % (1 << 16) == 0 {
            progress(t as f32 / count.max(1) as f32);
        }
    }
    Ok(corners)
}

fn ascii_corners(bytes: &[u8], progress: &dyn Fn(f32)) -> Result<Vec<Vec3>, LoadError> {
    let text = String::from_utf8_lossy(bytes);
    let total = text.len().max(1);
    let mut corners = Vec::new();
    let mut tokens = text.split_ascii_whitespace();
    let mut seen = 0usize;
    while let Some(token) = tokens.next() {
        if token.eq_ignore_ascii_case("vertex") {
            let mut p = [0.0f32; 3];
            for c in &mut p {
                *c = parse_f32(tokens.next().ok_or_else(|| invalid("a vertex is cut short"))?)?;
            }
            corners.push(p);
            seen += 1;
            if seen % (1 << 16) == 0 {
                // Rough: the share of the text a typical vertex line takes.
                progress((seen * 40) as f32 / total as f32);
            }
        }
    }
    if corners.len() % 3 != 0 {
        corners.truncate(corners.len() / 3 * 3);
    }
    Ok(corners)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::mesh::tests::{cube, tetrahedron};

    /// A binary STL of `mesh`, as other tools write it.
    pub fn binary_stl(mesh: &Mesh, header: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; 80];
        out[..header.len()].copy_from_slice(header);
        out.extend_from_slice(&(mesh.triangle_count() as u32).to_le_bytes());
        for t in 0..mesh.triangle_count() {
            out.extend_from_slice(&[0u8; 12]);
            for p in mesh.triangle(t) {
                for c in p {
                    out.extend_from_slice(&c.to_le_bytes());
                }
            }
            out.extend_from_slice(&[0, 0]);
        }
        out
    }

    pub fn ascii_stl(mesh: &Mesh) -> String {
        let mut s = String::from("solid test\n");
        for t in 0..mesh.triangle_count() {
            s.push_str("  facet normal 0 0 0\n    outer loop\n");
            for p in mesh.triangle(t) {
                s.push_str(&format!("      vertex {} {} {}\n", p[0], p[1], p[2]));
            }
            s.push_str("    endloop\n  endfacet\n");
        }
        s.push_str("endsolid test\n");
        s
    }

    #[test]
    fn binary_cube_round_trips() {
        let bytes = binary_stl(&cube(), b"binary");
        assert!(is_binary(&bytes));
        let mesh = parse(&bytes, &|_| {}).unwrap();
        assert_eq!(mesh.triangle_count(), 12);
        assert_eq!(mesh.positions.len(), 8);
        let s = mesh::stats(&mesh);
        assert!((s.volume - 1.0).abs() < 1e-6);
    }

    #[test]
    fn binary_with_solid_header_is_still_binary() {
        let bytes = binary_stl(&tetrahedron(), b"solid but binary");
        let mesh = parse(&bytes, &|_| {}).unwrap();
        assert_eq!(mesh.triangle_count(), 4);
        assert_eq!(mesh.positions.len(), 4);
    }

    #[test]
    fn ascii_tetrahedron() {
        let text = ascii_stl(&tetrahedron());
        let mesh = parse(text.as_bytes(), &|_| {}).unwrap();
        assert_eq!(mesh.triangle_count(), 4);
        assert_eq!(mesh.positions.len(), 4);
        assert!((mesh::stats(&mesh).volume - 1.0 / 6.0).abs() < 1e-6);
        assert!(!mesh.y_up);
    }

    #[test]
    fn rubbish_is_rejected() {
        assert!(parse(b"hello", &|_| {}).is_err());
        assert!(parse(b"solid x\n facet normal 0 0 0 outer loop vertex 1 2\n", &|_| {}).is_err());
        assert_eq!(parse(b"solid x\nendsolid x\n", &|_| {}).unwrap_err(), LoadError::Empty);
    }
}
