//! Readers for every format the viewer opens, all in plain Rust. Each takes
//! the file's bytes and reports progress from 0 to 1. No egui here.

use std::fmt;
use std::path::Path;

use crate::mesh::Mesh;

pub mod fbx;
pub mod gltf;
pub mod obj;
pub mod off;
pub mod ply;
pub mod stl;
pub mod threemf;
pub mod xml;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Stl,
    Obj,
    ThreeMf,
    Ply,
    Glb,
    Gltf,
    Off,
    Fbx,
}

/// Extensions the viewer opens, lower case, without dots.
pub const EXTENSIONS: &[&str] = &["stl", "3mf", "obj", "ply", "glb", "gltf", "off", "fbx"];

impl Format {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "stl" => Format::Stl,
            "obj" => Format::Obj,
            "3mf" => Format::ThreeMf,
            "ply" => Format::Ply,
            "glb" => Format::Glb,
            "gltf" => Format::Gltf,
            "off" => Format::Off,
            "fbx" => Format::Fbx,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Stl => "STL",
            Format::Obj => "OBJ",
            Format::ThreeMf => "3MF",
            Format::Ply => "PLY",
            Format::Glb => "GLB",
            Format::Gltf => "glTF",
            Format::Off => "OFF",
            Format::Fbx => "FBX",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LoadError {
    /// The file could not be read at all.
    Io(String),
    /// Not one of the formats the viewer opens.
    Unsupported,
    /// The file is in the format but damaged or not as expected.
    Invalid(String),
    /// The file has no triangles to show.
    Empty,
    /// The file is too large to open safely.
    TooBig,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Io(e) => write!(f, "The file could not be read: {e}"),
            LoadError::Unsupported => write!(f, "This viewer opens STL, 3MF, OBJ, PLY, GLB, glTF, FBX and OFF files."),
            LoadError::Invalid(why) => write!(f, "The file looks damaged: {why}"),
            LoadError::Empty => write!(f, "The file has no surfaces to show."),
            LoadError::TooBig => write!(f, "The file is too large to open."),
        }
    }
}

pub fn invalid(why: impl Into<String>) -> LoadError {
    LoadError::Invalid(why.into())
}

/// Reads and parses a model file. `progress` gets 0 to 1.
pub fn load(path: &Path, progress: &dyn Fn(f32)) -> Result<Mesh, LoadError> {
    let format = Format::from_path(path).ok_or(LoadError::Unsupported)?;
    let bytes = std::fs::read(path).map_err(|e| LoadError::Io(e.to_string()))?;
    progress(0.05);
    let sub = |f: f32| progress(0.05 + f * 0.95);
    let mut mesh = parse(format, &bytes, path.parent(), &sub)?;
    mesh.sanitize();
    if mesh.indices.is_empty() {
        return Err(LoadError::Empty);
    }
    Ok(mesh)
}

/// Parses bytes already in memory. `dir` is where a file's companions
/// (OBJ materials and textures, glTF buffers) are looked for.
pub fn parse(format: Format, bytes: &[u8], dir: Option<&Path>, progress: &dyn Fn(f32)) -> Result<Mesh, LoadError> {
    match format {
        Format::Stl => stl::parse(bytes, progress),
        Format::Obj => obj::parse(bytes, dir, progress),
        Format::ThreeMf => threemf::parse(bytes, progress),
        Format::Ply => ply::parse(bytes, progress),
        Format::Glb | Format::Gltf => gltf::parse(bytes, dir, progress),
        Format::Off => off::parse(bytes, progress),
        Format::Fbx => fbx::parse(bytes, progress),
    }
}

/// Decodes a PNG or JPEG texture.
pub fn decode_texture(bytes: &[u8]) -> Option<crate::mesh::Texture> {
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    Some(crate::mesh::Texture { width: image.width(), height: image.height(), rgba: image.into_raw() })
}

/// A number from a text format, with a readable error.
pub fn parse_f32(s: &str) -> Result<f32, LoadError> {
    s.parse::<f32>().map_err(|_| invalid(format!("\"{}\" is not a number", s.chars().take(20).collect::<String>())))
}

/// Converts a linear colour channel to sRGB.
pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else if c >= 1.0 {
        1.0
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_come_from_extensions() {
        assert_eq!(Format::from_path(Path::new("a/b.STL")), Some(Format::Stl));
        assert_eq!(Format::from_path(Path::new("x.3mf")), Some(Format::ThreeMf));
        assert_eq!(Format::from_path(Path::new("x.gltf")), Some(Format::Gltf));
        assert_eq!(Format::from_path(Path::new("x.step")), None);
        assert_eq!(Format::from_path(Path::new("noext")), None);
    }

    #[test]
    fn missing_file_is_an_io_error() {
        let e = load(Path::new("Z:/nope/missing.stl"), &|_| {}).unwrap_err();
        assert!(matches!(e, LoadError::Io(_)));
    }

    #[test]
    fn srgb_conversion_endpoints() {
        assert_eq!(linear_to_srgb(0.0), 0.0);
        assert!((linear_to_srgb(1.0) - 1.0).abs() < 1e-5);
        assert!((linear_to_srgb(0.214) - 0.5).abs() < 0.01);
    }
}
