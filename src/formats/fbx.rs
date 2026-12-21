//! Autodesk FBX, binary and ASCII, read-only, through ufbx (MIT or public
//! domain, a C library). Meshes with their node transforms and the basic
//! colour of each material; no animation, skinning, textures or lights.
//! ufbx does the parsing in C, so the file is capped and given a memory
//! limit before it is handed over.

use std::collections::HashMap;

use ufbx::{CoordinateAxes, CoordinateAxis, LoadOpts, Matrix, Mesh as FbxMesh};

use super::{LoadError, invalid};
use crate::math::{self, Mat4, Vec3};
use crate::mesh::{Material, Mesh, Part};

/// Largest file we hand to the parser.
pub const MAX_FILE_BYTES: usize = 1 << 30;
/// ufbx stops with an error past this much memory.
const MEMORY_LIMIT: usize = 3 << 30;
/// Most triangles we keep; more would not fit the GPU buffers comfortably.
const MAX_TRIANGLES: usize = 40_000_000;

pub fn parse(bytes: &[u8], progress: &dyn Fn(f32)) -> Result<Mesh, LoadError> {
    parse_limited(bytes, MAX_FILE_BYTES, progress)
}

fn parse_limited(bytes: &[u8], max_bytes: usize, progress: &dyn Fn(f32)) -> Result<Mesh, LoadError> {
    if bytes.len() > max_bytes {
        return Err(LoadError::TooBig);
    }
    let mut opts = LoadOpts::default();
    opts.ignore_animation = true;
    opts.load_external_files = false;
    opts.generate_missing_normals = false;
    opts.target_axes = CoordinateAxes {
        right: CoordinateAxis::PositiveX,
        up: CoordinateAxis::PositiveY,
        front: CoordinateAxis::PositiveZ,
    };
    opts.target_unit_meters = 1.0;
    opts.result_allocator.memory_limit = MEMORY_LIMIT;
    opts.temp_allocator.memory_limit = MEMORY_LIMIT;
    opts.file_format = ufbx::FileFormat::Fbx;
    let scene = ufbx::load_memory(bytes, opts).map_err(|e| match e.type_ {
        ufbx::ErrorType::MemoryLimit | ufbx::ErrorType::AllocationLimit | ufbx::ErrorType::OutOfMemory => LoadError::TooBig,
        ufbx::ErrorType::UnrecognizedFileFormat => invalid("it is not an FBX file"),
        ufbx::ErrorType::TruncatedFile => invalid("the file is cut short"),
        ufbx::ErrorType::UnsupportedVersion => invalid("this FBX version is not supported"),
        ufbx::ErrorType::EmptyFile => LoadError::Empty,
        _ => invalid("it could not be read as an FBX file"),
    })?;
    progress(0.5);

    let mut out = Mesh::default();
    // Scene material index -> our material index.
    let mut material_ids: HashMap<u32, usize> = HashMap::new();
    let mut total_tris = 0usize;
    let node_count = scene.nodes.len().max(1);
    for (n, node) in scene.nodes.iter().enumerate() {
        let Some(fbx) = node.mesh.as_ref() else { continue };
        if !node.visible {
            continue;
        }
        total_tris += fbx.num_triangles;
        if total_tris > MAX_TRIANGLES {
            return Err(LoadError::TooBig);
        }
        add_mesh(&mut out, fbx, &node.geometry_to_world, node.materials.as_ref(), &mut material_ids);
        progress(0.5 + 0.45 * (n + 1) as f32 / node_count as f32);
    }
    if out.indices.is_empty() {
        return Err(LoadError::Empty);
    }
    // One part per run; drop the list when it says nothing.
    if !(out.parts.iter().any(|p| p.material.is_some()) || out.parts.len() > 1) {
        out.parts.clear();
    }
    out.y_up = true;
    out.unit_mm = 1000.0;
    Ok(out)
}

fn to_mat4(m: &Matrix) -> Mat4 {
    [
        [m.m00 as f32, m.m10 as f32, m.m20 as f32, 0.0],
        [m.m01 as f32, m.m11 as f32, m.m21 as f32, 0.0],
        [m.m02 as f32, m.m12 as f32, m.m22 as f32, 0.0],
        [m.m03 as f32, m.m13 as f32, m.m23 as f32, 1.0],
    ]
}

fn mirrored(m: &Matrix) -> bool {
    let det = m.m00 * (m.m11 * m.m22 - m.m21 * m.m12) - m.m01 * (m.m10 * m.m22 - m.m20 * m.m12)
        + m.m02 * (m.m10 * m.m21 - m.m20 * m.m11);
    det < 0.0
}

fn srgb_byte(c: f64) -> f32 {
    (c as f32).clamp(0.0, 1.0)
}

fn material_of(mat: &ufbx::Material) -> Material {
    let (c, factor) = if mat.pbr.base_color.has_value {
        (&mat.pbr.base_color.value_vec4, 1.0)
    } else if mat.fbx.diffuse_color.has_value {
        let f = if mat.fbx.diffuse_factor.has_value { mat.fbx.diffuse_factor.value_vec4.x } else { 1.0 };
        (&mat.fbx.diffuse_color.value_vec4, f)
    } else {
        return Material { color: [0.8, 0.8, 0.8, 1.0], texture: None };
    };
    let f = if mat.pbr.base_color.has_value && mat.pbr.base_factor.has_value { mat.pbr.base_factor.value_vec4.x } else { factor };
    Material {
        color: [srgb_byte(c.x * f), srgb_byte(c.y * f), srgb_byte(c.z * f), 1.0],
        texture: None,
    }
}

fn add_mesh(
    out: &mut Mesh,
    fbx: &FbxMesh,
    to_world: &Matrix,
    node_materials: &[ufbx::Ref<ufbx::Material>],
    material_ids: &mut HashMap<u32, usize>,
) {
    let m = to_mat4(to_world);
    let flip = mirrored(to_world);
    let pos = &fbx.vertex_position;
    if !pos.exists {
        return;
    }
    let base = out.positions.len() as u32;
    // One output vertex per position; the world transform is applied once.
    let transformed: Vec<Vec3> = pos
        .values
        .iter()
        .map(|v| math::transform_point(&m, [v.x as f32, v.y as f32, v.z as f32]))
        .collect();
    out.positions.extend(transformed);

    // Materials of this mesh, per slot.
    let slot_materials: &[ufbx::Ref<ufbx::Material>] = if node_materials.is_empty() { fbx.materials.as_ref() } else { node_materials };
    let mut slot_ids: Vec<Option<usize>> = Vec::with_capacity(slot_materials.len());
    for mat in slot_materials {
        let key = mat.element.typed_id;
        let id = *material_ids.entry(key).or_insert_with(|| {
            out.materials.push(material_of(mat));
            out.materials.len() - 1
        });
        slot_ids.push(Some(id));
    }

    let mut buf = vec![0u32; fbx.max_face_triangles.max(1) * 3];
    // Triangles per material slot (None = no material), kept in slot order.
    let mut by_slot: Vec<(Option<usize>, Vec<u32>)> = slot_ids.iter().map(|&s| (s, Vec::new())).collect();
    by_slot.push((None, Vec::new()));
    let none_slot = by_slot.len() - 1;
    for (fi, face) in fbx.faces.iter().enumerate() {
        if face.num_indices < 3 {
            continue;
        }
        let tris = fbx.triangulate_face(&mut buf, *face) as usize;
        let slot = fbx.face_material.get(fi).map_or(none_slot, |&s| if (s as usize) < none_slot { s as usize } else { none_slot });
        let dst = &mut by_slot[slot].1;
        for t in buf[..tris * 3].chunks_exact(3) {
            let corners = if flip { [t[0], t[2], t[1]] } else { [t[0], t[1], t[2]] };
            for c in corners {
                let vi = pos.indices.get(c as usize).copied().unwrap_or(u32::MAX);
                dst.push(if (vi as usize) < pos.values.len() { base + vi } else { u32::MAX });
            }
        }
    }
    for (material, tris) in by_slot {
        if tris.is_empty() {
            continue;
        }
        let first = out.indices.len() as u32;
        for t in tris.chunks_exact(3) {
            // A corner that pointed outside the position list drops its triangle.
            if t.iter().all(|&i| i != u32::MAX) {
                out.indices.extend_from_slice(t);
            }
        }
        let count = out.indices.len() as u32 - first;
        if count > 0 {
            out.parts.push(Part { first, count, material });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh;

    const ASCII: &[u8] = include_bytes!("../../tests/fixtures/cube-ascii.fbx");
    const BINARY: &[u8] = include_bytes!("../../tests/fixtures/cube-binary.fbx");
    const EMPTY: &[u8] = include_bytes!("../../tests/fixtures/empty-scene.fbx");

    fn check_cube(m: &Mesh) {
        assert_eq!(m.triangle_count(), 12);
        assert!(m.y_up);
        assert_eq!(m.unit_mm, 1000.0);
        // A red material from the file.
        assert_eq!(m.materials.len(), 1);
        assert_eq!(m.materials[0].color, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(m.parts.len(), 1);
        assert_eq!(m.parts[0].material, Some(0));
        // The node moved the cube along X: 10 file units (centimetres) = 0.1 m.
        let min_x = m.positions.iter().map(|p| p[0]).fold(f32::MAX, f32::min);
        let max_x = m.positions.iter().map(|p| p[0]).fold(f32::MIN, f32::max);
        assert!((min_x - 0.1).abs() < 1e-4, "min x {min_x}");
        assert!((max_x - 0.11).abs() < 1e-4, "max x {max_x}");
        // Closed, outward-facing: positive volume of a 1 cm cube (1e-6 m3).
        assert!((mesh::stats(m).volume - 1.0e-6).abs() < 1.0e-9);
    }

    #[test]
    fn ascii_cube_loads_with_transform_and_material() {
        check_cube(&parse(ASCII, &|_| {}).unwrap());
    }

    #[test]
    fn binary_cube_loads_the_same() {
        check_cube(&parse(BINARY, &|_| {}).unwrap());
    }

    #[test]
    fn scene_without_meshes_is_empty() {
        assert_eq!(parse(EMPTY, &|_| {}).unwrap_err(), LoadError::Empty);
    }

    #[test]
    fn cut_short_binary_is_an_error_not_a_crash() {
        for cut in [10, 30, 100, BINARY.len() / 2, BINARY.len() - 200] {
            assert!(parse(&BINARY[..cut], &|_| {}).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(matches!(parse(b"this is not a model", &|_| {}), Err(LoadError::Invalid(_))));
        assert!(parse(&[], &|_| {}).is_err());
        let mut noisy = BINARY.to_vec();
        for (i, b) in noisy.iter_mut().enumerate().skip(30) {
            *b = (i as u8).wrapping_mul(37);
        }
        assert!(parse(&noisy, &|_| {}).is_err());
    }

    #[test]
    fn oversized_file_is_refused() {
        assert_eq!(parse_limited(ASCII, 100, &|_| {}).unwrap_err(), LoadError::TooBig);
    }

    #[test]
    fn extension_is_recognised() {
        use std::path::Path;
        assert_eq!(super::super::Format::from_path(Path::new("a/b.FBX")), Some(super::super::Format::Fbx));
    }
}
