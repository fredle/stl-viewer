//! One-click repair: removes duplicate and flat triangles, turns faces that
//! point the wrong way and fills holes. Works on a copy; the caller saves it
//! to a new file. No egui and no GL.
//!
//! What it does not do: split non-manifold edges, cut self-intersections or
//! close a flat sheet. The check run on the result says what is left.

use std::collections::HashMap;

use crate::math::{self, Vec3};
use crate::mesh::{self, Check, FastMap, Mesh};

/// Loops longer than this are closed with a fan instead of ear clipping,
/// which grows with the square of the loop.
const EAR_LIMIT: usize = 1500;
/// Beyond this many shells sitting inside another, leave them as they are.
const NESTED_LIMIT: usize = 200;
/// Longest outline (a rim plus the rims inside it) that gets ear clipped.
const JOINED_LIMIT: usize = 6000;

pub struct Repaired {
    /// Welded copy with the fixes applied.
    pub mesh: Mesh,
    pub before: Check,
    pub after: Check,
    /// Duplicate and flat triangles taken out.
    pub removed: usize,
    pub holes_filled: usize,
    /// Triangles whose winding was turned round.
    pub turned: usize,
}

impl Repaired {
    /// Nothing the print check looks for is left.
    pub fn complete(&self) -> bool {
        self.after.is_clean() && self.mesh.triangle_count() > 0
    }
}

/// A working triangle: welded vertex ids, material and whether it was turned
/// (`added` ones closed a hole).
#[derive(Clone, Copy)]
struct Tri {
    v: [u32; 3],
    material: u32,
    alive: bool,
    turned: bool,
    added: bool,
}

impl Tri {
    fn flip(&mut self) {
        self.v.swap(1, 2);
        self.turned = !self.turned;
    }
}

fn edge_key(a: u32, b: u32) -> u64 {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    ((lo as u64) << 32) | hi as u64
}

fn sorted(mut v: [u32; 3]) -> [u32; 3] {
    v.sort_unstable();
    v
}

fn repeats(v: [u32; 3]) -> bool {
    v[0] == v[1] || v[1] == v[2] || v[0] == v[2]
}

type P = [f64; 3];

fn wide(p: Vec3) -> P {
    [p[0] as f64, p[1] as f64, p[2] as f64]
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: P, b: P) -> P {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Three corners on one line (to within a millionth of the longest side).
fn flat_triangle(points: &[Vec3], v: [u32; 3]) -> bool {
    let [a, b, c] = v.map(|i| wide(points[i as usize]));
    let (ab, ac, bc) = (sub(b, a), sub(c, a), sub(c, b));
    let longest = dot(ab, ab).max(dot(ac, ac)).max(dot(bc, bc));
    let n = cross(ab, ac);
    dot(n, n) <= longest * longest * 1e-12
}

fn drop_duplicates(tris: &mut [Tri]) -> usize {
    let mut keys: Vec<([u32; 3], u32)> = tris
        .iter()
        .enumerate()
        .filter(|(_, t)| t.alive)
        .map(|(i, t)| (sorted(t.v), i as u32))
        .collect();
    keys.sort_unstable();
    let mut removed = 0;
    for w in keys.windows(2) {
        if w[0].0 == w[1].0 {
            tris[w[1].1 as usize].alive = false;
            removed += 1;
        }
    }
    removed
}

/// Takes out triangles with all corners on one line. Where one has a
/// neighbour across its long side, the neighbour is split at the middle
/// corner so no crack is left behind.
fn drop_flat(points: &[Vec3], tris: &mut Vec<Tri>) -> usize {
    let mut queue: Vec<u32> = (0..tris.len() as u32)
        .filter(|&i| tris[i as usize].alive && flat_triangle(points, tris[i as usize].v))
        .collect();
    if queue.is_empty() {
        return 0;
    }
    let mut around: HashMap<u64, Vec<u32>> = HashMap::with_capacity(tris.len() * 3 / 2);
    for (i, t) in tris.iter().enumerate().filter(|(_, t)| t.alive) {
        for k in 0..3 {
            around.entry(edge_key(t.v[k], t.v[(k + 1) % 3])).or_default().push(i as u32);
        }
    }
    let mut removed = 0;
    // Splitting can make new flat triangles; the budget stops any loop.
    let mut budget = queue.len() * 4 + 64;
    while let Some(i) = queue.pop() {
        if budget == 0 {
            break;
        }
        budget -= 1;
        let t = tris[i as usize];
        if !t.alive {
            continue;
        }
        let length = |k: usize| {
            let d = sub(wide(points[t.v[k] as usize]), wide(points[t.v[(k + 1) % 3] as usize]));
            dot(d, d)
        };
        let long = (0..3).max_by(|&a, &b| length(a).total_cmp(&length(b))).unwrap_or(0);
        let (a, b, middle) = (t.v[long], t.v[(long + 1) % 3], t.v[(long + 2) % 3]);
        let others: Vec<u32> = around
            .get(&edge_key(a, b))
            .map(|list| list.iter().copied().filter(|&o| o != i && tris[o as usize].alive).collect())
            .unwrap_or_default();
        if others.len() > 1 {
            continue;
        }
        let mut new = Vec::new();
        if let Some(&o) = others.first() {
            let n = tris[o as usize];
            let Some(k) = (0..3).find(|&k| edge_key(n.v[k], n.v[(k + 1) % 3]) == edge_key(a, b)) else { continue };
            let (x, y, apex) = (n.v[k], n.v[(k + 1) % 3], n.v[(k + 2) % 3]);
            let taken = around.get(&edge_key(middle, apex)).is_some_and(|l| l.iter().any(|&q| q != i && tris[q as usize].alive));
            if apex == middle || taken {
                continue;
            }
            new.push(Tri { v: [x, middle, apex], ..n });
            new.push(Tri { v: [middle, y, apex], ..n });
            tris[o as usize].alive = false;
        }
        tris[i as usize].alive = false;
        removed += 1;
        for tri in new {
            let id = tris.len() as u32;
            tris.push(tri);
            for k in 0..3 {
                around.entry(edge_key(tri.v[k], tri.v[(k + 1) % 3])).or_default().push(id);
            }
            if flat_triangle(points, tri.v) {
                queue.push(id);
            }
        }
    }
    removed
}

/// Every side of every living triangle, sorted by edge:
/// (edge, triangle, runs from the higher id to the lower).
fn edge_list(tris: &[Tri]) -> Vec<(u64, u32, bool)> {
    let mut edges = Vec::with_capacity(tris.len() * 3);
    for (i, t) in tris.iter().enumerate().filter(|(_, t)| t.alive) {
        for k in 0..3 {
            let (a, b) = (t.v[k], t.v[(k + 1) % 3]);
            edges.push((edge_key(a, b), i as u32, a > b));
        }
    }
    edges.sort_unstable();
    edges
}

/// Pieces joined across edges that exactly two triangles share. Within each,
/// turns the smaller side so neighbours agree. Returns each triangle's piece.
fn make_consistent(tris: &mut [Tri]) -> (Vec<u32>, usize) {
    // Neighbour across each side, and whether the two disagree.
    let mut next = vec![[(u32::MAX, false); 3]; tris.len()];
    let edges = edge_list(tris);
    let side = |t: &Tri, key: u64| (0..3).find(|&k| edge_key(t.v[k], t.v[(k + 1) % 3]) == key).unwrap_or(0);
    let mut i = 0;
    while i < edges.len() {
        let mut j = i + 1;
        while j < edges.len() && edges[j].0 == edges[i].0 {
            j += 1;
        }
        if j - i == 2 {
            let ((key, a, da), (_, b, db)) = (edges[i], edges[i + 1]);
            next[a as usize][side(&tris[a as usize], key)] = (b, da == db);
            next[b as usize][side(&tris[b as usize], key)] = (a, da == db);
        }
        i = j;
    }
    drop(edges);

    let mut piece = vec![u32::MAX; tris.len()];
    let mut turn = vec![false; tris.len()];
    let mut pieces = 0;
    let mut members: Vec<u32> = Vec::new();
    for start in 0..tris.len() {
        if !tris[start].alive || piece[start] != u32::MAX {
            continue;
        }
        piece[start] = pieces;
        members.clear();
        members.push(start as u32);
        let mut head = 0;
        while head < members.len() {
            let t = members[head] as usize;
            head += 1;
            for (o, differ) in next[t] {
                if o != u32::MAX && piece[o as usize] == u32::MAX {
                    piece[o as usize] = pieces;
                    turn[o as usize] = turn[t] ^ differ;
                    members.push(o);
                }
            }
        }
        let turned = members.iter().filter(|&&m| turn[m as usize]).count();
        let invert = turned * 2 > members.len();
        for &m in &members {
            if turn[m as usize] != invert {
                tris[m as usize].flip();
            }
        }
        pieces += 1;
    }
    (piece, pieces as usize)
}

/// Which pieces have every corner in one plane: filling those would only make
/// a solid with no thickness.
fn flat_pieces(points: &[Vec3], tris: &[Tri], piece: &[u32], pieces: usize) -> Vec<bool> {
    let mut plane: Vec<Option<(P, P, f64)>> = vec![None; pieces];
    let mut flat = vec![true; pieces];
    for (i, t) in tris.iter().enumerate().filter(|(_, t)| t.alive) {
        let k = piece[i] as usize;
        if !flat[k] {
            continue;
        }
        let [a, b, c] = t.v.map(|v| wide(points[v as usize]));
        let (origin, n, size) = *plane[k].get_or_insert_with(|| {
            let n = cross(sub(b, a), sub(c, a));
            let len = dot(n, n).sqrt().max(f64::MIN_POSITIVE);
            (a, n.map(|x| x / len), dot(sub(b, a), sub(b, a)).sqrt())
        });
        flat[k] = [a, b, c].iter().all(|&p| {
            let d = sub(p, origin);
            dot(d, n).abs() <= 1e-5 * size.max(dot(d, d).sqrt())
        });
    }
    flat
}

/// Cuts a closed walk into loops that visit each vertex once, following the
/// directions the new triangles need.
fn hole_loops(boundary: &[(u32, u32, u32)]) -> Vec<(Vec<u32>, u32)> {
    let mut out_of: FastMap<u32, Vec<(u32, u32)>> = FastMap::default();
    for &(a, b, tri) in boundary {
        out_of.entry(a).or_default().push((b, tri));
    }
    let mut loops = Vec::new();
    let mut path: Vec<u32> = Vec::new();
    let mut at: FastMap<u32, usize> = FastMap::default();
    for &(start, _, _) in boundary {
        let mut v = start;
        while let Some((w, tri)) = out_of.get_mut(&v).and_then(Vec::pop) {
            at.entry(v).or_insert_with(|| {
                path.push(v);
                path.len() - 1
            });
            if let Some(&from) = at.get(&w) {
                let ring = path.split_off(from);
                for p in &ring {
                    at.remove(p);
                }
                if ring.len() >= 3 {
                    loops.push((ring, tri));
                }
            }
            v = w;
        }
        path.clear();
        at.clear();
    }
    loops
}

/// The plane that best fits a bent loop (Newell's method). The length of the
/// result is twice the area the loop encloses in that plane.
fn newell(p: &[P]) -> P {
    let mut n = [0.0f64; 3];
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    n
}

/// Flattens points by dropping the axis closest to `n`, so that a loop whose
/// normal is `n` runs anticlockwise.
fn project(n: P) -> Option<impl Fn(P) -> [f64; 2]> {
    let drop = (0..3).max_by(|&a, &b| n[a].abs().total_cmp(&n[b].abs()))?;
    let (u, w) = ((drop + 1) % 3, (drop + 2) % 3);
    let sign = n[drop].signum();
    Some(move |p: P| [p[u], p[w] * sign])
}

fn area2(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Whether the segments `ab` and `cd` touch or cross.
fn meet(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let (d1, d2, d3, d4) = (area2(c, d, a), area2(c, d, b), area2(a, b, c), area2(a, b, d));
    if d1 == 0.0 && d2 == 0.0 {
        // In line: they meet if their boxes do.
        return (0..2).all(|x| a[x].max(b[x]) >= c[x].min(d[x]) && c[x].max(d[x]) >= a[x].min(b[x]));
    }
    d1 * d2 <= 0.0 && d3 * d4 <= 0.0
}

fn in_polygon(q: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let mut odd = false;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        if (a[1] > q[1]) != (b[1] > q[1]) && q[0] < a[0] + (q[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            odd = !odd;
        }
    }
    odd
}

/// Turns a rim and the rims inside it into one outline, by cutting from each
/// inner rim to the outside. `None` when no clear cut can be found.
fn join_rims(points: &[Vec3], outer: &[u32], holes: &[&[u32]], used: &dyn Fn(u32, u32) -> bool) -> Option<Vec<u32>> {
    let p: Vec<P> = outer.iter().map(|&v| wide(points[v as usize])).collect();
    let flat = project(newell(&p))?;
    let q = |v: u32| flat(wide(points[v as usize]));
    let mut order: Vec<(f64, usize, usize)> = holes
        .iter()
        .enumerate()
        .map(|(h, ring)| {
            let right = (0..ring.len()).max_by(|&a, &b| q(ring[a])[0].total_cmp(&q(ring[b])[0])).unwrap_or(0);
            (q(ring[right])[0], h, right)
        })
        .collect();
    order.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut line = outer.to_vec();
    for (done, &(_, h, start)) in order.iter().enumerate() {
        let hole = holes[h];
        let from = hole[start];
        let a = q(from);
        let dist = |v: u32| (q(v)[0] - a[0]).powi(2) + (q(v)[1] - a[1]).powi(2);
        let mut near: Vec<usize> = (0..line.len()).collect();
        near.sort_by(|&x, &y| dist(line[x]).total_cmp(&dist(line[y])));
        let at = near.into_iter().find(|&i| {
            let m = line.len();
            let (prev, v, next) = (q(line[(i + m - 1) % m]), q(line[i]), q(line[(i + 1) % m]));
            // The cut must leave this corner on the inside of the outline.
            let inward = if area2(prev, v, next) >= 0.0 {
                area2(v, next, a) > 0.0 && area2(prev, v, a) > 0.0
            } else {
                area2(v, next, a) > 0.0 || area2(prev, v, a) > 0.0
            };
            let to = line[i];
            let clear = |ring: &[u32]| {
                (0..ring.len()).all(|k| {
                    let (c, d) = (ring[k], ring[(k + 1) % ring.len()]);
                    c == from || d == from || c == to || d == to || !meet(a, v, q(c), q(d))
                })
            };
            inward && !used(from, to) && clear(&line) && order[done..].iter().all(|o| clear(holes[o.1]))
        })?;
        let mut joined = Vec::with_capacity(line.len() + hole.len() + 2);
        joined.extend_from_slice(&line[..=at]);
        joined.extend((0..=hole.len()).map(|k| hole[(start + k) % hole.len()]));
        joined.extend_from_slice(&line[at..]);
        line = joined;
    }
    Some(line)
}

/// One rim of a hole, and what is needed to tell whether it lies inside another.
struct Rim {
    ring: Vec<u32>,
    owner: u32,
    normal: P,
    centre: P,
    area: f64,
    /// Longest side of its box.
    size: f64,
    min: P,
    max: P,
}

impl Rim {
    fn new(points: &[Vec3], ring: Vec<u32>, owner: u32) -> Rim {
        let p: Vec<P> = ring.iter().map(|&v| wide(points[v as usize])).collect();
        let n = newell(&p);
        let len = dot(n, n).sqrt();
        let (mut min, mut max, mut sum) = ([f64::MAX; 3], [f64::MIN; 3], [0.0; 3]);
        for v in &p {
            for x in 0..3 {
                min[x] = min[x].min(v[x]);
                max[x] = max[x].max(v[x]);
                sum[x] += v[x];
            }
        }
        Rim {
            owner,
            normal: n.map(|x| x / len.max(f64::MIN_POSITIVE)),
            centre: sum.map(|s| s / p.len() as f64),
            area: len / 2.0,
            size: (0..3).map(|x| max[x] - min[x]).fold(0.0, f64::max),
            min,
            max,
            ring,
        }
    }

    /// How far `other` strays from this rim's plane, if all of it lies within
    /// this rim seen along the normal.
    fn encloses(&self, points: &[Vec3], other: &Rim) -> Option<f64> {
        if other.area >= self.area {
            return None;
        }
        let flat = project(self.normal)?;
        let outline: Vec<[f64; 2]> = self.ring.iter().map(|&v| flat(wide(points[v as usize]))).collect();
        let edge = (self.size * 1e-5).powi(2);
        let mut off = 0.0f64;
        for &v in &other.ring {
            let p = wide(points[v as usize]);
            let a = flat(p);
            if !in_polygon(a, &outline) {
                return None;
            }
            // Touching the outline is not inside it.
            let touches = (0..outline.len()).any(|i| {
                let (s, e) = (outline[i], outline[(i + 1) % outline.len()]);
                let d = [e[0] - s[0], e[1] - s[1]];
                let t = (((a[0] - s[0]) * d[0] + (a[1] - s[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
                (a[0] - s[0] - t * d[0]).powi(2) + (a[1] - s[1] - t * d[1]).powi(2) <= edge
            });
            if touches {
                return None;
            }
            off = off.max(dot(sub(p, self.centre), self.normal).abs());
        }
        Some(off)
    }
}

/// Which rims to cap together, as (outer, inner ones). Rims that lie inside
/// one another in a way a cap could get wrong are in no group, so they stay
/// open and the repair is reported as partial.
fn group_rims(points: &[Vec3], rims: &[Rim]) -> Vec<(usize, Vec<usize>)> {
    let mut by_x: Vec<usize> = (0..rims.len()).collect();
    by_x.sort_by(|&a, &b| rims[a].min[0].total_cmp(&rims[b].min[0]));
    // For each rim: the rims around it in the same plane.
    let mut around: Vec<Vec<usize>> = vec![Vec::new(); rims.len()];
    let mut near: Vec<(usize, usize)> = Vec::new();
    for (i, a) in rims.iter().enumerate() {
        let slack = a.size * 0.25;
        let first = by_x.partition_point(|&j| rims[j].min[0] < a.min[0] - slack);
        for &j in by_x[first..].iter().take_while(|&&j| rims[j].min[0] <= a.max[0] + slack) {
            let b = &rims[j];
            if i == j || (0..3).any(|x| b.min[x] < a.min[x] - slack || b.max[x] > a.max[x] + slack) {
                continue;
            }
            match a.encloses(points, b) {
                Some(off) if off <= a.size * 1e-4 => around[j].push(i),
                // Sunk a little below (or above) the outer rim: a dented
                // annulus or two separate openings, no telling which.
                Some(off) if off <= 0.25 * (a.area / std::f64::consts::PI).sqrt() && dot(a.normal, b.normal) < 0.0 => near.push((i, j)),
                _ => {}
            }
        }
    }
    let mut holes: Vec<Vec<usize>> = vec![Vec::new(); rims.len()];
    let mut open = vec![false; rims.len()];
    let mut children = vec![false; rims.len()];
    for j in 0..rims.len() {
        if let Some(&parent) = around[j].iter().min_by(|&&a, &&b| rims[a].area.total_cmp(&rims[b].area)) {
            children[parent] = true;
            // Every other rim in is an island, capped on its own.
            if around[j].len() % 2 == 1 {
                holes[parent].push(j);
                // An inner rim must run the other way round.
                if dot(rims[parent].normal, rims[j].normal) >= 0.0 {
                    open[parent] = true;
                }
            }
        }
    }
    for (i, j) in near {
        let alone = |k: usize| around[k].is_empty() && !children[k];
        if alone(i) && alone(j) {
            open[i] = true;
            open[j] = true;
        }
    }
    (0..rims.len())
        .filter(|&i| around[i].len() % 2 == 0 && !open[i])
        .map(|i| (i, std::mem::take(&mut holes[i])))
        .collect()
}

/// Ear clipping in the loop's own plane. `None` when it cannot be done
/// without crossing itself or reusing an edge the mesh already has.
fn ear_clip(points: &[Vec3], ring: &[u32], used: &dyn Fn(u32, u32) -> bool) -> Option<Vec<[u32; 3]>> {
    let p: Vec<P> = ring.iter().map(|&v| wide(points[v as usize])).collect();
    let flat = project(newell(&p))?;
    let q: Vec<[f64; 2]> = p.iter().map(|&p| flat(p)).collect();

    let mut left: Vec<usize> = (0..ring.len()).collect();
    let mut out = Vec::with_capacity(ring.len() - 2);
    let mut from = 0;
    while left.len() > 3 {
        let m = left.len();
        let ear = (0..m).map(|k| (from + k) % m).find(|&i| {
            let (a, b, c) = (left[(i + m - 1) % m], left[i], left[(i + 1) % m]);
            area2(q[a], q[b], q[c]) > 0.0
                && !used(ring[a], ring[c])
                && left.iter().all(|&o| {
                    // A joined outline passes some corners twice.
                    [a, b, c].iter().any(|&e| ring[e] == ring[o])
                        || !(area2(q[a], q[b], q[o]) >= 0.0 && area2(q[b], q[c], q[o]) >= 0.0 && area2(q[c], q[a], q[o]) >= 0.0)
                })
        })?;
        out.push([ring[left[(ear + m - 1) % m]], ring[left[ear]], ring[left[(ear + 1) % m]]]);
        left.remove(ear);
        from = ear.saturating_sub(1);
    }
    let last = [ring[left[0]], ring[left[1]], ring[left[2]]];
    if flat_triangle(points, last) {
        return None;
    }
    out.push(last);
    Some(out)
}

/// Closes every hole it can. New triangles copy the material beside them.
fn fill_holes(points: &mut Vec<Vec3>, tris: &mut Vec<Tri>, piece: &[u32], pieces: usize) -> usize {
    let edges = edge_list(tris);
    let mut boundary: Vec<(u32, u32, u32)> = Vec::new();
    let mut i = 0;
    while i < edges.len() {
        let mut j = i + 1;
        while j < edges.len() && edges[j].0 == edges[i].0 {
            j += 1;
        }
        if j - i == 1 {
            let (key, t, reversed) = edges[i];
            let (lo, hi) = ((key >> 32) as u32, key as u32);
            // The new triangle runs the edge the other way.
            let (a, b) = if reversed { (lo, hi) } else { (hi, lo) };
            boundary.push((a, b, t));
        }
        i = j;
    }
    if boundary.is_empty() {
        return 0;
    }
    let flat = flat_pieces(points, tris, piece, pieces);
    let mut diagonals: std::collections::HashSet<u64> = Default::default();
    let rims: Vec<Rim> = hole_loops(&boundary)
        .into_iter()
        .filter(|&(_, owner)| !flat[piece[owner as usize] as usize])
        .map(|(ring, owner)| Rim::new(points, ring, owner))
        .collect();
    let mut filled = 0;
    for (outer, holes) in group_rims(points, &rims) {
        let rim = &rims[outer];
        let used = |a: u32, b: u32, diagonals: &std::collections::HashSet<u64>| {
            let key = edge_key(a, b);
            let at = edges.partition_point(|e| e.0 < key);
            edges.get(at).is_some_and(|e| e.0 == key) || diagonals.contains(&key)
        };
        let new = if holes.is_empty() {
            let ring = &rim.ring;
            let clipped = (ring.len() <= EAR_LIMIT).then(|| ear_clip(points, ring, &|a, b| used(a, b, &diagonals))).flatten();
            clipped.unwrap_or_else(|| {
                let mut sum = [0.0f64; 3];
                for &v in ring {
                    let p = wide(points[v as usize]);
                    sum = [sum[0] + p[0], sum[1] + p[1], sum[2] + p[2]];
                }
                let centre = points.len() as u32;
                points.push(sum.map(|s| (s / ring.len() as f64) as f32));
                (0..ring.len()).map(|i| [ring[i], ring[(i + 1) % ring.len()], centre]).collect()
            })
        } else {
            // A fan would cover the holes, so there is no fallback here.
            if rim.ring.len() + holes.iter().map(|&h| rims[h].ring.len() + 2).sum::<usize>() > JOINED_LIMIT {
                continue;
            }
            let inner: Vec<&[u32]> = holes.iter().map(|&h| rims[h].ring.as_slice()).collect();
            let Some(line) = join_rims(points, &rim.ring, &inner, &|a, b| used(a, b, &diagonals)) else { continue };
            // The cuts are spoken for: no ear may use them as a diagonal.
            let cut: std::collections::HashSet<u64> = line.iter().zip(line.iter().cycle().skip(1)).map(|(&a, &b)| edge_key(a, b)).collect();
            let Some(new) = ear_clip(points, &line, &|a, b| used(a, b, &diagonals) || cut.contains(&edge_key(a, b))) else { continue };
            new
        };
        let material = tris[rim.owner as usize].material;
        for v in new {
            for e in 0..3 {
                diagonals.insert(edge_key(v[e], v[(e + 1) % 3]));
            }
            tris.push(Tri { v, material, alive: true, turned: false, added: true });
        }
        filled += 1 + holes.len();
    }
    filled
}

/// Whether a ray from `from` crosses the piece an odd number of times.
fn inside(points: &[Vec3], tris: &[Tri], members: &[u32], from: Vec3) -> bool {
    // A skewed direction, so the ray rarely grazes an edge.
    let dir = math::normalize([0.5773, 0.5271, 0.6233]);
    members
        .iter()
        .filter(|&&m| {
            let [a, b, c] = tris[m as usize].v.map(|v| points[v as usize]);
            math::ray_triangle(from, dir, a, b, c).is_some()
        })
        .count()
        % 2
        == 1
}

/// Turns closed pieces that are wholly inside out. A closed piece inside
/// another is left alone: it may be a hollow, which faces inwards on purpose.
fn face_outwards(points: &[Vec3], tris: &mut [Tri], piece: &[u32], pieces: usize) {
    let mut members: Vec<Vec<u32>> = vec![Vec::new(); pieces];
    for (i, t) in tris.iter().enumerate() {
        if t.alive {
            members[piece[i] as usize].push(i as u32);
        }
    }
    let mut closed = vec![true; pieces];
    let edges = edge_list(tris);
    let mut i = 0;
    while i < edges.len() {
        let mut j = i + 1;
        while j < edges.len() && edges[j].0 == edges[i].0 {
            j += 1;
        }
        if j - i != 2 {
            for e in &edges[i..j] {
                closed[piece[e.1 as usize] as usize] = false;
            }
        }
        i = j;
    }
    drop(edges);
    let mut boxes = vec![([f32::MAX; 3], [f32::MIN; 3]); pieces];
    for k in 0..pieces {
        for &m in &members[k] {
            for v in tris[m as usize].v {
                for a in 0..3 {
                    boxes[k].0[a] = boxes[k].0[a].min(points[v as usize][a]);
                    boxes[k].1[a] = boxes[k].1[a].max(points[v as usize][a]);
                }
            }
        }
    }
    let within = |a: usize, b: usize| (0..3).all(|x| boxes[a].0[x] >= boxes[b].0[x] && boxes[a].1[x] <= boxes[b].1[x]);
    let shut: Vec<usize> = (0..pieces).filter(|&k| closed[k] && !members[k].is_empty()).collect();
    let mut tests = 0;
    for &k in &shut {
        let origin = wide(boxes[k].0);
        let volume: f64 = members[k]
            .iter()
            .map(|&m| {
                let [a, b, c] = tris[m as usize].v.map(|v| sub(wide(points[v as usize]), origin));
                dot(a, cross(b, c))
            })
            .sum();
        if volume >= 0.0 {
            continue;
        }
        let from = points[tris[members[k][0] as usize].v[0] as usize];
        let hollow = shut.iter().any(|&o| {
            if o == k || !within(k, o) {
                return false;
            }
            tests += 1;
            tests > NESTED_LIMIT || inside(points, tris, &members[o], from)
        });
        if !hollow {
            for &m in &members[k] {
                tris[m as usize].flip();
            }
        }
    }
}

/// Repairs a copy of `mesh`. `progress` gets 0 to 1. Slow for big models:
/// call it off the UI thread.
pub fn repair(mesh: &Mesh, progress: &dyn Fn(f32)) -> Repaired {
    let before = mesh::check(mesh, mesh::stats(mesh).volume);
    progress(0.2);

    let (canon, rep) = mesh::position_ids(&mesh.positions);
    let mut points: Vec<Vec3> = rep.iter().map(|&i| mesh.positions[i as usize]).collect();
    let mut tris: Vec<Tri> = Vec::with_capacity(mesh.triangle_count());
    let mut removed = 0;
    for part in mesh.draw_parts() {
        let material = part.material.map_or(u32::MAX, |m| m as u32);
        let range = part.first as usize..(part.first + part.count) as usize;
        for c in mesh.indices[range].chunks_exact(3) {
            let v = [canon[c[0] as usize], canon[c[1] as usize], canon[c[2] as usize]];
            if repeats(v) {
                removed += 1;
            } else {
                tris.push(Tri { v, material, alive: true, turned: false, added: false });
            }
        }
    }
    removed += drop_duplicates(&mut tris);
    removed += drop_flat(&points, &mut tris);
    removed += drop_duplicates(&mut tris);
    progress(0.4);

    let (mut piece, mut pieces) = make_consistent(&mut tris);
    progress(0.55);
    let holes_filled = fill_holes(&mut points, &mut tris, &piece, pieces);
    // A cap can join pieces into one: find them again before judging which
    // way each faces.
    if holes_filled > 0 {
        (piece, pieces) = make_consistent(&mut tris);
    }
    progress(0.7);
    face_outwards(&points, &mut tris, &piece, pieces);
    progress(0.8);

    let turned = tris.iter().filter(|t| t.alive && t.turned && !t.added).count();
    // Only the vertices still in use, in a fresh mesh.
    let mut new_id = vec![u32::MAX; points.len()];
    let mut positions = Vec::with_capacity(points.len());
    let mut indices = Vec::with_capacity(tris.len() * 3);
    let mut materials = Vec::with_capacity(tris.len());
    for t in tris.iter().filter(|t| t.alive) {
        for v in t.v {
            let id = &mut new_id[v as usize];
            if *id == u32::MAX {
                *id = positions.len() as u32;
                positions.push(points[v as usize]);
            }
            indices.push(*id);
        }
        materials.push(t.material);
    }
    let (indices, parts) = if mesh.parts.is_empty() {
        (indices, Vec::new())
    } else {
        mesh::group_by_material(&indices, &materials)
    };
    let fixed = Mesh {
        positions,
        indices,
        parts,
        materials: mesh.materials.clone(),
        unit_mm: mesh.unit_mm,
        y_up: mesh.y_up,
        ..Default::default()
    };
    let after = mesh::check(&fixed, mesh::stats(&fixed).volume);
    progress(1.0);
    Repaired { mesh: fixed, before, after, removed, holes_filled, turned }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::stats;
    use crate::mesh::tests::{cube, tetrahedron};

    fn run(mesh: &Mesh) -> Repaired {
        repair(mesh, &|_| {})
    }

    fn volume(r: &Repaired) -> f64 {
        stats(&r.mesh).volume
    }

    /// A second copy of `other`, moved by `by` and scaled by `scale`.
    fn add(mesh: &mut Mesh, other: &Mesh, scale: f32, by: Vec3) {
        let base = mesh.positions.len() as u32;
        mesh.positions.extend(other.positions.iter().map(|&p| math::add(math::scale(p, scale), by)));
        mesh.indices.extend(other.indices.iter().map(|i| i + base));
    }

    fn invert(mesh: &mut Mesh) {
        for t in mesh.indices.chunks_exact_mut(3) {
            t.swap(1, 2);
        }
    }

    #[test]
    fn a_sound_mesh_is_left_alone() {
        let r = run(&cube());
        assert!(r.complete());
        assert_eq!((r.removed, r.holes_filled, r.turned), (0, 0, 0));
        assert_eq!(r.mesh.triangle_count(), 12);
    }

    #[test]
    fn an_open_hole_is_filled() {
        let mut m = cube();
        m.indices.truncate(30);
        let r = run(&m);
        assert_eq!(r.before.open_edges, 4);
        assert!(r.complete(), "{:?}", r.after);
        assert_eq!(r.holes_filled, 1);
        assert_eq!(r.mesh.triangle_count(), 12);
        assert!((volume(&r) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn two_holes_and_a_flipped_face() {
        let mut m = cube();
        m.indices.swap(13, 14);
        m.indices.drain(30..36); // left
        m.indices.drain(0..3); // half the bottom
        let r = run(&m);
        assert!(r.complete(), "{:?}", r.after);
        assert_eq!(r.turned, 1);
        assert!((volume(&r) - 1.0).abs() < 1e-6, "{}", volume(&r));
    }

    #[test]
    fn a_bent_hole_is_filled() {
        // Two sides of a cube missing: the rim folds through a right angle.
        let mut m = cube();
        m.indices.drain(30..36);
        m.indices.drain(6..12);
        let r = run(&m);
        assert!(r.complete(), "{:?}", r.after);
        assert_eq!(r.holes_filled, 1);
        assert!(volume(&r) > 0.3);
    }

    #[test]
    fn an_inverted_shell_is_turned_out() {
        let mut m = tetrahedron();
        invert(&mut m);
        let r = run(&m);
        assert!(r.before.inside_out);
        assert!(r.complete());
        assert_eq!(r.turned, 4);
        assert!((volume(&r) - 1.0 / 6.0).abs() < 1e-6);
    }

    #[test]
    fn one_inverted_piece_beside_a_good_one_is_turned() {
        let mut bad = tetrahedron();
        invert(&mut bad);
        let mut m = cube();
        add(&mut m, &bad, 1.0, [3.0, 0.0, 0.0]);
        let r = run(&m);
        assert_eq!(r.turned, 4);
        assert!((volume(&r) - (1.0 + 1.0 / 6.0)).abs() < 1e-5);
    }

    #[test]
    fn a_hollow_keeps_facing_inwards() {
        let mut inner = cube();
        invert(&mut inner);
        let mut m = cube();
        add(&mut m, &inner, 0.5, [0.25; 3]);
        let r = run(&m);
        assert!(r.complete());
        assert_eq!(r.turned, 0);
        assert!((volume(&r) - 0.875).abs() < 1e-6);
    }

    #[test]
    fn duplicate_and_degenerate_triangles_go() {
        let mut m = cube();
        m.indices.extend_from_slice(&[0, 2, 1]); // same again
        m.indices.extend_from_slice(&[4, 6, 5]); // same, wound backwards
        m.indices.extend_from_slice(&[0, 0, 1]); // two corners
        let r = run(&m);
        assert_eq!(r.removed, 3);
        assert!(r.complete(), "{:?}", r.after);
        assert_eq!(r.mesh.triangle_count(), 12);
    }

    #[test]
    fn a_sliver_on_an_edge_goes_without_leaving_a_crack() {
        // A corner halfway along edge 0-1: the front splits there, a flat
        // triangle stitches it to the undivided bottom.
        let mut m = cube();
        m.positions.push([0.5, 0.0, 0.0]); // 8
        m.indices.drain(12..15); // front 0 1 5
        m.indices.extend_from_slice(&[0, 8, 5, 8, 1, 5, 0, 1, 8]);
        let before = run(&m);
        assert_eq!(before.removed, 1);
        assert!(before.complete(), "{:?}", before.after);
        assert!((volume(&before) - 1.0).abs() < 1e-6);
        assert!(!before.mesh.indices.chunks_exact(3).any(|t| flat_triangle(&before.mesh.positions, [t[0], t[1], t[2]])));
    }

    #[test]
    fn a_non_manifold_edge_is_reported_not_hidden() {
        // A fin standing on one edge of the cube.
        let mut m = cube();
        m.positions.push([0.5, -1.0, -1.0]);
        m.indices.extend_from_slice(&[0, 1, 8]);
        let r = run(&m);
        assert!(!r.complete());
        assert!(r.after.non_manifold_edges > 0, "{:?}", r.after);
    }

    #[test]
    fn a_flat_sheet_is_not_passed_off_as_solid() {
        let m = Mesh::new(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]], vec![0, 1, 2, 0, 2, 3]);
        let r = run(&m);
        assert!(!r.complete());
        assert_eq!(r.holes_filled, 0);
        assert_eq!(r.after.open_edges, 4);
    }

    #[test]
    fn the_damaged_demo_vase_is_fully_repaired() {
        let m = crate::demo::damaged(&crate::demo::vase());
        let r = run(&m);
        assert!(r.before.open_edges > 0 && r.before.flipped_faces == 2);
        assert!(r.complete(), "{:?}", (r.after.open_edges, r.after.non_manifold_edges, r.after.flipped_faces));
    }

    /// A ring of `n` sides, outer radius 2, inner 1, `h` tall. The bore's
    /// corners are turned by `twist`.
    fn washer(n: u32, h: f32) -> Mesh {
        let mut positions = Vec::new();
        for (r, z) in [(2.0f32, 0.0), (2.0, h), (1.0, 0.0), (1.0, h)] {
            for i in 0..n {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                positions.push([r * a.cos(), r * a.sin(), z]);
            }
        }
        let mut indices = Vec::new();
        // Each band runs from one circle to another: outer wall, top, bore, bottom.
        for (from, to) in [(0, 1), (1, 3), (3, 2), (2, 0)] {
            for i in 0..n {
                let j = (i + 1) % n;
                let (a, b, c, d) = (from * n + i, from * n + j, to * n + j, to * n + i);
                indices.extend_from_slice(&[a, b, c, a, c, d]);
            }
        }
        Mesh::new(positions, indices)
    }

    /// Without the listed bands (0 outer wall, 1 top, 2 bore, 3 bottom).
    fn without(mesh: &Mesh, n: u32, bands: &[usize]) -> Mesh {
        let mut m = mesh.clone();
        m.indices = mesh.indices.chunks(n as usize * 6).enumerate().filter(|(i, _)| !bands.contains(i)).flat_map(|(_, c)| c.to_vec()).collect();
        m
    }

    /// Triangles straight above or below (x, y).
    fn covering(mesh: &Mesh, x: f32, y: f32) -> usize {
        mesh.indices
            .chunks_exact(3)
            .filter(|t| {
                let p = [t[0], t[1], t[2]].map(|i| mesh.positions[i as usize]);
                math::ray_triangle([x, y, -10.0], [0.0, 0.0, 1.0], p[0], p[1], p[2]).is_some()
            })
            .count()
    }

    #[test]
    fn a_missing_face_with_a_hole_in_it_keeps_the_hole() {
        for n in [4, 7, 64, 2000] {
            let sound = washer(n, 1.0);
            let volume_sound = stats(&sound).volume;
            assert!(volume_sound > 0.0 && run(&sound).complete());
            for bands in [&[1][..], &[3], &[1, 3]] {
                let r = run(&without(&sound, n, bands));
                assert!(r.complete(), "{n} {bands:?} {:?}", (r.after.open_edges, r.after.non_manifold_edges, r.after.flipped_faces));
                assert_eq!(r.holes_filled, bands.len() * 2);
                assert_eq!(covering(&r.mesh, 0.03, 0.07), 0, "{n} {bands:?}: a lid over the bore");
                assert!((volume(&r) - volume_sound).abs() < volume_sound * 1e-4, "{n} {bands:?} {}", volume(&r));
            }
        }
    }

    #[test]
    fn several_holes_in_one_missing_face() {
        // Two bores side by side in a box with no top.
        let mut outer = cube();
        for p in &mut outer.positions {
            *p = [p[0] * 10.0 - 5.0, p[1] * 6.0 - 3.0, p[2]];
        }
        outer.indices.drain(6..12);
        let mut m = outer;
        for x in [-2.5f32, 2.5] {
            let bore = without(&washer(16, 1.0), 16, &[0, 1, 3]);
            add(&mut m, &bore, 1.0, [x, 0.0, 0.0]);
        }
        m.indices.drain(0..6); // the bottom too
        let r = run(&m);
        assert!(r.complete(), "{:?}", (r.after.open_edges, r.after.non_manifold_edges, r.after.flipped_faces));
        assert_eq!(covering(&r.mesh, -2.47, 0.07), 0);
        assert_eq!(covering(&r.mesh, 2.53, 0.07), 0);
        assert_eq!(covering(&r.mesh, 0.03, 0.07), 2);
    }

    #[test]
    fn a_dented_inner_rim_is_left_open_and_said() {
        // Top missing, and the bore's upper rim sits a little lower.
        let mut m = without(&washer(64, 1.0), 64, &[1]);
        for p in &mut m.positions[192..256] {
            p[2] = 0.8;
        }
        let r = run(&m);
        assert!(!r.complete());
        assert_eq!(covering(&r.mesh, 0.03, 0.07), covering(&m, 0.03, 0.07));
    }

    #[test]
    fn a_tapered_tube_still_gets_both_ends() {
        let mut m = without(&washer(32, 3.0), 32, &[1, 2, 3]);
        for p in &mut m.positions[32..64] {
            *p = [p[0] * 0.5, p[1] * 0.5, p[2]];
        }
        let r = run(&m);
        assert!(r.complete(), "{:?}", r.after);
        assert_eq!(covering(&r.mesh, 0.03, 0.07), 2);
    }

    #[test]
    fn heavy_damage_leaves_no_flipped_faces() {
        let mut m = crate::demo::vase();
        m.parts = Vec::new();
        let mut x = 0x9E3779B97F4A7C15u64;
        m.indices = m
            .indices
            .chunks(3)
            .filter(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x % 100 >= 20
            })
            .flat_map(|c| c.to_vec())
            .collect();
        let r = run(&m);
        assert_eq!((r.before.flipped_faces, r.after.flipped_faces), (0, 0));
    }

    #[test]
    fn colours_stay_with_their_faces() {
        let mut m = cube();
        m.materials = vec![mesh::Material { color: [1.0, 0.0, 0.0, 1.0], texture: None }];
        m.indices.truncate(30);
        m.parts = vec![mesh::Part { first: 0, count: 30, material: Some(0) }];
        let r = run(&m);
        assert_eq!(r.mesh.parts, vec![mesh::Part { first: 0, count: 36, material: Some(0) }]);
    }

    #[test]
    fn nothing_left_is_not_a_success() {
        let r = run(&Mesh::new(vec![[0.0; 3]; 3], vec![0, 1, 2]));
        assert!(!r.complete());
    }

    /// `cargo test --release -- --ignored large_repair --nocapture`
    #[test]
    #[ignore]
    fn large_repair_time() {
        let (nu, nv) = (1000u32, 1000u32);
        let mut positions = Vec::new();
        for i in 0..nu {
            for j in 0..nv {
                let u = i as f32 / nu as f32 * std::f32::consts::TAU;
                let v = j as f32 / nv as f32 * std::f32::consts::TAU;
                let r = 40.0 + 15.0 * v.cos();
                positions.push([r * u.cos(), r * u.sin(), 15.0 * v.sin()]);
            }
        }
        let mut indices = Vec::new();
        for i in 0..nu {
            for j in 0..nv {
                let id = |a: u32, b: u32| (a % nu) * nv + b % nv;
                // Every 97th cell is a hole.
                if (i * nv + j) % 97 == 0 {
                    continue;
                }
                indices.extend_from_slice(&[id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
            }
        }
        let m = Mesh::new(positions, indices);
        let started = std::time::Instant::now();
        let r = run(&m);
        println!("{} triangles, {} holes filled in {:.2} s", m.triangle_count(), r.holes_filled, started.elapsed().as_secs_f64());
        assert!(r.complete(), "{:?}", (r.after.open_edges, r.after.non_manifold_edges));
    }
}
