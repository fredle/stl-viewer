//! A small software renderer for PNG snapshots (and, later, File Explorer
//! thumbnails): the same placement, camera, lighting and display modes as
//! the live OpenGL view, drawn on the CPU with a depth buffer and 2x2
//! supersampling. No egui, no GL.

use crate::camera::Camera;
use crate::math::{self, Vec3};
use crate::mesh::{Check, Mesh, Shading};
use crate::scene::{self, DisplayMode, Look, Placement};

pub struct Snapshot<'a> {
    pub mesh: &'a Mesh,
    /// Smooth-shading vertices (from `mesh::shading`), used when the look
    /// asks for smooth shading.
    pub shading: Option<&'a Shading>,
    pub check: Option<&'a Check>,
    pub placement: Placement,
    pub camera: Camera,
    pub look: Look,
    pub width: u32,
    pub height: u32,
    /// Leave the backdrop out (alpha 0 around the model).
    pub transparent: bool,
}

struct Target {
    w: usize,
    h: usize,
    /// sRGB colour with coverage in alpha, premultiplied.
    color: Vec<[f32; 4]>,
    depth: Vec<f32>,
}

impl Target {
    fn blend(&mut self, i: usize, c: [f32; 3], a: f32) {
        let d = &mut self.color[i];
        for k in 0..3 {
            d[k] = c[k] * a + d[k] * (1.0 - a);
        }
        d[3] = a + d[3] * (1.0 - a);
    }

    /// A line in screen space with depth; `bias` pulls it towards the
    /// viewer so edges on a surface win the depth test.
    fn line(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], alpha: f32, depth_test: bool, bias: f32) {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as usize;
        if steps > 20_000 {
            return;
        }
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let x = a[0] + dx * t;
            let y = a[1] + dy * t;
            let z = a[2] + (b[2] - a[2]) * t - bias;
            // Two pixels wide at supersampled size: one in the output.
            for (ox, oy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let (px, py) = ((x - 0.5 + ox).floor(), (y - 0.5 + oy).floor());
                if px < 0.0 || py < 0.0 || px >= self.w as f32 || py >= self.h as f32 {
                    continue;
                }
                let i = py as usize * self.w + px as usize;
                if depth_test && z > self.depth[i] {
                    continue;
                }
                self.blend(i, c, alpha);
            }
        }
    }
}

fn lut() -> [f32; 256] {
    let mut t = [0.0f32; 256];
    for (i, v) in t.iter_mut().enumerate() {
        *v = scene::srgb_to_linear(i as f32 / 255.0);
    }
    t
}

/// Renders to straight-alpha RGBA8, `width * height * 4` bytes.
pub fn render(s: &Snapshot) -> Vec<u8> {
    let ss = if s.width.max(s.height) <= 640 { 3 } else { 2 };
    let (w, h) = (s.width as usize * ss, s.height as usize * ss);
    let mut t = Target { w, h, color: vec![[0.0; 4]; w * h], depth: vec![f32::INFINITY; w * h] };
    draw(s, &mut t);

    // Downsample, putting the backdrop behind unless it is transparent.
    let back = s.look.backdrop;
    let mut out = vec![0u8; s.width as usize * s.height as usize * 4];
    let n = (ss * ss) as f32;
    for y in 0..s.height as usize {
        for x in 0..s.width as usize {
            let mut acc = [0.0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let c = t.color[(y * ss + sy) * w + x * ss + sx];
                    for k in 0..4 {
                        acc[k] += c[k];
                    }
                }
            }
            let a = acc[3] / n;
            let o = &mut out[(y * s.width as usize + x) * 4..][..4];
            let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            if s.transparent {
                if a > 0.0 {
                    for k in 0..3 {
                        o[k] = b(acc[k] / n / a);
                    }
                }
                o[3] = b(a);
            } else {
                for k in 0..3 {
                    o[k] = b(acc[k] / n + back[k] * (1.0 - a));
                }
                o[3] = 255;
            }
        }
    }
    out
}

fn draw(s: &Snapshot, t: &mut Target) {
    let mesh = s.mesh;
    let aspect = s.width as f32 / s.height.max(1) as f32;
    let model = s.placement.model_matrix();
    let vp = s.camera.view_projection(aspect, s.placement.radius());
    let mvp = math::mul(&vp, &model);
    let (w, h) = (t.w as f32, t.h as f32);
    let eye = s.camera.eye();
    let lights = scene::lights(s.camera.right(), s.camera.up(), s.camera.direction());
    let srgb_lin = lut();

    // Screen position (x, y, depth) and 1/w per vertex; world positions.
    let screen: Vec<[f32; 4]> = mesh
        .positions
        .iter()
        .map(|&p| {
            let c = math::transform4(&mvp, p);
            if c[3] <= 1e-6 {
                return [0.0, 0.0, 0.0, -1.0];
            }
            let iw = 1.0 / c[3];
            [(c[0] * iw * 0.5 + 0.5) * w, (0.5 - c[1] * iw * 0.5) * h, c[2] * iw, iw]
        })
        .collect();
    let world: Vec<Vec3> = mesh.positions.iter().map(|&p| math::transform_point(&model, p)).collect();
    // Smooth shading draws the shading vertices; each maps back to a mesh
    // vertex for its position, colour and texture coordinate.
    let shading = s.shading.filter(|_| s.look.smooth);
    let normals: Option<Vec<Vec3>> =
        shading.map(|sh| sh.normals.iter().map(|&v| crate::mesh::mat3_apply(&s.placement.orientation, v)).collect());
    let draw_indices: &[u32] = shading.map_or(&mesh.indices, |sh| &sh.indices);
    let src = |j: usize| shading.map_or(j, |sh| sh.source[j] as usize);

    let lin = |c: [f32; 3]| c.map(scene::srgb_to_linear);
    let model_albedo = lin(s.look.model_color);
    let cap = scene::section_color(s.look.model_color);
    let see_through = s.look.mode == DisplayMode::SeeThrough;
    let fill = s.look.mode != DisplayMode::Wireframe;

    if fill {
        for part in mesh.draw_parts() {
            let material = part.material.and_then(|m| mesh.materials.get(m)).filter(|_| s.look.file_colors);
            let base = match material {
                Some(m) => [lin([m.color[0], m.color[1], m.color[2]]), [m.color[3]; 3]],
                None => [model_albedo, [1.0; 3]],
            };
            let alpha_base = if see_through { 0.28 } else { base[1][0].clamp(0.15, 1.0) };
            let texture = material.and_then(|m| m.texture).and_then(|i| mesh.textures.get(i));
            let range = part.first as usize..(part.first + part.count) as usize;
            for tri in draw_indices[range].chunks_exact(3) {
                let nid = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
                let ids = nid.map(src);
                let v = ids.map(|i| screen[i]);
                if v.iter().any(|p| p[3] < 0.0) {
                    continue;
                }
                let area = (v[1][0] - v[0][0]) * (v[2][1] - v[0][1]) - (v[2][0] - v[0][0]) * (v[1][1] - v[0][1]);
                if area.abs() < 1e-12 {
                    continue;
                }
                let wp = ids.map(|i| world[i]);
                let face_n = math::normalize(math::cross(math::sub(wp[1], wp[0]), math::sub(wp[2], wp[0])));
                let min_x = v.iter().map(|p| p[0]).fold(f32::MAX, f32::min).max(0.0).floor() as usize;
                let max_x = v.iter().map(|p| p[0]).fold(f32::MIN, f32::max).min(w - 1.0).ceil() as usize;
                let min_y = v.iter().map(|p| p[1]).fold(f32::MAX, f32::min).max(0.0).floor() as usize;
                let max_y = v.iter().map(|p| p[1]).fold(f32::MIN, f32::max).min(h - 1.0).ceil() as usize;
                if min_x > max_x || min_y > max_y || max_x >= t.w || max_y >= t.h {
                    continue;
                }
                let inv_area = 1.0 / area;
                for py in min_y..=max_y {
                    let y = py as f32 + 0.5;
                    for px in min_x..=max_x {
                        let x = px as f32 + 0.5;
                        let e0 = ((v[2][0] - v[1][0]) * (y - v[1][1]) - (v[2][1] - v[1][1]) * (x - v[1][0])) * inv_area;
                        let e1 = ((v[0][0] - v[2][0]) * (y - v[2][1]) - (v[0][1] - v[2][1]) * (x - v[2][0])) * inv_area;
                        let e2 = 1.0 - e0 - e1;
                        if e0 < 0.0 || e1 < 0.0 || e2 < 0.0 {
                            continue;
                        }
                        let z = e0 * v[0][2] + e1 * v[1][2] + e2 * v[2][2];
                        if !(-1.0..=1.0).contains(&z) {
                            continue;
                        }
                        let i = py * t.w + px;
                        if !see_through && z >= t.depth[i] {
                            continue;
                        }
                        // Perspective-correct weights.
                        let (q0, q1, q2) = (e0 * v[0][3], e1 * v[1][3], e2 * v[2][3]);
                        let qs = 1.0 / (q0 + q1 + q2);
                        let (b0, b1, b2) = (q0 * qs, q1 * qs, q2 * qs);
                        let p = [
                            b0 * wp[0][0] + b1 * wp[1][0] + b2 * wp[2][0],
                            b0 * wp[0][1] + b1 * wp[1][1] + b2 * wp[2][1],
                            b0 * wp[0][2] + b1 * wp[1][2] + b2 * wp[2][2],
                        ];
                        if let Some((axis, value)) = s.look.section
                            && (p[axis] - value) * s.camera.section_side(axis) > 0.0
                        {
                            continue;
                        }
                        let view = math::normalize(math::sub(eye, p));
                        let mut n = match &normals {
                            Some(ns) => math::normalize(math::add(
                                math::add(math::scale(ns[nid[0]], b0), math::scale(ns[nid[1]], b1)),
                                math::scale(ns[nid[2]], b2),
                            )),
                            None => face_n,
                        };
                        let back_face = math::dot(face_n, view) < 0.0;
                        if back_face && s.look.section.is_some() && !see_through {
                            t.depth[i] = z;
                            t.color[i] = [cap[0], cap[1], cap[2], 1.0];
                            continue;
                        }
                        if math::dot(n, view) < 0.0 {
                            n = math::scale(n, -1.0);
                        }
                        let mut albedo = base[0];
                        if let Some(colors) = mesh.colors.as_ref().filter(|_| s.look.file_colors) {
                            for k in 0..3 {
                                let c = b0 * srgb_lin[colors[ids[0]][k] as usize]
                                    + b1 * srgb_lin[colors[ids[1]][k] as usize]
                                    + b2 * srgb_lin[colors[ids[2]][k] as usize];
                                albedo[k] = if material.is_some() { albedo[k] * c } else { c };
                            }
                        }
                        if let (Some(tex), Some(uvs)) = (texture, mesh.uvs.as_ref()) {
                            let u = b0 * uvs[ids[0]][0] + b1 * uvs[ids[1]][0] + b2 * uvs[ids[2]][0];
                            let vv = b0 * uvs[ids[0]][1] + b1 * uvs[ids[1]][1] + b2 * uvs[ids[2]][1];
                            let tx = ((u.rem_euclid(1.0)) * tex.width as f32) as usize % tex.width.max(1) as usize;
                            let ty = ((vv.rem_euclid(1.0)) * tex.height as f32) as usize % tex.height.max(1) as usize;
                            let texel = &tex.rgba[(ty * tex.width as usize + tx) * 4..][..3];
                            for k in 0..3 {
                                albedo[k] *= srgb_lin[texel[k] as usize];
                            }
                        }
                        let lit = scene::shade(albedo, n, view, &lights);
                        let c = lit.map(scene::linear_to_srgb);
                        if see_through {
                            t.blend(i, c, alpha_base);
                        } else {
                            t.depth[i] = z;
                            if alpha_base < 1.0 {
                                t.blend(i, c, alpha_base);
                            } else {
                                t.color[i] = [c[0], c[1], c[2], 1.0];
                            }
                        }
                    }
                }
            }
        }
    }

    // Lines: triangle edges, then the problem edges on top.
    let to3 = |i: usize| [screen[i][0], screen[i][1], screen[i][2]];
    let dark_backdrop = s.look.backdrop.iter().sum::<f32>() < 1.5;
    let in_section = |i: usize| match s.look.section {
        Some((axis, value)) => (world[i][axis] - value) * s.camera.section_side(axis) <= 0.0,
        None => true,
    };
    match s.look.mode {
        DisplayMode::Edges | DisplayMode::Wireframe => {
            let (c, a, depth) = if s.look.mode == DisplayMode::Edges {
                let mc = s.look.model_color;
                ([mc[0] * 0.3, mc[1] * 0.3, mc[2] * 0.3], 0.55, true)
            } else if dark_backdrop {
                (s.look.model_color, 0.8, false)
            } else {
                (s.look.model_color.map(|c| c * 0.75), 0.8, false)
            };
            for tri in mesh.indices.chunks_exact(3) {
                let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
                if ids.iter().any(|&i| screen[i][3] < 0.0 || !in_section(i)) {
                    continue;
                }
                for k in 0..3 {
                    let (a0, b0) = (ids[k], ids[(k + 1) % 3]);
                    // Each shared edge once.
                    if a0 < b0 || !depth {
                        t.line(to3(a0), to3(b0), c, a, depth, 2e-4);
                    }
                }
            }
        }
        _ => {}
    }
    if s.look.problems
        && let Some(check) = s.check
    {
        for (lines, c) in [(&check.flip_lines, scene::FLIP_EDGE_COLOR), (&check.open_lines, scene::OPEN_EDGE_COLOR)] {
            for l in lines.iter() {
                let (a, b) = (l[0] as usize, l[1] as usize);
                if screen[a][3] < 0.0 || screen[b][3] < 0.0 || !in_section(a) || !in_section(b) {
                    continue;
                }
                let (pa, pb) = (to3(a), to3(b));
                // Thicker: draw three parallel strokes.
                for (ox, oy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)] {
                    t.line([pa[0] + ox, pa[1] + oy, pa[2]], [pb[0] + ox, pb[1] + oy, pb[2]], c, 1.0, true, 2e-3);
                }
            }
        }
    }
}

/// Encodes straight-alpha RGBA8 as a compressed PNG.
pub fn png(width: u32, height: u32, rgba: Vec<u8>) -> Result<Vec<u8>, String> {
    let image = image::RgbaImage::from_raw(width, height, rgba).ok_or("the image has the wrong size")?;
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{self, tests::cube};

    fn look() -> Look {
        Look {
            mode: DisplayMode::Solid,
            smooth: false,
            model_color: [0.9, 0.5, 0.2],
            file_colors: true,
            section: None,
            problems: true,
            backdrop: [0.9, 0.9, 0.9],
        }
    }

    fn shot(transparent: bool, look: Look) -> Vec<u8> {
        let m = cube();
        let stats = mesh::stats(&m);
        let placement = Placement::new(&stats, mesh::IDENTITY3);
        let mut camera = Camera::default();
        let (lo, hi) = (placement.range(0), placement.range(1));
        camera.fit_box([lo.0, hi.0, 0.0], [lo.1, hi.1, placement.size[2]], 1.0);
        render(&Snapshot { mesh: &m, shading: None, check: None, placement, camera, look, width: 64, height: 64, transparent })
    }

    #[test]
    fn model_fills_the_middle_and_not_the_corner() {
        let px = shot(true, look());
        let at = |x: usize, y: usize| &px[(y * 64 + x) * 4..][..4];
        assert_eq!(at(1, 1)[3], 0, "corner is transparent");
        assert_eq!(at(32, 32)[3], 255, "centre is covered");
        // Lit, not black, and orange-ish.
        let c = at(32, 32);
        assert!(c[0] > 60 && c[0] > c[2], "{c:?}");
    }

    #[test]
    fn opaque_snapshot_has_backdrop() {
        let px = shot(false, look());
        assert_eq!(&px[0..4], &[230, 230, 230, 255]);
    }

    #[test]
    fn every_display_mode_draws_something() {
        for mode in scene::DISPLAY_MODES {
            let px = shot(true, Look { mode, ..look() });
            let covered = px.chunks_exact(4).filter(|p| p[3] > 0).count();
            assert!(covered > 200, "{mode:?}: {covered}");
        }
    }

    /// `cargo test -- --ignored demo_snapshots` writes PNGs to look at.
    #[test]
    #[ignore]
    fn demo_snapshots() {
        let dir = std::path::Path::new("target/snapshots");
        std::fs::create_dir_all(dir).unwrap();
        let models = [("gear", crate::demo::gear()), ("vase", crate::demo::vase()), ("bracket", crate::demo::bracket())];
        for (name, m) in models {
            let stats = mesh::stats(&m);
            let shading = mesh::shading(&m, 40.0);
            let check = mesh::check(&m, stats.volume);
            let placement = Placement::new(&stats, mesh::IDENTITY3);
            let mut camera = Camera::default();
            let (lo, hi) = (placement.range(0), placement.range(1));
            camera.fit_box([lo.0, hi.0, 0.0], [lo.1, hi.1, placement.size[2]], 4.0 / 3.0);
            for (suffix, l) in [
                ("solid", Look { smooth: true, ..look() }),
                ("edges", Look { mode: DisplayMode::Edges, ..look() }),
                ("section", Look { section: Some((1, 0.0)), ..look() }),
            ] {
                let px = render(&Snapshot {
                    mesh: &m,
                    shading: Some(&shading),
                    check: Some(&check),
                    placement,
                    camera,
                    look: l,
                    width: 640,
                    height: 480,
                    transparent: suffix == "section",
                });
                std::fs::write(dir.join(format!("{name}-{suffix}.png")), png(640, 480, px).unwrap()).unwrap();
            }
        }
    }

    #[test]
    fn png_encodes() {
        let bytes = png(2, 2, vec![255; 16]).unwrap();
        assert_eq!(&bytes[1..4], b"PNG");
    }
}
