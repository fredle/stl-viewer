//! The in-memory model every format loads into, and the print-minded maths
//! on it: bounding box, volume, surface area and the check for holes and
//! flipped faces. No egui and no GL here, so a File Explorer thumbnail DLL
//! can reuse it.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};

use crate::math::{self, Vec3};

/// A decoded texture, RGBA8, rows top to bottom.
#[derive(Clone, Debug)]
pub struct Texture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// What a part of the model looks like. Colours are sRGB, 0 to 1.
#[derive(Clone, Debug)]
pub struct Material {
    pub color: [f32; 4],
    pub texture: Option<usize>,
}

/// A run of triangles drawn with one material: `indices[first..first + count]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub first: u32,
    pub count: u32,
    pub material: Option<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub positions: Vec<Vec3>,
    /// Three per triangle, counter-clockwise seen from outside.
    pub indices: Vec<u32>,
    /// Per-vertex colour (PLY vertex colours), sRGB.
    pub colors: Option<Vec<[u8; 4]>>,
    /// Per-vertex texture coordinates (glTF, OBJ), origin top left.
    pub uvs: Option<Vec<[f32; 2]>>,
    /// Empty means one part covering everything with no material.
    pub parts: Vec<Part>,
    pub materials: Vec<Material>,
    pub textures: Vec<Texture>,
    /// Millimetres per file unit.
    pub unit_mm: f32,
    /// The file's convention has Y pointing up (OBJ, glTF); otherwise Z.
    pub y_up: bool,
}

impl Mesh {
    pub fn new(positions: Vec<Vec3>, indices: Vec<u32>) -> Self {
        Self {
            positions,
            indices,
            unit_mm: 1.0,
            ..Default::default()
        }
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// The parts to draw; one covering everything when the file had none.
    pub fn draw_parts(&self) -> Vec<Part> {
        if self.parts.is_empty() {
            vec![Part { first: 0, count: self.indices.len() as u32, material: None }]
        } else {
            self.parts.clone()
        }
    }

    /// Whether the file brought its own colours or textures.
    pub fn has_own_colors(&self) -> bool {
        self.colors.is_some() || self.parts.iter().any(|p| p.material.is_some())
    }

    /// Drops triangles that point at missing vertices, so a damaged file
    /// can never index out of bounds later.
    pub fn sanitize(&mut self) {
        let n = self.positions.len() as u32;
        if self.indices.iter().all(|&i| i < n) && self.indices.len() % 3 == 0 {
            return;
        }
        // Rebuild with parts kept consistent.
        let parts = self.draw_parts();
        let mut indices = Vec::with_capacity(self.indices.len());
        let mut new_parts = Vec::with_capacity(parts.len());
        for part in parts {
            let first = indices.len() as u32;
            let end = ((part.first + part.count) as usize).min(self.indices.len());
            for tri in self.indices[part.first as usize..end].chunks_exact(3) {
                if tri.iter().all(|&i| i < n) {
                    indices.extend_from_slice(tri);
                }
            }
            new_parts.push(Part { first, count: indices.len() as u32 - first, material: part.material });
        }
        self.indices = indices;
        self.parts = if self.parts.is_empty() { Vec::new() } else { new_parts };
    }

    pub fn triangle(&self, t: usize) -> [Vec3; 3] {
        let i = &self.indices[t * 3..t * 3 + 3];
        [
            self.positions[i[0] as usize],
            self.positions[i[1] as usize],
            self.positions[i[2] as usize],
        ]
    }
}

// ------------------------------------------------------------ building

/// A fast hash for vertex keys (FxHash's mixing step); std's SipHash is
/// several times slower for millions of small keys.
#[derive(Default)]
pub struct FastHasher(u64);

impl Hasher for FastHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(b as u64);
        }
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn write_u32(&mut self, i: u32) {
        self.write_u64(i as u64);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

pub type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;

/// A position as an exact hash key (with -0 and 0 the same).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PosKey(u64, u32);

impl PosKey {
    pub fn new(p: Vec3) -> Self {
        let bits = |f: f32| if f == 0.0 { 0 } else { f.to_bits() };
        PosKey(((bits(p[0]) as u64) << 32) | bits(p[1]) as u64, bits(p[2]))
    }
}

impl Hash for PosKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(self.0);
        state.write_u32(self.1);
    }
}

/// Joins identical corner positions into shared vertices: three corners per
/// triangle in, an indexed mesh out. `progress` gets 0 to 1.
pub fn weld(corners: &[Vec3], progress: &dyn Fn(f32)) -> (Vec<Vec3>, Vec<u32>) {
    let mut map: FastMap<PosKey, u32> = FastMap::with_capacity_and_hasher(corners.len() / 4, Default::default());
    let mut positions = Vec::with_capacity(corners.len() / 4);
    let mut indices = Vec::with_capacity(corners.len());
    for (i, &p) in corners.iter().enumerate() {
        let next = positions.len() as u32;
        let id = *map.entry(PosKey::new(p)).or_insert_with(|| {
            positions.push(p);
            next
        });
        indices.push(id);
        if i % (1 << 18) == 0 {
            progress(i as f32 / corners.len().max(1) as f32);
        }
    }
    (positions, indices)
}

/// One id per distinct position (vertices at the same place share it), and
/// for each id the first vertex there.
pub fn position_ids(positions: &[Vec3]) -> (Vec<u32>, Vec<u32>) {
    let mut map: FastMap<PosKey, u32> = FastMap::with_capacity_and_hasher(positions.len(), Default::default());
    let mut rep: Vec<u32> = Vec::new();
    let canon = positions
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let next = rep.len() as u32;
            *map.entry(PosKey::new(p)).or_insert_with(|| {
                rep.push(i as u32);
                next
            })
        })
        .collect();
    (canon, rep)
}

/// Vertices ready for smooth shading: corners are shared where the surface
/// is smooth and split where it folds more than the crease angle, so curved
/// parts look round and machined edges stay sharp.
#[derive(Clone, Debug, Default)]
pub struct Shading {
    /// For each shading vertex, the mesh vertex it copies.
    pub source: Vec<u32>,
    pub normals: Vec<Vec3>,
    /// Same triangles in the same order as `Mesh::indices`.
    pub indices: Vec<u32>,
}

pub fn shading(mesh: &Mesh, crease_degrees: f32) -> Shading {
    let tris = mesh.triangle_count();
    let cos_crease = crease_degrees.to_radians().cos();
    let face: Vec<Vec3> = (0..tris)
        .map(|t| {
            let [a, b, c] = mesh.triangle(t);
            math::cross(math::sub(b, a), math::sub(c, a))
        })
        .collect();
    let unit: Vec<Vec3> = face.iter().map(|&n| math::normalize(n)).collect();
    let (canon, rep) = position_ids(&mesh.positions);
    // Triangles around each position (compressed rows).
    let mut start = vec![0u32; rep.len() + 1];
    for &i in &mesh.indices {
        start[canon[i as usize] as usize + 1] += 1;
    }
    for k in 0..rep.len() {
        start[k + 1] += start[k];
    }
    let mut fill = start.clone();
    let mut around = vec![0u32; mesh.indices.len()];
    for (c, &i) in mesh.indices.iter().enumerate() {
        let p = canon[i as usize] as usize;
        around[fill[p] as usize] = (c / 3) as u32;
        fill[p] += 1;
    }
    drop(fill);

    let mut out = Shading { source: Vec::new(), normals: Vec::new(), indices: vec![0; mesh.indices.len()] };
    // Per mesh vertex, the shading vertices made from it so far.
    let mut made: FastMap<(u32, u64), u32> = FastMap::default();
    for (c, &i) in mesh.indices.iter().enumerate() {
        let t = c / 3;
        let p = canon[i as usize] as usize;
        let mut n = [0.0f32; 3];
        for &f in &around[start[p] as usize..start[p + 1] as usize] {
            if math::dot(unit[f as usize], unit[t]) >= cos_crease {
                n = math::add(n, face[f as usize]);
            }
        }
        let n = math::normalize(n);
        // Quantised so corners with the same normal share a vertex.
        let q = |v: f32| ((v * 4096.0).round() as i32 as u32 & 0x1FFFFF) as u64;
        let key = (i, (q(n[0]) << 42) | (q(n[1]) << 21) | q(n[2]));
        let next = out.source.len() as u32;
        let id = *made.entry(key).or_insert_with(|| {
            out.source.push(i);
            out.normals.push(n);
            next
        });
        out.indices[c] = id;
    }
    out
}

/// Sorts triangles into one part per material, keeping file order inside
/// each. `tri_material[t]` is `u32::MAX` for triangles with none.
pub fn group_by_material(indices: &[u32], tri_material: &[u32]) -> (Vec<u32>, Vec<Part>) {
    // Materials in order of first use.
    let mut rank: FastMap<u32, u32> = FastMap::default();
    for &m in tri_material {
        let next = rank.len() as u32;
        rank.entry(m).or_insert(next);
    }
    let mut tris: Vec<u32> = (0..tri_material.len() as u32).collect();
    tris.sort_by_key(|&t| rank[&tri_material[t as usize]]);
    let mut out = Vec::with_capacity(indices.len());
    let mut parts: Vec<Part> = Vec::new();
    for &t in &tris {
        let m = tri_material[t as usize];
        let material = (m != u32::MAX).then_some(m as usize);
        match parts.last_mut() {
            Some(last) if last.material == material => last.count += 3,
            _ => parts.push(Part { first: out.len() as u32, count: 3, material }),
        }
        out.extend_from_slice(&indices[t as usize * 3..t as usize * 3 + 3]);
    }
    (out, parts)
}

// ------------------------------------------------------------ orientation

/// A rotation, row-major: `world = m * model`. The viewer's world is Z-up.
pub type Mat3 = [[f32; 3]; 3];

pub const IDENTITY3: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

/// The rotation that stands a model upright in the Z-up world.
pub fn default_orientation(y_up: bool) -> Mat3 {
    if y_up { rotation90(Axis::X) } else { IDENTITY3 }
}

/// A quarter turn, anticlockwise looking down the axis.
pub fn rotation90(axis: Axis) -> Mat3 {
    match axis {
        Axis::X => [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
        Axis::Y => [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
        Axis::Z => [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
    }
}

pub fn mat3_mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut out = [[0.0f32; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = (0..3).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    out
}

pub fn mat3_apply(m: &Mat3, v: Vec3) -> Vec3 {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// The inverse of a rotation is its transpose.
pub fn mat3_transpose(m: &Mat3) -> Mat3 {
    let mut out = [[0.0f32; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = m[c][r];
        }
    }
    out
}

/// The rotation as a column-major 4x4 for OpenGL.
pub fn mat3_to_mat4(m: &Mat3) -> math::Mat4 {
    let mut cm = [[0.0f32; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            cm[c][r] = m[r][c];
        }
    }
    math::from_mat3(&cm)
}

// ------------------------------------------------------------ measuring

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    pub triangles: usize,
    pub vertices: usize,
    /// Bounding box in file units and file axes.
    pub min: Vec3,
    pub max: Vec3,
    /// Enclosed volume in cubic file units (meaningful when closed).
    pub volume: f64,
    /// Surface area in square file units.
    pub area: f64,
}

impl Stats {
    /// Bounding box size along the world axes after `orientation`.
    pub fn size_oriented(&self, orientation: &Mat3) -> Vec3 {
        let d = math::sub(self.max, self.min);
        let r = mat3_apply(orientation, d);
        [r[0].abs(), r[1].abs(), r[2].abs()]
    }

    pub fn centre(&self) -> Vec3 {
        math::scale(math::add(self.min, self.max), 0.5)
    }

    pub fn radius(&self) -> f32 {
        (math::length(math::sub(self.max, self.min)) * 0.5).max(1e-6)
    }
}

pub fn stats(mesh: &Mesh) -> Stats {
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    let mut used = false;
    for tri in mesh.indices.chunks_exact(3) {
        for &i in tri {
            let p = mesh.positions[i as usize];
            for k in 0..3 {
                min[k] = min[k].min(p[k]);
                max[k] = max[k].max(p[k]);
            }
            used = true;
        }
    }
    if !used {
        min = [0.0; 3];
        max = [0.0; 3];
    }
    let (mut volume, mut area) = (0.0f64, 0.0f64);
    // Relative to the box centre, for precision far from the origin.
    let c = math::scale(math::add(min, max), 0.5);
    for t in 0..mesh.triangle_count() {
        let [a, b, cc] = mesh.triangle(t);
        let (a, b, cc) = (math::sub(a, c), math::sub(b, c), math::sub(cc, c));
        let n = math::cross(math::sub(b, a), math::sub(cc, a));
        area += math::length(n) as f64 * 0.5;
        volume += math::dot(a, math::cross(b, cc)) as f64 / 6.0;
    }
    Stats {
        triangles: mesh.triangle_count(),
        vertices: mesh.positions.len(),
        min,
        max,
        volume,
        area,
    }
}

/// The result of the print check.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Check {
    /// Edges used by only one triangle: the rims of holes.
    pub open_edges: usize,
    /// Edges shared by more than two triangles.
    pub non_manifold_edges: usize,
    /// Triangles facing the other way from their neighbours.
    pub flipped_faces: usize,
    /// A closed model whose faces all point inwards.
    pub inside_out: bool,
    /// Separate pieces.
    pub shells: usize,
    /// Open and non-manifold edges to highlight, as vertex index pairs.
    pub open_lines: Vec<[u32; 2]>,
    /// Edges between triangles that disagree on which way is out.
    pub flip_lines: Vec<[u32; 2]>,
}

impl Check {
    pub fn is_clean(&self) -> bool {
        self.open_edges == 0 && self.non_manifold_edges == 0 && self.flipped_faces == 0 && !self.inside_out
    }
}

/// Union-find where each element also knows whether it is flipped relative
/// to its root.
struct ParityUnion {
    parent: Vec<u32>,
    parity: Vec<u8>,
    size: Vec<u32>,
}

impl ParityUnion {
    fn new(n: usize) -> Self {
        Self { parent: (0..n as u32).collect(), parity: vec![0; n], size: vec![1; n] }
    }

    fn find(&mut self, x: u32) -> (u32, u8) {
        let (mut root, mut p) = (x, 0u8);
        while self.parent[root as usize] != root {
            p ^= self.parity[root as usize];
            root = self.parent[root as usize];
        }
        let (mut cur, mut cp) = (x, p);
        while self.parent[cur as usize] != cur {
            let next = self.parent[cur as usize];
            let np = cp ^ self.parity[cur as usize];
            self.parent[cur as usize] = root;
            self.parity[cur as usize] = cp;
            cur = next;
            cp = np;
        }
        (root, p)
    }

    /// Joins `a` and `b`, recording that they differ by `rel` (1 = flipped).
    fn union(&mut self, a: u32, b: u32, rel: u8) {
        let (ra, pa) = self.find(a);
        let (rb, pb) = self.find(b);
        if ra == rb {
            return;
        }
        let (big, small) = if self.size[ra as usize] >= self.size[rb as usize] { (ra, rb) } else { (rb, ra) };
        self.parent[small as usize] = big;
        self.parity[small as usize] = pa ^ pb ^ rel;
        self.size[big as usize] += self.size[small as usize];
    }
}

/// Finds holes, non-manifold edges and flipped faces. Vertices at the same
/// position count as one, whatever the file's indexing.
pub fn check(mesh: &Mesh, volume: f64) -> Check {
    // Position-only identity for each vertex, and one representative each.
    let (canon, rep) = position_ids(&mesh.positions);

    let tris = mesh.triangle_count();
    // (edge key, triangle << 1 | direction)
    let mut edges: Vec<(u64, u32)> = Vec::with_capacity(tris * 3);
    for t in 0..tris {
        let i = &mesh.indices[t * 3..t * 3 + 3];
        let v = [canon[i[0] as usize], canon[i[1] as usize], canon[i[2] as usize]];
        for k in 0..3 {
            let (a, b) = (v[k], v[(k + 1) % 3]);
            if a == b {
                continue;
            }
            let (lo, hi, dir) = if a < b { (a, b, 0) } else { (b, a, 1) };
            edges.push((((lo as u64) << 32) | hi as u64, ((t as u32) << 1) | dir));
        }
    }
    edges.sort_unstable();

    let mut out = Check::default();
    let mut uf = ParityUnion::new(tris);
    let line = |key: u64| [rep[(key >> 32) as usize], rep[(key & 0xFFFF_FFFF) as usize]];
    let mut i = 0;
    while i < edges.len() {
        let key = edges[i].0;
        let mut j = i + 1;
        while j < edges.len() && edges[j].0 == key {
            j += 1;
        }
        match j - i {
            1 => {
                out.open_edges += 1;
                out.open_lines.push(line(key));
            }
            2 => {
                let (a, b) = (edges[i].1, edges[i + 1].1);
                // Neighbours that agree walk a shared edge in opposite directions.
                let same_dir = (a & 1) == (b & 1);
                uf.union(a >> 1, b >> 1, same_dir as u8);
                if same_dir {
                    out.flip_lines.push(line(key));
                }
            }
            _ => {
                out.non_manifold_edges += 1;
                out.open_lines.push(line(key));
            }
        }
        i = j;
    }
    drop(edges);

    // Per piece, the smaller orientation group counts as flipped.
    let mut groups: FastMap<u32, [usize; 2]> = FastMap::default();
    for t in 0..tris as u32 {
        let (root, p) = uf.find(t);
        groups.entry(root).or_insert([0, 0])[p as usize] += 1;
    }
    out.shells = groups.len();
    out.flipped_faces = groups.values().map(|g| g[0].min(g[1])).sum();
    out.inside_out = out.open_edges == 0 && out.non_manifold_edges == 0 && tris > 0 && volume < 0.0;
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A unit cube from (0,0,0) to (1,1,1), outward-facing, 12 triangles.
    pub fn cube() -> Mesh {
        let positions = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
            [0.0, 1.0, 1.0],
        ];
        let indices = vec![
            0, 2, 1, 0, 3, 2, // bottom
            4, 5, 6, 4, 6, 7, // top
            0, 1, 5, 0, 5, 4, // front
            2, 3, 7, 2, 7, 6, // back
            1, 2, 6, 1, 6, 5, // right
            3, 0, 4, 3, 4, 7, // left
        ];
        Mesh::new(positions, indices)
    }

    /// A tetrahedron with legs of 1 along each axis: volume 1/6.
    pub fn tetrahedron() -> Mesh {
        let positions = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let indices = vec![0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3];
        Mesh::new(positions, indices)
    }

    #[test]
    fn cube_volume_area_and_box() {
        let s = stats(&cube());
        assert!((s.volume - 1.0).abs() < 1e-6, "{}", s.volume);
        assert!((s.area - 6.0).abs() < 1e-6);
        assert_eq!(s.min, [0.0; 3]);
        assert_eq!(s.max, [1.0; 3]);
        assert_eq!(s.triangles, 12);
    }

    #[test]
    fn tetrahedron_volume_and_area() {
        let s = stats(&tetrahedron());
        assert!((s.volume - 1.0 / 6.0).abs() < 1e-6, "{}", s.volume);
        let expected = 1.5 + 3f64.sqrt() / 2.0;
        assert!((s.area - expected).abs() < 1e-5);
    }

    #[test]
    fn closed_cube_passes_the_check() {
        let mesh = cube();
        let c = check(&mesh, stats(&mesh).volume);
        assert!(c.is_clean(), "{c:?}");
        assert_eq!(c.shells, 1);
    }

    #[test]
    fn missing_face_shows_as_open_edges() {
        let mut mesh = cube();
        mesh.indices.truncate(30); // drop the left face
        let c = check(&mesh, stats(&mesh).volume);
        assert_eq!(c.open_edges, 4);
        assert_eq!(c.open_lines.len(), 4);
        assert_eq!(c.flipped_faces, 0);
    }

    #[test]
    fn one_flipped_triangle_is_found() {
        let mut mesh = cube();
        mesh.indices.swap(13, 14);
        let c = check(&mesh, stats(&mesh).volume);
        assert_eq!(c.flipped_faces, 1, "{c:?}");
        assert_eq!(c.open_edges, 0);
        assert_eq!(c.flip_lines.len(), 3);
    }

    #[test]
    fn inside_out_model_is_reported() {
        let mut mesh = tetrahedron();
        for tri in mesh.indices.chunks_exact_mut(3) {
            tri.swap(1, 2);
        }
        let s = stats(&mesh);
        assert!(s.volume < 0.0);
        let c = check(&mesh, s.volume);
        assert!(c.inside_out);
        assert_eq!(c.flipped_faces, 0);
    }

    #[test]
    fn unwelded_corners_still_count_as_closed() {
        // Every triangle with its own three vertices, as a raw STL is.
        let cube = cube();
        let mut positions = Vec::new();
        for &i in &cube.indices {
            positions.push(cube.positions[i as usize]);
        }
        let n = positions.len() as u32;
        let mesh = Mesh::new(positions, (0..n).collect());
        let c = check(&mesh, 1.0);
        assert!(c.is_clean(), "{c:?}");
    }

    #[test]
    fn weld_shares_identical_corners() {
        let corners = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
        let (positions, indices) = weld(&corners, &|_| {});
        assert_eq!(positions.len(), 4);
        assert_eq!(indices, vec![0, 1, 2, 0, 2, 3]);
    }

    #[test]
    fn shading_splits_sharp_edges_only() {
        let sharp = shading(&cube(), 40.0);
        assert_eq!(sharp.source.len(), 24);
        assert_eq!(sharp.indices.len(), 36);
        // Each face's corners point along that face's normal.
        assert_eq!(sharp.normals[sharp.indices[0] as usize], [0.0, 0.0, -1.0]);
        let soft = shading(&cube(), 100.0);
        assert_eq!(soft.source.len(), 8);
        let n = soft.normals[0];
        assert!((math::length(n) - 1.0).abs() < 1e-5 && n[0] < 0.0 && n[1] < 0.0 && n[2] < 0.0);
    }

    #[test]
    fn two_shells_are_counted() {
        let mut mesh = tetrahedron();
        let more = tetrahedron();
        let base = mesh.positions.len() as u32;
        mesh.positions.extend(more.positions.iter().map(|p| [p[0] + 5.0, p[1], p[2]]));
        mesh.indices.extend(more.indices.iter().map(|i| i + base));
        let c = check(&mesh, 1.0);
        assert_eq!(c.shells, 2);
        assert!(c.is_clean());
    }

    #[test]
    fn rotations_are_quarter_turns() {
        let r = rotation90(Axis::Z);
        assert_eq!(mat3_apply(&r, [1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]);
        let y_up = default_orientation(true);
        // A Y-up model's up becomes the world's Z.
        assert_eq!(mat3_apply(&y_up, [0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]);
        let four = (0..4).fold(IDENTITY3, |m, _| mat3_mul(&rotation90(Axis::X), &m));
        assert_eq!(four, IDENTITY3);
        let s = Stats { triangles: 0, vertices: 0, min: [0.0; 3], max: [1.0, 2.0, 3.0], volume: 0.0, area: 0.0 };
        assert_eq!(s.size_oriented(&y_up), [1.0, 3.0, 2.0]);
    }

    #[test]
    fn grouping_by_material_keeps_order_within_parts() {
        let indices = vec![0, 1, 2, 3, 4, 5, 6, 7, 8];
        let (out, parts) = group_by_material(&indices, &[1, u32::MAX, 1]);
        assert_eq!(out, vec![0, 1, 2, 6, 7, 8, 3, 4, 5]);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0], Part { first: 0, count: 6, material: Some(1) });
        assert_eq!(parts[1], Part { first: 6, count: 3, material: None });
    }

    #[test]
    fn sanitize_drops_bad_triangles() {
        let mut mesh = Mesh::new(vec![[0.0; 3]; 3], vec![0, 1, 2, 0, 1, 9]);
        mesh.sanitize();
        assert_eq!(mesh.indices, vec![0, 1, 2]);
    }
}
