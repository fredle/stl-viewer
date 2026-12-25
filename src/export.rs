//! Writes a model as binary STL, OBJ (with an MTL for colours), binary PLY
//! or 3MF. Coordinates are written in millimetres, turned the way the
//! model is shown, so the file opens upright in other tools too. No egui.

use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::formats::xml;
use crate::math::{self, Vec3};
use crate::mesh::{self, Mat3, Mesh};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Stl,
    ThreeMf,
    Obj,
    Ply,
}

pub const EXPORT_FORMATS: [ExportFormat; 4] = [ExportFormat::Stl, ExportFormat::ThreeMf, ExportFormat::Obj, ExportFormat::Ply];

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Stl => "stl",
            ExportFormat::ThreeMf => "3mf",
            ExportFormat::Obj => "obj",
            ExportFormat::Ply => "ply",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ExportFormat::Stl => "STL",
            ExportFormat::ThreeMf => "3MF",
            ExportFormat::Obj => "OBJ",
            ExportFormat::Ply => "PLY",
        }
    }
}

/// Positions in millimetres in the viewer's Z-up world.
fn world_positions(mesh: &Mesh, orientation: &Mat3) -> Vec<Vec3> {
    mesh.positions
        .iter()
        .map(|&p| math::scale(mesh::mat3_apply(orientation, p), mesh.unit_mm))
        .collect()
}

fn srgb_byte(c: f32) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Writes `mesh` to `path`. Returns every file written (OBJ adds an MTL).
pub fn export(mesh: &Mesh, orientation: &Mat3, format: ExportFormat, path: &Path) -> io::Result<Vec<PathBuf>> {
    let positions = world_positions(mesh, orientation);
    match format {
        ExportFormat::Stl => {
            let mut w = BufWriter::new(std::fs::File::create(path)?);
            write_stl(&mut w, &positions, &mesh.indices)?;
            w.flush()?;
            Ok(vec![path.to_owned()])
        }
        ExportFormat::Ply => {
            let mut w = BufWriter::new(std::fs::File::create(path)?);
            write_ply(&mut w, &positions, &mesh.indices, mesh.colors.as_deref())?;
            w.flush()?;
            Ok(vec![path.to_owned()])
        }
        ExportFormat::Obj => {
            // OBJ is read Y-up by most tools: undo the stand-up rotation.
            let to_y_up = mesh::mat3_transpose(&mesh::default_orientation(true));
            let positions: Vec<Vec3> = positions.iter().map(|&p| mesh::mat3_apply(&to_y_up, p)).collect();
            let with_mtl = mesh.has_own_colors() && !mesh.materials.is_empty();
            let mtl_path = path.with_extension("mtl");
            let mut w = BufWriter::new(std::fs::File::create(path)?);
            let mtl_name = with_mtl.then(|| mtl_path.file_name().unwrap_or_default().to_string_lossy().into_owned());
            write_obj(&mut w, &positions, mesh, mtl_name.as_deref())?;
            w.flush()?;
            let mut written = vec![path.to_owned()];
            if with_mtl {
                let mut m = BufWriter::new(std::fs::File::create(&mtl_path)?);
                writeln!(m, "newmtl default\nKd 0.8 0.8 0.8\n")?;
                for (i, mat) in mesh.materials.iter().enumerate() {
                    let c = mat.color;
                    writeln!(m, "newmtl material{i}\nKd {:.4} {:.4} {:.4}\nd {:.4}\n", c[0], c[1], c[2], c[3])?;
                }
                m.flush()?;
                written.push(mtl_path);
            }
            Ok(written)
        }
        ExportFormat::ThreeMf => {
            let file = std::fs::File::create(path)?;
            write_3mf(file, &positions, mesh)?;
            Ok(vec![path.to_owned()])
        }
    }
}

/// Whether two paths name the same file, however they are spelt.
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

pub fn write_stl(w: &mut impl Write, positions: &[Vec3], indices: &[u32]) -> io::Result<()> {
    let mut header = [b' '; 80];
    let text = b"Exported by 3D Viewer";
    header[..text.len()].copy_from_slice(text);
    w.write_all(&header)?;
    w.write_all(&((indices.len() / 3) as u32).to_le_bytes())?;
    for tri in indices.chunks_exact(3) {
        let [a, b, c] = [positions[tri[0] as usize], positions[tri[1] as usize], positions[tri[2] as usize]];
        let n = math::normalize(math::cross(math::sub(b, a), math::sub(c, a)));
        for v in [n, a, b, c] {
            for x in v {
                w.write_all(&x.to_le_bytes())?;
            }
        }
        w.write_all(&[0, 0])?;
    }
    Ok(())
}

pub fn write_ply(w: &mut impl Write, positions: &[Vec3], indices: &[u32], colors: Option<&[[u8; 4]]>) -> io::Result<()> {
    write!(w, "ply\nformat binary_little_endian 1.0\ncomment Exported by 3D Viewer, millimetres\nelement vertex {}\nproperty float x\nproperty float y\nproperty float z\n", positions.len())?;
    if colors.is_some() {
        write!(w, "property uchar red\nproperty uchar green\nproperty uchar blue\n")?;
    }
    write!(w, "element face {}\nproperty list uchar int vertex_indices\nend_header\n", indices.len() / 3)?;
    for (i, p) in positions.iter().enumerate() {
        for x in p {
            w.write_all(&x.to_le_bytes())?;
        }
        if let Some(c) = colors {
            w.write_all(&c[i][..3])?;
        }
    }
    for tri in indices.chunks_exact(3) {
        w.write_all(&[3])?;
        for i in tri {
            w.write_all(&(*i as i32).to_le_bytes())?;
        }
    }
    Ok(())
}

fn write_obj(w: &mut impl Write, positions: &[Vec3], mesh: &Mesh, mtl: Option<&str>) -> io::Result<()> {
    writeln!(w, "# Exported by 3D Viewer, millimetres")?;
    if let Some(mtl) = mtl {
        writeln!(w, "mtllib {mtl}")?;
    }
    for p in positions {
        writeln!(w, "v {} {} {}", p[0], p[1], p[2])?;
    }
    for part in mesh.draw_parts() {
        if mtl.is_some() {
            match part.material {
                Some(m) => writeln!(w, "usemtl material{m}")?,
                None => writeln!(w, "usemtl default")?,
            }
        }
        let range = part.first as usize..(part.first + part.count) as usize;
        for tri in mesh.indices[range].chunks_exact(3) {
            writeln!(w, "f {} {} {}", tri[0] + 1, tri[1] + 1, tri[2] + 1)?;
        }
    }
    Ok(())
}

fn write_3mf(file: impl Write + io::Seek, positions: &[Vec3], mesh: &Mesh) -> io::Result<()> {
    let mut z = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let err = |e: zip::result::ZipError| io::Error::other(e.to_string());
    z.start_file("[Content_Types].xml", opts).map_err(err)?;
    z.write_all(br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>"#)?;
    z.start_file("_rels/.rels", opts).map_err(err)?;
    z.write_all(br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#)?;
    z.start_file("3D/3dmodel.model", opts).map_err(err)?;
    let mut w = BufWriter::new(&mut z);
    let colored = !mesh.materials.is_empty() && mesh.parts.iter().any(|p| p.material.is_some());
    write!(w, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n<metadata name=\"Application\">{}</metadata>\n<resources>\n", xml::escape("3D Viewer"))?;
    if colored {
        writeln!(w, "<basematerials id=\"1\">")?;
        for (i, m) in mesh.materials.iter().enumerate() {
            let c = m.color;
            writeln!(
                w,
                "<base name=\"material{i}\" displaycolor=\"#{:02X}{:02X}{:02X}{:02X}\"/>",
                srgb_byte(c[0]),
                srgb_byte(c[1]),
                srgb_byte(c[2]),
                srgb_byte(c[3])
            )?;
        }
        writeln!(w, "</basematerials>")?;
    }
    writeln!(w, "<object id=\"2\" type=\"model\"><mesh><vertices>")?;
    for p in positions {
        writeln!(w, "<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", p[0], p[1], p[2])?;
    }
    writeln!(w, "</vertices><triangles>")?;
    for part in mesh.draw_parts() {
        let range = part.first as usize..(part.first + part.count) as usize;
        let colour = match (colored, part.material) {
            (true, Some(m)) => format!(" pid=\"1\" p1=\"{m}\""),
            _ => String::new(),
        };
        for tri in mesh.indices[range].chunks_exact(3) {
            writeln!(w, "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"{colour}/>", tri[0], tri[1], tri[2])?;
        }
    }
    writeln!(w, "</triangles></mesh></object>\n</resources>\n<build><item objectid=\"2\"/></build>\n</model>")?;
    w.flush()?;
    drop(w);
    z.finish().map_err(err)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::{self, Format};
    use crate::mesh::tests::cube;
    use crate::mesh::{IDENTITY3, Material, Part};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("stlv-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn coloured_cube() -> Mesh {
        let mut m = cube();
        m.materials = vec![Material { color: [1.0, 0.0, 0.0, 1.0], texture: None }];
        m.parts = vec![Part { first: 0, count: 18, material: Some(0) }, Part { first: 18, count: 18, material: None }];
        m
    }

    /// Every format reads back with the same volume, so geometry and
    /// winding survive the round trip.
    #[test]
    fn every_format_round_trips() {
        for f in EXPORT_FORMATS {
            let path = temp(&format!("cube.{}", f.extension()));
            export(&coloured_cube(), &IDENTITY3, f, &path).unwrap();
            let back = formats::load(&path, &|_| {}).unwrap();
            let fmt = Format::from_path(&path).unwrap();
            assert_eq!(back.triangle_count(), 12, "{fmt:?}");
            let s = mesh::stats(&back);
            assert!((s.volume - 1.0).abs() < 1e-5, "{fmt:?} {}", s.volume);
            // Re-opened with the format's own up axis, it stands as before.
            let size = s.size_oriented(&mesh::default_orientation(back.y_up));
            assert!((size[2] - 1.0).abs() < 1e-5);
            if matches!(f, ExportFormat::ThreeMf | ExportFormat::Obj) {
                assert!(!back.materials.is_empty(), "{fmt:?}");
                assert_eq!(back.materials[0].color[0], 1.0);
            }
        }
    }

    /// A repaired copy is a new file; what was opened stays byte for byte.
    #[test]
    fn a_repaired_copy_reopens_sound_and_leaves_the_original() {
        let mut broken = cube();
        broken.indices.truncate(30);
        let original = temp("broken.stl");
        export(&broken, &IDENTITY3, ExportFormat::Stl, &original).unwrap();
        let before = std::fs::read(&original).unwrap();
        let loaded = formats::load(&original, &|_| {}).unwrap();
        let fixed = crate::repair::repair(&loaded, &|_| {});
        assert!(fixed.complete());
        for f in [ExportFormat::Stl, ExportFormat::ThreeMf] {
            let path = temp(&format!("broken-repaired.{}", f.extension()));
            assert!(!same_file(&path, &original));
            export(&fixed.mesh, &IDENTITY3, f, &path).unwrap();
            let back = formats::load(&path, &|_| {}).unwrap();
            assert!(mesh::check(&back, mesh::stats(&back).volume).is_clean(), "{f:?}");
        }
        assert_eq!(std::fs::read(&original).unwrap(), before);
        let other_case = original.with_file_name("BROKEN.STL");
        assert!(same_file(&other_case, &original));
    }

    #[test]
    fn units_and_orientation_are_applied() {
        let mut m = cube();
        m.unit_mm = 10.0;
        let path = temp("scaled.stl");
        export(&m, &mesh::rotation90(mesh::Axis::X), ExportFormat::Stl, &path).unwrap();
        let back = formats::load(&path, &|_| {}).unwrap();
        let s = mesh::stats(&back);
        assert!((s.volume - 1000.0).abs() < 1e-2);
        assert!((s.min[1] + 10.0).abs() < 1e-4, "{s:?}");
    }
}
