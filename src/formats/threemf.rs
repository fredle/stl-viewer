//! 3MF: a zip holding XML model parts. Reads meshes, components and build
//! items with their transforms, the model unit, and colours from base
//! materials and colour groups (one colour per triangle).

use std::collections::HashMap;
use std::io::{Cursor, Read};

use super::xml::{self, Kind, Scanner};
use super::{LoadError, invalid, parse_f32};
use crate::math::Vec3;
use crate::mesh::{self, Material, Mesh};

/// Millimetres per unit for a 3MF `unit` attribute.
pub fn unit_mm(unit: &str) -> f32 {
    match unit {
        "micron" => 0.001,
        "centimeter" => 10.0,
        "inch" => 25.4,
        "foot" => 304.8,
        "meter" => 1000.0,
        _ => 1.0,
    }
}

/// `#RRGGBB` or `#RRGGBBAA` as sRGB 0 to 1.
pub fn parse_color(s: &str) -> Option<[f32; 4]> {
    let h = s.trim().strip_prefix('#')?;
    let byte = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok().map(|v| v as f32 / 255.0);
    match h.len() {
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 1.0]),
        8 => Some([byte(0)?, byte(2)?, byte(4)?, byte(6)?]),
        _ => None,
    }
}

/// An affine transform as 3MF writes it: 12 numbers, row vectors,
/// `p' = p * M` with the last row the translation.
type Transform = [f32; 12];

const IDENTITY: Transform = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

fn parse_transform(s: Option<&str>) -> Result<Transform, LoadError> {
    let Some(s) = s else { return Ok(IDENTITY) };
    let mut t = [0.0f32; 12];
    let mut parts = s.split_ascii_whitespace();
    for v in &mut t {
        *v = parse_f32(parts.next().ok_or_else(|| invalid("a transform is cut short"))?)?;
    }
    Ok(t)
}

fn apply(t: &Transform, p: Vec3) -> Vec3 {
    [
        p[0] * t[0] + p[1] * t[3] + p[2] * t[6] + t[9],
        p[0] * t[1] + p[1] * t[4] + p[2] * t[7] + t[10],
        p[0] * t[2] + p[1] * t[5] + p[2] * t[8] + t[11],
    ]
}

/// `a` then `b`.
fn compose(a: &Transform, b: &Transform) -> Transform {
    let mut out = [0.0f32; 12];
    for r in 0..4 {
        for c in 0..3 {
            let mut v: f32 = (0..3).map(|k| a[r * 3 + k] * b[k * 3 + c]).sum();
            if r == 3 {
                v += b[9 + c];
            }
            out[r * 3 + c] = v;
        }
    }
    out
}

fn determinant(t: &Transform) -> f32 {
    t[0] * (t[4] * t[8] - t[5] * t[7]) - t[1] * (t[3] * t[8] - t[5] * t[6]) + t[2] * (t[3] * t[7] - t[4] * t[6])
}

#[derive(Default)]
struct Object {
    positions: Vec<Vec3>,
    indices: Vec<u32>,
    /// Colour per triangle, if any.
    colors: Vec<Option<[f32; 4]>>,
    components: Vec<(String, Transform)>,
}

#[derive(Default)]
struct ModelPart {
    unit: f32,
    objects: HashMap<String, Object>,
    build: Vec<(String, Transform, Option<String>)>,
}

/// Parses one `.model` XML part.
fn parse_model(text: &str, progress: &dyn Fn(f32)) -> Result<ModelPart, LoadError> {
    let mut scanner = Scanner::new(text);
    let mut attrs = Vec::new();
    let mut part = ModelPart { unit: 1.0, ..Default::default() };
    // Colour resources: id -> colours by index.
    let mut palettes: HashMap<String, Vec<[f32; 4]>> = HashMap::new();
    let mut palette: Option<(String, Vec<[f32; 4]>)> = None;
    let mut object: Option<(String, Object, Option<(String, usize)>)> = None;
    let mut in_build = false;
    let mut count = 0usize;
    while let Some((name, kind)) = scanner.next(&mut attrs) {
        count += 1;
        if count % (1 << 16) == 0 {
            progress(scanner.fraction());
        }
        match (name, kind) {
            ("vertex", Kind::Empty | Kind::Open) => {
                if let Some((_, obj, _)) = object.as_mut() {
                    let get = |k| parse_f32(xml::attr(&attrs, k).unwrap_or("0"));
                    obj.positions.push([get("x")?, get("y")?, get("z")?]);
                }
            }
            ("triangle", Kind::Empty | Kind::Open) => {
                if let Some((_, obj, default)) = object.as_mut() {
                    let get = |k| {
                        xml::attr(&attrs, k)
                            .and_then(|v| v.trim().parse::<u32>().ok())
                            .ok_or_else(|| invalid("a triangle has a missing corner"))
                    };
                    obj.indices.extend_from_slice(&[get("v1")?, get("v2")?, get("v3")?]);
                    let pid = xml::attr(&attrs, "pid").map(str::to_owned);
                    let index = xml::attr(&attrs, "p1").and_then(|v| v.trim().parse::<usize>().ok());
                    let color = match (pid, index, default.as_ref()) {
                        (Some(pid), Some(i), _) => palettes.get(&pid).and_then(|p| p.get(i)).copied(),
                        (Some(pid), None, Some((dpid, di))) if &pid == dpid => {
                            palettes.get(&pid).and_then(|p| p.get(*di)).copied()
                        }
                        (Some(pid), None, _) => palettes.get(&pid).and_then(|p| p.first()).copied(),
                        (None, _, Some((dpid, di))) => palettes.get(dpid).and_then(|p| p.get(*di)).copied(),
                        (None, _, None) => None,
                    };
                    obj.colors.push(color);
                }
            }
            ("model", Kind::Open) => {
                part.unit = unit_mm(xml::attr(&attrs, "unit").unwrap_or("millimeter"));
            }
            ("basematerials" | "colorgroup", Kind::Open) => {
                palette = Some((xml::attr(&attrs, "id").unwrap_or_default().to_owned(), Vec::new()));
            }
            ("basematerials" | "colorgroup", Kind::Close) => {
                if let Some((id, colors)) = palette.take() {
                    palettes.insert(id, colors);
                }
            }
            ("base", Kind::Empty | Kind::Open) => {
                if let Some((_, colors)) = palette.as_mut() {
                    colors.push(xml::attr(&attrs, "displaycolor").and_then(parse_color).unwrap_or([0.8, 0.8, 0.8, 1.0]));
                }
            }
            ("color", Kind::Empty | Kind::Open) => {
                if let Some((_, colors)) = palette.as_mut() {
                    colors.push(xml::attr(&attrs, "color").and_then(parse_color).unwrap_or([0.8, 0.8, 0.8, 1.0]));
                }
            }
            ("object", Kind::Open | Kind::Empty) => {
                let id = xml::attr(&attrs, "id").unwrap_or_default().to_owned();
                let default = xml::attr(&attrs, "pid").map(|pid| {
                    let index = xml::attr(&attrs, "pindex").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                    (pid.to_owned(), index)
                });
                if kind == Kind::Open {
                    object = Some((id, Object::default(), default));
                }
            }
            ("object", Kind::Close) => {
                if let Some((id, obj, _)) = object.take() {
                    part.objects.insert(id, obj);
                }
            }
            ("component", Kind::Empty | Kind::Open) => {
                if let Some((_, obj, _)) = object.as_mut() {
                    let target = xml::attr(&attrs, "objectid").unwrap_or_default();
                    let path = xml::attr(&attrs, "path").map(xml::unescape);
                    let key = qualified(path.as_deref(), target);
                    obj.components.push((key, parse_transform(xml::attr(&attrs, "transform"))?));
                }
            }
            ("build", Kind::Open) => in_build = true,
            ("build", Kind::Close) => in_build = false,
            ("item", Kind::Empty | Kind::Open) if in_build => {
                let target = xml::attr(&attrs, "objectid").unwrap_or_default().to_owned();
                let path = xml::attr(&attrs, "path").map(xml::unescape);
                part.build.push((target, parse_transform(xml::attr(&attrs, "transform"))?, path));
            }
            _ => {}
        }
    }
    Ok(part)
}

/// An object id, qualified by the part it lives in when it is elsewhere.
fn qualified(path: Option<&str>, id: &str) -> String {
    match path {
        Some(p) => format!("{}#{id}", p.trim_start_matches('/')),
        None => id.to_owned(),
    }
}

struct Builder {
    positions: Vec<Vec3>,
    indices: Vec<u32>,
    tri_material: Vec<u32>,
    materials: Vec<Material>,
    color_ids: HashMap<[u32; 4], u32>,
}

impl Builder {
    fn material_for(&mut self, color: Option<[f32; 4]>) -> u32 {
        let Some(c) = color else { return u32::MAX };
        let key = c.map(f32::to_bits);
        if let Some(&id) = self.color_ids.get(&key) {
            return id;
        }
        let id = self.materials.len() as u32;
        self.materials.push(Material { color: c, texture: None });
        self.color_ids.insert(key, id);
        id
    }
}

fn instantiate(
    objects: &HashMap<String, Object>,
    key: &str,
    transform: &Transform,
    out: &mut Builder,
    depth: usize,
) -> Result<(), LoadError> {
    if depth > 32 {
        return Err(invalid("its components refer to each other in a loop"));
    }
    let Some(obj) = objects.get(key) else {
        return Ok(());
    };
    let base = out.positions.len() as u32;
    let n = obj.positions.len() as u32;
    out.positions.extend(obj.positions.iter().map(|&p| apply(transform, p)));
    let flip = determinant(transform) < 0.0;
    for (t, tri) in obj.indices.chunks_exact(3).enumerate() {
        if tri.iter().any(|&i| i >= n) {
            return Err(invalid("a triangle points at a vertex that does not exist"));
        }
        if flip {
            out.indices.extend_from_slice(&[base + tri[0], base + tri[2], base + tri[1]]);
        } else {
            out.indices.extend_from_slice(&[base + tri[0], base + tri[1], base + tri[2]]);
        }
        let m = out.material_for(obj.colors.get(t).copied().flatten());
        out.tri_material.push(m);
    }
    // Components are relative to this object: their transform comes first.
    let prefix = key.rsplit_once('#').map(|(p, _)| p);
    for (child, t) in &obj.components {
        let child_key = if child.contains('#') || prefix.is_none() {
            child.clone()
        } else {
            format!("{}#{child}", prefix.unwrap_or_default())
        };
        instantiate(objects, &child_key, &compose(t, transform), out, depth + 1)?;
    }
    Ok(())
}

pub fn parse(bytes: &[u8], progress: &dyn Fn(f32)) -> Result<Mesh, LoadError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid("it is not a valid 3MF (zip) package"))?;
    let mut read = |name: &str| -> Option<String> {
        let mut f = zip.by_name(name).ok()?;
        let mut s = String::new();
        f.read_to_string(&mut s).ok()?;
        Some(s)
    };
    // The root model part, from the package relationships.
    let root = read("_rels/.rels")
        .and_then(|rels| {
            let mut sc = Scanner::new(&rels);
            let mut a = Vec::new();
            while let Some((name, _)) = sc.next(&mut a) {
                if name == "Relationship" && xml::attr(&a, "Type").is_some_and(|t| t.ends_with("/3dmodel")) {
                    return xml::attr(&a, "Target").map(|t| xml::unescape(t).trim_start_matches('/').to_owned());
                }
            }
            None
        })
        .unwrap_or_else(|| "3D/3dmodel.model".to_owned());
    let text = read(&root).ok_or_else(|| invalid("the package has no 3D model in it"))?;
    let main = parse_model(&text, &|f| progress(f * 0.8))?;
    drop(text);

    // Objects from other parts (the production extension), keyed "path#id".
    let mut objects = main.objects;
    let mut wanted: Vec<String> = main.build.iter().filter_map(|(_, _, p)| p.clone()).collect();
    for obj in objects.values() {
        for (key, _) in &obj.components {
            if let Some((path, _)) = key.rsplit_once('#') {
                wanted.push(path.to_owned());
            }
        }
    }
    wanted.sort();
    wanted.dedup();
    for path in wanted {
        let path = path.trim_start_matches('/').to_owned();
        if path == root {
            continue;
        }
        if let Some(text) = read(&path) {
            let part = parse_model(&text, &|_| {})?;
            for (id, obj) in part.objects {
                objects.insert(format!("{path}#{id}"), obj);
            }
        }
    }

    let mut out = Builder {
        positions: Vec::new(),
        indices: Vec::new(),
        tri_material: Vec::new(),
        materials: Vec::new(),
        color_ids: HashMap::new(),
    };
    if main.build.is_empty() {
        let mut keys: Vec<&String> = objects.keys().collect();
        keys.sort();
        for key in keys {
            instantiate(&objects, key, &IDENTITY, &mut out, 0)?;
        }
    } else {
        for (id, transform, path) in &main.build {
            let key = match path.as_deref().map(|p| p.trim_start_matches('/')) {
                Some(p) if p != root => qualified(Some(p), id),
                _ => id.clone(),
            };
            instantiate(&objects, &key, transform, &mut out, 0)?;
        }
    }
    progress(0.9);
    if out.indices.is_empty() {
        return Err(LoadError::Empty);
    }
    let mut mesh = Mesh::new(out.positions, Vec::new());
    mesh.unit_mm = main.unit;
    if out.materials.is_empty() {
        mesh.indices = out.indices;
    } else {
        let (indices, parts) = mesh::group_by_material(&out.indices, &out.tri_material);
        mesh.indices = indices;
        mesh.parts = parts;
        mesh.materials = out.materials;
    }
    Ok(mesh)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::mesh::tests::{cube, tetrahedron};
    use std::io::Write;

    pub fn package(model_xml: &str) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            z.start_file("[Content_Types].xml", opts).unwrap();
            z.write_all(b"<Types/>").unwrap();
            z.start_file("_rels/.rels", opts).unwrap();
            z.write_all(br#"<Relationships><Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#).unwrap();
            z.start_file("3D/3dmodel.model", opts).unwrap();
            z.write_all(model_xml.as_bytes()).unwrap();
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    fn mesh_xml(mesh: &Mesh, id: u32, extra: &str) -> String {
        let mut s = format!("<object id=\"{id}\" type=\"model\" {extra}><mesh><vertices>");
        for p in &mesh.positions {
            s.push_str(&format!("<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", p[0], p[1], p[2]));
        }
        s.push_str("</vertices><triangles>");
        for t in mesh.indices.chunks_exact(3) {
            s.push_str(&format!("<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>", t[0], t[1], t[2]));
        }
        s.push_str("</triangles></mesh></object>");
        s
    }

    #[test]
    fn cube_with_unit_and_colour() {
        let xml = format!(
            r##"<?xml version="1.0" encoding="UTF-8"?><model unit="centimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources><basematerials id="5"><base name="Red" displaycolor="#FF0000"/><base name="Blue" displaycolor="#0000FFFF"/></basematerials>{}</resources><build><item objectid="1"/></build></model>"##,
            mesh_xml(&cube(), 1, r#"pid="5" pindex="1""#)
        );
        let mesh = parse(&package(&xml), &|_| {}).unwrap();
        assert_eq!(mesh.triangle_count(), 12);
        assert_eq!(mesh.unit_mm, 10.0);
        assert_eq!(mesh.materials.len(), 1);
        assert_eq!(mesh.materials[0].color, [0.0, 0.0, 1.0, 1.0]);
        assert!((mesh::stats(&mesh).volume - 1.0).abs() < 1e-6);
    }

    #[test]
    fn components_and_build_transforms_place_copies() {
        let xml = format!(
            r#"<model unit="millimeter"><resources>{}<object id="2"><components><component objectid="1" transform="1 0 0 0 1 0 0 0 1 10 0 0"/></components></object></resources><build><item objectid="2" transform="2 0 0 0 2 0 0 0 2 0 0 5"/><item objectid="1"/></build></model>"#,
            mesh_xml(&tetrahedron(), 1, "")
        );
        let mesh = parse(&package(&xml), &|_| {}).unwrap();
        assert_eq!(mesh.triangle_count(), 8);
        let s = mesh::stats(&mesh);
        // One scaled by 2 (volume x8) and one as is.
        assert!((s.volume - 9.0 / 6.0).abs() < 1e-5, "{}", s.volume);
        assert_eq!(s.max[0], 22.0);
        assert_eq!(s.max[2], 7.0);
    }

    #[test]
    fn per_triangle_colours_make_parts() {
        let xml = r##"<model><resources><m:colorgroup id="7"><m:color color="#FF000080"/><m:color color="#00FF00"/></m:colorgroup><object id="1"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices><triangles><triangle v1="0" v2="1" v3="2" pid="7" p1="1"/><triangle v1="0" v2="2" v3="1" pid="7" p1="0"/></triangles></mesh></object></resources><build><item objectid="1"/></build></model>"##;
        let mesh = parse(&package(xml), &|_| {}).unwrap();
        assert_eq!(mesh.parts.len(), 2);
        assert_eq!(mesh.materials[0].color, [0.0, 1.0, 0.0, 1.0]);
        assert!((mesh.materials[1].color[3] - 128.0 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn not_a_zip_is_rejected() {
        assert!(matches!(parse(b"nope", &|_| {}), Err(LoadError::Invalid(_))));
    }

    #[test]
    fn colours_and_units_parse() {
        assert_eq!(parse_color("#FF8000"), Some([1.0, 128.0 / 255.0, 0.0, 1.0]));
        assert_eq!(parse_color("red"), None);
        assert_eq!(unit_mm("inch"), 25.4);
        assert_eq!(unit_mm("millimeter"), 1.0);
    }
}
