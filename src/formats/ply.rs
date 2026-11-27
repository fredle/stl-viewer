//! PLY, ASCII and binary (either byte order): positions, vertex or face
//! colours and texture coordinates. Polygons are split into fans; other
//! elements are skipped.

use std::collections::HashMap;

use super::{LoadError, invalid};
use crate::math::Vec3;
use crate::mesh::{self, Material, Mesh};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ty {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Ty {
    fn parse(s: &str) -> Option<Ty> {
        Some(match s {
            "char" | "int8" => Ty::I8,
            "uchar" | "uint8" => Ty::U8,
            "short" | "int16" => Ty::I16,
            "ushort" | "uint16" => Ty::U16,
            "int" | "int32" => Ty::I32,
            "uint" | "uint32" => Ty::U32,
            "float" | "float32" => Ty::F32,
            "double" | "float64" => Ty::F64,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Ty::I8 | Ty::U8 => 1,
            Ty::I16 | Ty::U16 => 2,
            Ty::I32 | Ty::U32 | Ty::F32 => 4,
            Ty::F64 => 8,
        }
    }

    /// Colour channels stored as integers run 0 to 255.
    fn colour_scale(self) -> f64 {
        if matches!(self, Ty::F32 | Ty::F64) { 1.0 } else { 1.0 / 255.0 }
    }
}

#[derive(Clone, Debug)]
struct Prop {
    name: String,
    ty: Ty,
    /// For lists: the type of the count before the items.
    list: Option<Ty>,
}

#[derive(Clone, Debug)]
struct Element {
    name: String,
    count: usize,
    props: Vec<Prop>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Ascii,
    Little,
    Big,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    enc: Encoding,
}

impl Reader<'_> {
    fn token(&mut self) -> Option<&str> {
        let d = self.data;
        while self.pos < d.len() && d[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
        let start = self.pos;
        while self.pos < d.len() && !d[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
        (self.pos > start).then(|| std::str::from_utf8(&d[start..self.pos]).unwrap_or("x"))
    }

    fn read(&mut self, ty: Ty) -> Result<f64, LoadError> {
        if self.enc == Encoding::Ascii {
            let t = self.token().ok_or_else(|| invalid("the data ends early"))?;
            return t.parse::<f64>().map_err(|_| invalid("a value is not a number"));
        }
        let n = ty.size();
        let bytes = self.data.get(self.pos..self.pos + n).ok_or_else(|| invalid("the data ends early"))?;
        self.pos += n;
        let mut b = [0u8; 8];
        b[..n].copy_from_slice(bytes);
        if self.enc == Encoding::Big {
            b[..n].reverse();
        }
        Ok(match ty {
            Ty::I8 => b[0] as i8 as f64,
            Ty::U8 => b[0] as f64,
            Ty::I16 => i16::from_le_bytes([b[0], b[1]]) as f64,
            Ty::U16 => u16::from_le_bytes([b[0], b[1]]) as f64,
            Ty::I32 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
            Ty::U32 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
            Ty::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
            Ty::F64 => f64::from_le_bytes(b),
        })
    }
}

fn header(bytes: &[u8]) -> Result<(Encoding, Vec<Element>, usize), LoadError> {
    let end = bytes
        .windows(10)
        .position(|w| w == b"end_header")
        .ok_or_else(|| invalid("the PLY header never ends"))?;
    let mut body = end + 10;
    while body < bytes.len() && bytes[body] != b'\n' {
        body += 1;
    }
    body = (body + 1).min(bytes.len());
    let text = String::from_utf8_lossy(&bytes[..end]);
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("ply") {
        return Err(invalid("it does not start with \"ply\""));
    }
    let mut enc = None;
    let mut elements: Vec<Element> = Vec::new();
    for line in lines {
        let w: Vec<&str> = line.split_ascii_whitespace().collect();
        match w.as_slice() {
            ["format", f, ..] => {
                enc = Some(match *f {
                    "ascii" => Encoding::Ascii,
                    "binary_little_endian" => Encoding::Little,
                    "binary_big_endian" => Encoding::Big,
                    _ => return Err(invalid("its data format is unknown")),
                })
            }
            ["element", name, count] => elements.push(Element {
                name: name.to_string(),
                count: count.parse().map_err(|_| invalid("an element count is not a number"))?,
                props: Vec::new(),
            }),
            ["property", "list", count_ty, item_ty, name] => {
                let el = elements.last_mut().ok_or_else(|| invalid("a property comes before any element"))?;
                el.props.push(Prop {
                    name: name.to_string(),
                    ty: Ty::parse(item_ty).ok_or_else(|| invalid("a property type is unknown"))?,
                    list: Some(Ty::parse(count_ty).ok_or_else(|| invalid("a property type is unknown"))?),
                });
            }
            ["property", ty, name] => {
                let el = elements.last_mut().ok_or_else(|| invalid("a property comes before any element"))?;
                el.props.push(Prop {
                    name: name.to_string(),
                    ty: Ty::parse(ty).ok_or_else(|| invalid("a property type is unknown"))?,
                    list: None,
                });
            }
            _ => {}
        }
    }
    Ok((enc.ok_or_else(|| invalid("the header has no format line"))?, elements, body))
}

pub fn parse(bytes: &[u8], progress: &dyn Fn(f32)) -> Result<Mesh, LoadError> {
    let (enc, elements, body) = header(bytes)?;
    let mut r = Reader { data: &bytes[body..], pos: 0, enc };
    let mut positions: Vec<Vec3> = Vec::new();
    let mut colors: Vec<[u8; 4]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut face_colors: Vec<Option<[u8; 4]>> = Vec::new();
    let total: usize = elements.iter().map(|e| e.count).sum::<usize>().max(1);
    let mut done = 0usize;
    let mut values: Vec<f64> = Vec::new();
    let mut list: Vec<f64> = Vec::new();

    for el in &elements {
        let find = |names: &[&str]| el.props.iter().position(|p| names.contains(&p.name.as_str()));
        let (xi, yi, zi) = (find(&["x"]), find(&["y"]), find(&["z"]));
        let rgb = [
            find(&["red", "r", "diffuse_red"]),
            find(&["green", "g", "diffuse_green"]),
            find(&["blue", "b", "diffuse_blue"]),
        ];
        let alpha = find(&["alpha", "a", "diffuse_alpha"]);
        let (ui, vi) = (find(&["u", "s", "texture_u", "texture_s"]), find(&["v", "t", "texture_v", "texture_t"]));
        let list_i = find(&["vertex_indices", "vertex_index"]);
        let is_vertex = el.name == "vertex";
        let is_face = el.name == "face";
        let has_rgb = rgb.iter().all(Option::is_some);
        let colour = |values: &[f64]| -> [u8; 4] {
            let ch = |i: Option<usize>, default: f64| {
                i.map_or(default, |i| values[i] * el.props[i].ty.colour_scale())
            };
            let b = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            [b(ch(rgb[0], 1.0)), b(ch(rgb[1], 1.0)), b(ch(rgb[2], 1.0)), b(ch(alpha, 1.0))]
        };

        for row in 0..el.count {
            values.clear();
            list.clear();
            for (pi, p) in el.props.iter().enumerate() {
                match p.list {
                    Some(count_ty) => {
                        let n = r.read(count_ty)? as usize;
                        if Some(pi) == list_i {
                            for _ in 0..n {
                                list.push(r.read(p.ty)?);
                            }
                        } else if enc == Encoding::Ascii {
                            for _ in 0..n {
                                r.read(p.ty)?;
                            }
                        } else {
                            r.pos += n * p.ty.size();
                        }
                        values.push(0.0);
                    }
                    None => values.push(r.read(p.ty)?),
                }
            }
            if is_vertex {
                let (Some(x), Some(y), Some(z)) = (xi, yi, zi) else {
                    return Err(invalid("vertices have no x, y and z"));
                };
                positions.push([values[x] as f32, values[y] as f32, values[z] as f32]);
                if has_rgb {
                    colors.push(colour(&values));
                }
                if let (Some(u), Some(v)) = (ui, vi) {
                    uvs.push([values[u] as f32, 1.0 - values[v] as f32]);
                }
            } else if is_face && list.len() >= 3 {
                let n = positions.len();
                let ids: Vec<u32> = list.iter().map(|&i| i as u32).collect();
                if ids.iter().any(|&i| i as usize >= n) {
                    return Err(invalid("a face points at a vertex that does not exist"));
                }
                for k in 1..ids.len() - 1 {
                    indices.extend_from_slice(&[ids[0], ids[k], ids[k + 1]]);
                    face_colors.push(has_rgb.then(|| colour(&values)));
                }
            }
            done += 1;
            if row % (1 << 15) == 0 {
                progress(done as f32 / total as f32);
            }
        }
    }
    if indices.is_empty() {
        return Err(LoadError::Empty);
    }
    let mut mesh = Mesh::new(positions, Vec::new());
    if colors.len() == mesh.positions.len() && !colors.is_empty() {
        mesh.colors = Some(colors);
    }
    if uvs.len() == mesh.positions.len() && !uvs.is_empty() {
        mesh.uvs = Some(uvs);
    }
    if face_colors.iter().any(Option::is_some) {
        let mut ids: HashMap<[u8; 4], u32> = HashMap::new();
        let tri_material: Vec<u32> = face_colors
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

    fn ascii(mesh: &Mesh) -> String {
        let mut s = format!(
            "ply\nformat ascii 1.0\ncomment test\nelement vertex {}\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nelement face {}\nproperty list uchar int vertex_indices\nend_header\n",
            mesh.positions.len(),
            mesh.triangle_count()
        );
        for p in &mesh.positions {
            s.push_str(&format!("{} {} {} 255 128 0\n", p[0], p[1], p[2]));
        }
        for t in mesh.indices.chunks_exact(3) {
            s.push_str(&format!("3 {} {} {}\n", t[0], t[1], t[2]));
        }
        s
    }

    fn binary(mesh: &Mesh, big: bool) -> Vec<u8> {
        let fmt = if big { "binary_big_endian" } else { "binary_little_endian" };
        let mut out = format!(
            "ply\r\nformat {fmt} 1.0\r\nelement vertex {}\r\nproperty double x\r\nproperty double y\r\nproperty double z\r\nelement face {}\r\nproperty list uchar uint vertex_indices\r\nelement extra 1\r\nproperty list uchar float junk\r\nend_header\r\n",
            mesh.positions.len(),
            mesh.triangle_count()
        )
        .into_bytes();
        let put = |out: &mut Vec<u8>, b: &[u8]| {
            if big {
                out.extend(b.iter().rev());
            } else {
                out.extend_from_slice(b);
            }
        };
        for p in &mesh.positions {
            for c in p {
                put(&mut out, &(*c as f64).to_le_bytes());
            }
        }
        for t in mesh.indices.chunks_exact(3) {
            out.push(3);
            for i in t {
                put(&mut out, &i.to_le_bytes());
            }
        }
        out.push(2);
        out.extend_from_slice(&[0; 8]);
        out
    }

    #[test]
    fn ascii_cube_with_colours() {
        let mesh = parse(ascii(&cube()).as_bytes(), &|_| {}).unwrap();
        assert_eq!(mesh.triangle_count(), 12);
        assert_eq!(mesh.colors.as_ref().unwrap()[0], [255, 128, 0, 255]);
        assert!((mesh::stats(&mesh).volume - 1.0).abs() < 1e-6);
    }

    #[test]
    fn binary_both_byte_orders() {
        for big in [false, true] {
            let mesh = parse(&binary(&tetrahedron(), big), &|_| {}).unwrap();
            assert_eq!(mesh.triangle_count(), 4);
            assert!((mesh::stats(&mesh).volume - 1.0 / 6.0).abs() < 1e-6, "big {big}");
        }
    }

    #[test]
    fn quads_become_two_triangles_with_face_colours() {
        let text = "ply\nformat ascii 1.0\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\nelement face 1\nproperty list uchar int vertex_index\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nend_header\n0 0 0\n1 0 0\n1 1 0\n0 1 0\n4 0 1 2 3 0 255 0\n";
        let mesh = parse(text.as_bytes(), &|_| {}).unwrap();
        assert_eq!(mesh.triangle_count(), 2);
        assert_eq!(mesh.materials[0].color, [0.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn broken_files_are_rejected() {
        assert!(parse(b"ply\nformat ascii 1.0\n", &|_| {}).is_err());
        assert!(parse(b"nope\nend_header\n", &|_| {}).is_err());
        let short = "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nend_header\n0 0 0\n";
        assert!(parse(short.as_bytes(), &|_| {}).is_err());
    }
}
