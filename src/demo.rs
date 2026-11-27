//! Made-up models for the Store screenshots, built from code: a spur gear,
//! a twisted vase and an L bracket, all in millimetres, Z up. Nothing
//! third-party is shipped.

use std::f32::consts::TAU;

use crate::math::{self, Vec3};
use crate::mesh::Mesh;

/// A closed (r, z) outline spun about Z. `radius(theta, r, z)` may reshape
/// each point's distance from the axis; points with r = 0 stay on it.
fn revolve(profile: &[(f32, f32)], segments: usize, radius: impl Fn(f32, f32, f32) -> f32) -> Mesh {
    let mut positions: Vec<Vec3> = Vec::new();
    let mut start = Vec::with_capacity(profile.len());
    for &(r, z) in profile {
        start.push(positions.len() as u32);
        if r == 0.0 {
            positions.push([0.0, 0.0, z]);
        } else {
            for j in 0..segments {
                let th = j as f32 / segments as f32 * TAU;
                let rr = radius(th, r, z);
                positions.push([rr * th.cos(), rr * th.sin(), z]);
            }
        }
    }
    let idx = |i: usize, j: usize| -> u32 {
        let i = i % profile.len();
        if profile[i].0 == 0.0 { start[i] } else { start[i] + (j % segments) as u32 }
    };
    let mut indices = Vec::new();
    for i in 0..profile.len() {
        for j in 0..segments {
            let (a, b, c, d) = (idx(i, j), idx(i, j + 1), idx(i + 1, j + 1), idx(i + 1, j));
            for t in [[a, b, c], [a, c, d]] {
                if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                    indices.extend_from_slice(&t);
                }
            }
        }
    }
    outward(Mesh::new(positions, indices))
}

/// Turns every face round if the solid came out inside out.
fn outward(mut mesh: Mesh) -> Mesh {
    if crate::mesh::stats(&mesh).volume < 0.0 {
        for t in mesh.indices.chunks_exact_mut(3) {
            t.swap(1, 2);
        }
    }
    mesh
}

/// A 24-tooth spur gear with a raised hub and a bore.
pub fn gear() -> Mesh {
    let teeth = 24.0;
    let (root, tip) = (27.0, 31.0);
    let outer = move |th: f32| {
        let f = (th / TAU * teeth).fract();
        // Trapezoid teeth with straight flanks.
        let k = if f < 0.18 {
            0.0
        } else if f < 0.32 {
            (f - 0.18) / 0.14
        } else if f < 0.62 {
            1.0
        } else if f < 0.76 {
            1.0 - (f - 0.62) / 0.14
        } else {
            0.0
        };
        root + (tip - root) * k
    };
    // r = -1 marks the toothed rim.
    let profile = [(6.0, 0.0), (-1.0, 0.0), (-1.0, 8.0), (20.0, 8.0), (20.0, 6.5), (13.0, 6.5), (13.0, 14.0), (6.0, 14.0)];
    let mut mesh = revolve(&profile, 24 * 20, move |th, r, _| if r < 0.0 { outer(th) } else { r });
    mesh.unit_mm = 1.0;
    mesh
}

/// A vase with six lobes that twist as they rise; 2 mm walls.
pub fn vase() -> Mesh {
    let height = 120.0;
    let wall = 2.0;
    let rows = 48;
    let base = |z: f32| {
        let t = z / height;
        // Narrow foot, round belly, flared lip.
        28.0 + 16.0 * (t * std::f32::consts::PI * 0.95).sin() - 10.0 * t + 9.0 * t.powi(6)
    };
    let mut profile = vec![(0.0, 0.0)];
    for i in 0..=rows {
        let z = i as f32 / rows as f32 * height;
        profile.push((base(z), z));
    }
    for i in (0..=rows).rev() {
        let z = (i as f32 / rows as f32 * (height - wall)) + wall;
        profile.push((base(z) - wall, z));
    }
    profile.push((0.0, wall));
    let mut mesh = revolve(&profile, 180, |th, r, z| r * (1.0 + 0.07 * (6.0 * th + z * 0.035).cos()));
    mesh.unit_mm = 1.0;
    mesh
}

/// Is `p` inside triangle (a, b, c)? 2D.
fn inside(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
    let s = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (d1, d2, d3) = (s(p, a, b), s(p, b, c), s(p, c, a));
    !(d1 < 0.0 || d2 < 0.0 || d3 < 0.0)
}

/// Triangulates a simple counter-clockwise polygon by clipping ears.
pub fn ear_clip(poly: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let mut left: Vec<usize> = (0..poly.len()).collect();
    let mut out = Vec::new();
    let mut guard = 0;
    while left.len() > 3 && guard < poly.len() * poly.len() {
        guard += 1;
        let n = left.len();
        let mut clipped = false;
        for k in 0..n {
            let (ia, ib, ic) = (left[(k + n - 1) % n], left[k], left[(k + 1) % n]);
            let (a, b, c) = (poly[ia], poly[ib], poly[ic]);
            let convex = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) > 1e-9;
            if !convex {
                continue;
            }
            if left.iter().any(|&o| o != ia && o != ib && o != ic && inside(poly[o], a, b, c)) {
                continue;
            }
            out.push([ia, ib, ic]);
            left.remove(k);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    if left.len() == 3 {
        out.push([left[0], left[1], left[2]]);
    }
    out
}

/// Pushes a 2D outline (x, z) along Y into a closed solid.
fn extrude(outline: &[[f32; 2]], depth: f32) -> Mesh {
    let n = outline.len();
    let mut positions = Vec::with_capacity(n * 2);
    for &[x, z] in outline {
        positions.push([x, 0.0, z]);
    }
    for &[x, z] in outline {
        positions.push([x, depth, z]);
    }
    let mut indices = Vec::new();
    for t in ear_clip(outline) {
        indices.extend_from_slice(&[t[0] as u32, t[1] as u32, t[2] as u32]);
        indices.extend_from_slice(&[(t[0] + n) as u32, (t[2] + n) as u32, (t[1] + n) as u32]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        let (a, b, c, d) = (i as u32, j as u32, (j + n) as u32, (i + n) as u32);
        indices.extend_from_slice(&[a, c, b, a, d, c]);
    }
    outward(Mesh::new(positions, indices))
}

fn arc(out: &mut Vec<[f32; 2]>, centre: [f32; 2], r: f32, from: f32, to: f32, steps: usize) {
    for s in 0..=steps {
        let a = from + (to - from) * s as f32 / steps as f32;
        out.push([centre[0] + r * a.cos(), centre[1] + r * a.sin()]);
    }
}

/// An L bracket: 60 mm base, 45 mm upright, 6 mm thick, 30 mm wide, with
/// a filleted inside corner, rounded ends and a triangular gusset.
pub fn bracket() -> Mesh {
    use std::f32::consts::{FRAC_PI_2, PI};
    let (t, base, up, r) = (6.0, 60.0, 45.0, 8.0);
    let mut o: Vec<[f32; 2]> = Vec::new();
    // Counter-clockwise in (x, z), starting at the outer heel.
    o.push([0.0, 0.0]);
    arc(&mut o, [base - t / 2.0, t / 2.0], t / 2.0, -FRAC_PI_2, FRAC_PI_2, 8);
    arc(&mut o, [t + r, t + r], r, -FRAC_PI_2, -PI, 10);
    arc(&mut o, [t / 2.0, up - t / 2.0], t / 2.0, 0.0, PI, 8);
    let plate = extrude(&o, 30.0);

    // A gusset in the middle of the width.
    let g = [[t, t], [t + 24.0, t], [t, t + 24.0]];
    let mut gusset = extrude(&g, 5.0);
    for p in &mut gusset.positions {
        p[1] += 12.5;
    }
    let mut mesh = plate;
    let base_index = mesh.positions.len() as u32;
    mesh.positions.extend(gusset.positions);
    mesh.indices.extend(gusset.indices.iter().map(|i| i + base_index));
    mesh.unit_mm = 1.0;
    mesh
}

/// A copy of `mesh` with a few triangles missing and a few turned round,
/// to show the print check finding problems.
pub fn damaged(mesh: &Mesh) -> Mesh {
    let mut m = mesh.clone();
    let tris = m.triangle_count();
    // A hole halfway up the side, a few triangles across.
    let target = [m.positions.iter().map(|p| p[0]).fold(f32::MIN, f32::max), 0.0, 60.0];
    let mut near: Vec<(f32, usize)> = (0..tris)
        .map(|t| {
            let [a, b, c] = m.triangle(t);
            let centre = math::scale(math::add(math::add(a, b), c), 1.0 / 3.0);
            (math::length(math::sub(centre, target)), t)
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut drop: Vec<usize> = near.iter().take(28).map(|&(_, t)| t).collect();
    drop.sort_unstable();
    for &t in drop.iter().rev() {
        m.indices.drain(t * 3..t * 3 + 3);
    }
    // Two flipped triangles elsewhere.
    for t in [tris / 3, tris / 3 + 1] {
        m.indices.swap(t * 3 + 1, t * 3 + 2);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{check, stats};

    #[test]
    fn demo_models_are_closed_and_outward() {
        for (name, m) in [("gear", gear()), ("vase", vase()), ("bracket plate", extrude(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], 1.0))] {
            let s = stats(&m);
            assert!(s.volume > 0.0, "{name}");
            let c = check(&m, s.volume);
            assert!(c.is_clean(), "{name}: {c:?}");
        }
        let s = stats(&bracket());
        assert!(s.volume > 0.0);
        assert!((s.max[0] - 60.0).abs() < 1e-3 && (s.max[2] - 45.0).abs() < 1e-3, "{s:?}");
    }

    #[test]
    fn gear_has_sensible_size() {
        let s = stats(&gear());
        assert!((s.max[0] - 31.0).abs() < 0.5, "{s:?}");
        assert_eq!(s.max[2], 14.0);
    }

    #[test]
    fn damaged_vase_shows_holes_and_flips() {
        let v = vase();
        let d = damaged(&v);
        let c = check(&d, stats(&d).volume);
        assert!(c.open_edges > 0);
        assert_eq!(c.flipped_faces, 2);
    }

    #[test]
    fn ear_clipping_an_l_shape() {
        let l = [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0], [1.0, 2.0], [0.0, 2.0]];
        let tris = ear_clip(&l);
        assert_eq!(tris.len(), 4);
        let area: f32 = tris
            .iter()
            .map(|t| {
                let (a, b, c) = (l[t[0]], l[t[1]], l[t[2]]);
                ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2.0
            })
            .sum();
        assert!((area - 3.0).abs() < 1e-5);
    }
}
