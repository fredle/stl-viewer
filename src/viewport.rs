//! The live 3D view: draws the model with OpenGL (glow) inside an egui
//! paint callback. Vertex data is built off the UI thread (`GpuData`) and
//! uploaded once; each frame only sets uniforms and draws.

use std::sync::{Arc, Mutex};

use eframe::egui;
use eframe::egui_glow;
use eframe::glow::{self, HasContext};

use crate::camera::Camera;
use crate::math::{self, Mat4, Vec3};
use crate::mesh::{Check, Mesh, Shading};
use crate::scene::{self, DisplayMode, Look, Placement};

/// Bytes per vertex: position, normal (f32 x3 each), colour (u8 x4), uv (f32 x2).
const STRIDE: usize = 36;

pub struct GpuPart {
    pub first: u32,
    pub count: u32,
    pub material: Option<usize>,
}

/// Everything the GPU needs, prepared on the loading thread.
pub struct GpuData {
    pub vertices: Vec<u8>,
    pub indices: Vec<u32>,
    pub parts: Vec<GpuPart>,
    /// Material colours (sRGB) and texture index.
    pub materials: Vec<([f32; 4], Option<usize>)>,
    pub textures: Vec<crate::mesh::Texture>,
    pub has_vertex_colors: bool,
    pub has_uvs: bool,
}

impl GpuData {
    pub fn build(mesh: &Mesh, shading: &Shading) -> Self {
        let mut vertices = Vec::with_capacity(shading.source.len() * STRIDE);
        for (j, &src) in shading.source.iter().enumerate() {
            let s = src as usize;
            for v in mesh.positions[s] {
                vertices.extend_from_slice(&v.to_le_bytes());
            }
            for v in shading.normals[j] {
                vertices.extend_from_slice(&v.to_le_bytes());
            }
            let c = mesh.colors.as_ref().map_or([255; 4], |c| c[s]);
            vertices.extend_from_slice(&c);
            let uv = mesh.uvs.as_ref().map_or([0.0; 2], |u| u[s]);
            for v in uv {
                vertices.extend_from_slice(&v.to_le_bytes());
            }
        }
        Self {
            vertices,
            indices: shading.indices.clone(),
            parts: mesh.draw_parts().into_iter().map(|p| GpuPart { first: p.first, count: p.count, material: p.material }).collect(),
            materials: mesh.materials.iter().map(|m| (m.color, m.texture)).collect(),
            textures: mesh.textures.clone(),
            has_vertex_colors: mesh.colors.is_some(),
            has_uvs: mesh.uvs.is_some(),
        }
    }
}

/// Line segments as screen-facing quads (GL core profiles draw 1 px lines
/// only): 4 vertices of position, other end, side, colour per segment.
pub fn line_quads(segments: &[(Vec3, Vec3, [f32; 4])]) -> (Vec<f32>, Vec<u32>) {
    let mut v = Vec::with_capacity(segments.len() * 4 * 11);
    let mut idx = Vec::with_capacity(segments.len() * 6);
    for (k, (a, b, c)) in segments.iter().enumerate() {
        for (p, o, side) in [(a, b, 1.0), (a, b, -1.0), (b, a, 1.0), (b, a, -1.0)] {
            v.extend_from_slice(p);
            v.extend_from_slice(o);
            v.push(side);
            v.extend_from_slice(c);
        }
        let base = (k * 4) as u32;
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (v, idx)
}

/// The ground grid in world space around a model of `size`.
pub fn grid_segments(size: Vec3, dark: bool) -> Vec<(Vec3, Vec3, [f32; 4])> {
    let step = scene::grid_step(size);
    let half = (size[0].max(size[1]) * 0.9).max(step * 4.0);
    let n = (half / step).ceil() as i32;
    let extent = n as f32 * step;
    let z = -size[2].max(size[0]).max(size[1]) * 1e-4;
    let base = if dark { [1.0, 1.0, 1.0] } else { [0.0, 0.0, 0.0] };
    let mut out = Vec::new();
    for i in -n..=n {
        let major = i % 5 == 0;
        let a = if i == 0 { 0.22 } else if major { 0.14 } else { 0.07 };
        let c = [base[0], base[1], base[2], a];
        let t = i as f32 * step;
        out.push(([t, -extent, z], [t, extent, z], c));
        out.push(([-extent, t, z], [extent, t, z], c));
    }
    out
}

/// What one frame draws, captured by value for the paint callback.
#[derive(Clone)]
pub struct Frame {
    pub camera: Camera,
    pub placement: Placement,
    pub look: Look,
    pub show_grid: bool,
    pub dark_backdrop: bool,
}

struct Lines {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,
    count: i32,
}

struct Uploaded {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,
    parts: Vec<GpuPart>,
    materials: Vec<([f32; 4], Option<usize>)>,
    textures: Vec<glow::Texture>,
    has_vertex_colors: bool,
    has_uvs: bool,
}

#[derive(Default)]
pub struct Renderer {
    programs: Option<(glow::Program, glow::Program)>,
    failed: Option<String>,
    mesh: Option<Uploaded>,
    pending: Option<GpuData>,
    problems: Option<Lines>,
    pending_problems: Option<Vec<(Vec3, Vec3, [f32; 4])>>,
    grid: Option<Lines>,
    grid_key: Option<(u32, u32, u32, bool)>,
    /// Set when GPU objects should be dropped (a new model is coming).
    clear: bool,
}

pub type Shared = Arc<Mutex<Renderer>>;

impl Renderer {
    pub fn set_mesh(&mut self, data: GpuData) {
        self.pending = Some(data);
        self.clear = true;
        self.pending_problems = Some(Vec::new());
    }

    /// Problem edges in file coordinates with their colours.
    pub fn set_problems(&mut self, mesh: &Mesh, check: &Check) {
        let mut segs = Vec::with_capacity(check.open_lines.len() + check.flip_lines.len());
        let col = |c: [f32; 3]| [c[0], c[1], c[2], 1.0];
        for l in &check.flip_lines {
            segs.push((mesh.positions[l[0] as usize], mesh.positions[l[1] as usize], col(scene::FLIP_EDGE_COLOR)));
        }
        for l in &check.open_lines {
            segs.push((mesh.positions[l[0] as usize], mesh.positions[l[1] as usize], col(scene::OPEN_EDGE_COLOR)));
        }
        self.pending_problems = Some(segs);
    }

    pub fn error(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    unsafe fn programs(&mut self, gl: &glow::Context) -> Option<(glow::Program, glow::Program)> {
        if self.programs.is_none() && self.failed.is_none() {
            let made = unsafe { compile(gl, MESH_VS, MESH_FS).and_then(|m| Ok((m, compile(gl, LINE_VS, LINE_FS)?))) };
            match made {
                Ok(p) => self.programs = Some(p),
                Err(e) => self.failed = Some(e),
            }
        }
        self.programs
    }

    unsafe fn upload(&mut self, gl: &glow::Context) {
        unsafe {
            if self.clear {
                if let Some(old) = self.mesh.take() {
                    gl.delete_vertex_array(old.vao);
                    gl.delete_buffer(old.vbo);
                    gl.delete_buffer(old.ebo);
                    for t in old.textures {
                        gl.delete_texture(t);
                    }
                }
                self.clear = false;
            }
            if let Some(data) = self.pending.take() {
                let Ok(vao) = gl.create_vertex_array() else { return };
                let (Ok(vbo), Ok(ebo)) = (gl.create_buffer(), gl.create_buffer()) else { return };
                gl.bind_vertex_array(Some(vao));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &data.vertices, glow::STATIC_DRAW);
                gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
                gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, u32_bytes(&data.indices), glow::STATIC_DRAW);
                let s = STRIDE as i32;
                gl.enable_vertex_attrib_array(0);
                gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, s, 0);
                gl.enable_vertex_attrib_array(1);
                gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, s, 12);
                gl.enable_vertex_attrib_array(2);
                gl.vertex_attrib_pointer_f32(2, 4, glow::UNSIGNED_BYTE, true, s, 24);
                gl.enable_vertex_attrib_array(3);
                gl.vertex_attrib_pointer_f32(3, 2, glow::FLOAT, false, s, 28);
                gl.bind_vertex_array(None);
                let mut textures = Vec::new();
                for t in &data.textures {
                    let Ok(tex) = gl.create_texture() else { continue };
                    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::RGBA8 as i32,
                        t.width as i32,
                        t.height as i32,
                        0,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(&t.rgba)),
                    );
                    gl.generate_mipmap(glow::TEXTURE_2D);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::REPEAT as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::REPEAT as i32);
                    textures.push(tex);
                }
                gl.bind_texture(glow::TEXTURE_2D, None);
                self.mesh = Some(Uploaded {
                    vao,
                    vbo,
                    ebo,
                    parts: data.parts,
                    materials: data.materials,
                    textures,
                    has_vertex_colors: data.has_vertex_colors,
                    has_uvs: data.has_uvs,
                });
            }
            if let Some(segs) = self.pending_problems.take() {
                if let Some(old) = self.problems.take() {
                    delete_lines(gl, old);
                }
                if !segs.is_empty() {
                    self.problems = upload_lines(gl, &segs);
                }
            }
        }
    }

    /// Draws one frame into the current viewport. Called from the paint
    /// callback with egui's GL context current.
    pub fn paint(&mut self, gl: &glow::Context, f: &Frame, info: &egui::PaintCallbackInfo) {
        unsafe {
            let Some((mesh_prog, line_prog)) = self.programs(gl) else { return };
            self.upload(gl);
            let vp = info.viewport_in_pixels();
            let aspect = vp.width_px as f32 / vp.height_px.max(1) as f32;
            let viewport = [vp.width_px as f32, vp.height_px as f32];
            let model = f.placement.model_matrix();
            let view_proj = f.camera.view_projection(aspect, f.placement.radius());
            let mvp = math::mul(&view_proj, &model);
            let lights = scene::lights(f.camera.right(), f.camera.up(), f.camera.direction());

            gl.clear_depth_f32(1.0);
            gl.depth_mask(true);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.disable(glow::CULL_FACE);
            // Keep egui's alpha so screenshots stay opaque.
            gl.color_mask(true, true, true, false);

            let section = f.look.section.map(|(axis, value)| {
                let side = f.camera.section_side(axis);
                let mut n = [0.0f32; 3];
                n[axis] = side;
                [n[0], n[1], n[2], -value * side]
            });

            if let Some(m) = &self.mesh {
                gl.use_program(Some(mesh_prog));
                let u = |name: &str| gl.get_uniform_location(mesh_prog, name);
                gl.uniform_matrix_4_f32_slice(u("u_mvp").as_ref(), false, flat(&mvp));
                gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, flat(&model));
                let eye = f.camera.eye();
                gl.uniform_3_f32(u("u_eye").as_ref(), eye[0], eye[1], eye[2]);
                gl.uniform_3_f32(u("u_key").as_ref(), lights[0][0], lights[0][1], lights[0][2]);
                gl.uniform_3_f32(u("u_fill").as_ref(), lights[1][0], lights[1][1], lights[1][2]);
                gl.uniform_1_i32(u("u_smooth").as_ref(), f.look.smooth as i32);
                let plane = section.unwrap_or([0.0; 4]);
                gl.uniform_4_f32(u("u_plane").as_ref(), plane[0], plane[1], plane[2], plane[3]);
                gl.uniform_1_i32(u("u_section").as_ref(), section.is_some() as i32);
                let cap = scene::section_color(f.look.model_color);
                gl.uniform_3_f32(u("u_cap").as_ref(), cap[0], cap[1], cap[2]);
                gl.uniform_1_i32(u("u_tex").as_ref(), 0);
                gl.active_texture(glow::TEXTURE0);
                gl.bind_vertex_array(Some(m.vao));

                let draw_parts = |line: Option<[f32; 4]>| {
                    for part in &m.parts {
                        let material = part.material.and_then(|i| m.materials.get(i)).filter(|_| f.look.file_colors);
                        let lin = |c: f32| scene::srgb_to_linear(c);
                        let (base, use_vc, tex) = match material {
                            Some((c, t)) => ([lin(c[0]), lin(c[1]), lin(c[2]), c[3]], m.has_vertex_colors, t.and_then(|t| m.textures.get(t))),
                            None if f.look.file_colors && m.has_vertex_colors => ([1.0, 1.0, 1.0, 1.0], true, None),
                            None => {
                                let c = f.look.model_color;
                                ([lin(c[0]), lin(c[1]), lin(c[2]), 1.0], false, None)
                            }
                        };
                        gl.uniform_4_f32(u("u_base").as_ref(), base[0], base[1], base[2], base[3]);
                        gl.uniform_1_i32(u("u_use_vcolor").as_ref(), use_vc as i32);
                        let tex = tex.filter(|_| m.has_uvs);
                        gl.uniform_1_i32(u("u_use_tex").as_ref(), tex.is_some() as i32);
                        gl.bind_texture(glow::TEXTURE_2D, tex.copied());
                        let (flat_color, alpha) = match line {
                            Some(c) => ([c[0], c[1], c[2]], c[3]),
                            None if f.look.mode == DisplayMode::SeeThrough => ([0.0; 3], 0.28),
                            None => ([0.0; 3], base[3].clamp(0.15, 1.0)),
                        };
                        gl.uniform_1_i32(u("u_flat").as_ref(), line.is_some() as i32);
                        gl.uniform_3_f32(u("u_flat_color").as_ref(), flat_color[0], flat_color[1], flat_color[2]);
                        gl.uniform_1_f32(u("u_alpha").as_ref(), alpha);
                        gl.draw_elements(glow::TRIANGLES, part.count as i32, glow::UNSIGNED_INT, part.first as i32 * 4);
                    }
                };

                let mc = f.look.model_color;
                match f.look.mode {
                    DisplayMode::Solid | DisplayMode::Edges => {
                        let translucent = m.materials.iter().any(|(c, _)| c[3] < 0.99) && f.look.file_colors;
                        if translucent {
                            gl.enable(glow::BLEND);
                            gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ZERO, glow::ONE);
                        } else {
                            gl.disable(glow::BLEND);
                        }
                        gl.enable(glow::POLYGON_OFFSET_FILL);
                        gl.polygon_offset(1.0, 1.0);
                        draw_parts(None);
                        gl.disable(glow::POLYGON_OFFSET_FILL);
                        if f.look.mode == DisplayMode::Edges {
                            gl.enable(glow::BLEND);
                            gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ZERO, glow::ONE);
                            gl.depth_mask(false);
                            gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
                            draw_parts(Some([mc[0] * 0.3, mc[1] * 0.3, mc[2] * 0.3, 0.55]));
                            gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
                            gl.depth_mask(true);
                        }
                    }
                    DisplayMode::Wireframe => {
                        gl.enable(glow::BLEND);
                        gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ZERO, glow::ONE);
                        gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
                        let k = if f.dark_backdrop { 1.0 } else { 0.75 };
                        draw_parts(Some([mc[0] * k, mc[1] * k, mc[2] * k, 0.8]));
                        gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
                    }
                    DisplayMode::SeeThrough => {
                        gl.enable(glow::BLEND);
                        gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ZERO, glow::ONE);
                        gl.depth_mask(false);
                        draw_parts(None);
                        gl.depth_mask(true);
                    }
                }
                gl.bind_vertex_array(None);
                gl.bind_texture(glow::TEXTURE_2D, None);
            }

            // Lines: grid (world space) and problem edges (file space).
            gl.enable(glow::BLEND);
            gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ZERO, glow::ONE);
            gl.use_program(Some(line_prog));
            let u = |name: &str| gl.get_uniform_location(line_prog, name);
            gl.uniform_2_f32(u("u_viewport").as_ref(), viewport[0], viewport[1]);
            let plane = section.unwrap_or([0.0; 4]);
            gl.uniform_4_f32(u("u_plane").as_ref(), plane[0], plane[1], plane[2], plane[3]);
            if f.show_grid {
                let key = (f.placement.size[0].to_bits(), f.placement.size[1].to_bits(), f.placement.size[2].to_bits(), f.dark_backdrop);
                if self.grid_key != Some(key) {
                    if let Some(old) = self.grid.take() {
                        delete_lines(gl, old);
                    }
                    self.grid = upload_lines(gl, &grid_segments(f.placement.size, f.dark_backdrop));
                    self.grid_key = Some(key);
                }
                if let Some(g) = &self.grid {
                    gl.depth_mask(false);
                    gl.uniform_matrix_4_f32_slice(u("u_mvp").as_ref(), false, flat(&view_proj));
                    gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, flat(&math::identity()));
                    gl.uniform_1_f32(u("u_width").as_ref(), 1.0 * info.pixels_per_point);
                    gl.uniform_1_f32(u("u_bias").as_ref(), 0.0);
                    gl.uniform_1_i32(u("u_section").as_ref(), 0);
                    gl.bind_vertex_array(Some(g.vao));
                    gl.draw_elements(glow::TRIANGLES, g.count, glow::UNSIGNED_INT, 0);
                    gl.depth_mask(true);
                }
            }
            if f.look.problems
                && let Some(p) = &self.problems
            {
                gl.uniform_matrix_4_f32_slice(u("u_mvp").as_ref(), false, flat(&mvp));
                gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, flat(&model));
                gl.uniform_1_f32(u("u_width").as_ref(), 3.0 * info.pixels_per_point);
                gl.uniform_1_f32(u("u_bias").as_ref(), 0.002);
                gl.uniform_1_i32(u("u_section").as_ref(), section.is_some() as i32);
                gl.bind_vertex_array(Some(p.vao));
                gl.draw_elements(glow::TRIANGLES, p.count, glow::UNSIGNED_INT, 0);
            }
            gl.bind_vertex_array(None);
            gl.disable(glow::DEPTH_TEST);
            gl.color_mask(true, true, true, true);
        }
    }
}

fn flat(m: &Mat4) -> &[f32] {
    m.as_flattened()
}

fn u32_bytes(v: &[u32]) -> &[u8] {
    // SAFETY: u32 has no padding and any byte pattern is a valid u8.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), std::mem::size_of_val(v)) }
}

fn f32_bytes(v: &[f32]) -> &[u8] {
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), std::mem::size_of_val(v)) }
}

unsafe fn upload_lines(gl: &glow::Context, segs: &[(Vec3, Vec3, [f32; 4])]) -> Option<Lines> {
    let (v, idx) = line_quads(segs);
    unsafe {
        let vao = gl.create_vertex_array().ok()?;
        let vbo = gl.create_buffer().ok()?;
        let ebo = gl.create_buffer().ok()?;
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, f32_bytes(&v), glow::STATIC_DRAW);
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
        gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, u32_bytes(&idx), glow::STATIC_DRAW);
        let s = 11 * 4;
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, s, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, s, 12);
        gl.enable_vertex_attrib_array(2);
        gl.vertex_attrib_pointer_f32(2, 1, glow::FLOAT, false, s, 24);
        gl.enable_vertex_attrib_array(3);
        gl.vertex_attrib_pointer_f32(3, 4, glow::FLOAT, false, s, 28);
        gl.bind_vertex_array(None);
        Some(Lines { vao, vbo, ebo, count: idx.len() as i32 })
    }
}

unsafe fn delete_lines(gl: &glow::Context, l: Lines) {
    unsafe {
        gl.delete_vertex_array(l.vao);
        gl.delete_buffer(l.vbo);
        gl.delete_buffer(l.ebo);
    }
}

unsafe fn compile(gl: &glow::Context, vs: &str, fs: &str) -> Result<glow::Program, String> {
    unsafe {
        let program = gl.create_program()?;
        let mut shaders = Vec::new();
        for (kind, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, src);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            shaders.push(shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        for s in shaders {
            gl.detach_shader(program, s);
            gl.delete_shader(s);
        }
        Ok(program)
    }
}

const MESH_VS: &str = r#"#version 330 core
layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec4 a_color;
layout(location = 3) in vec2 a_uv;
uniform mat4 u_mvp;
uniform mat4 u_model;
out vec3 v_world;
out vec3 v_normal;
out vec4 v_color;
out vec2 v_uv;
void main() {
    v_world = (u_model * vec4(a_pos, 1.0)).xyz;
    v_normal = mat3(u_model) * a_normal;
    v_color = a_color;
    v_uv = a_uv;
    gl_Position = u_mvp * vec4(a_pos, 1.0);
}
"#;

/// The same studio lighting as `scene::shade`.
const MESH_FS: &str = r#"#version 330 core
in vec3 v_world;
in vec3 v_normal;
in vec4 v_color;
in vec2 v_uv;
uniform vec3 u_eye;
uniform vec3 u_key;
uniform vec3 u_fill;
uniform vec4 u_base;
uniform int u_use_vcolor;
uniform int u_use_tex;
uniform sampler2D u_tex;
uniform int u_smooth;
uniform vec4 u_plane;
uniform int u_section;
uniform vec3 u_cap;
uniform int u_flat;
uniform vec3 u_flat_color;
uniform float u_alpha;
out vec4 o_color;

vec3 to_linear(vec3 c) {
    return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c));
}
vec3 to_srgb(vec3 c) {
    c = clamp(c, 0.0, 1.0);
    return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c));
}

void main() {
    if (u_section == 1 && dot(u_plane.xyz, v_world) + u_plane.w > 0.0) discard;
    if (u_flat == 1) {
        o_color = vec4(u_flat_color, u_alpha);
        return;
    }
    if (u_section == 1 && !gl_FrontFacing && u_alpha >= 1.0) {
        o_color = vec4(u_cap, 1.0);
        return;
    }
    vec3 face = normalize(cross(dFdx(v_world), dFdy(v_world)));
    vec3 view = normalize(u_eye - v_world);
    vec3 n = u_smooth == 1 ? normalize(v_normal) : face;
    if (dot(n, view) < 0.0) n = -n;
    vec3 albedo = u_base.rgb;
    if (u_use_vcolor == 1) albedo *= to_linear(v_color.rgb);
    if (u_use_tex == 1) albedo *= to_linear(texture(u_tex, v_uv).rgb);
    float key = max(dot(n, u_key), 0.0);
    float fill = max(dot(n, u_fill), 0.0);
    float hemi = 0.5 + 0.5 * n.z;
    float ambient = 0.20 + 0.12 * hemi;
    vec3 h = normalize(u_key + view);
    float spec = pow(max(dot(n, h), 0.0), 48.0) * 0.18;
    float rim = pow(1.0 - max(dot(n, view), 0.0), 3.0) * 0.10;
    vec3 lit = albedo * (ambient + 0.78 * key + 0.25 * fill) + vec3(spec + rim);
    o_color = vec4(to_srgb(lit), u_alpha);
}
"#;

const LINE_VS: &str = r#"#version 330 core
layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec3 a_other;
layout(location = 2) in float a_side;
layout(location = 3) in vec4 a_color;
uniform mat4 u_mvp;
uniform mat4 u_model;
uniform vec2 u_viewport;
uniform float u_width;
uniform float u_bias;
out vec4 v_color;
out vec3 v_world;
void main() {
    vec4 p = u_mvp * vec4(a_pos, 1.0);
    vec4 q = u_mvp * vec4(a_other, 1.0);
    vec2 sp = p.xy / max(p.w, 1e-6) * u_viewport;
    vec2 sq = q.xy / max(q.w, 1e-6) * u_viewport;
    vec2 d = sq - sp;
    d = length(d) > 1e-6 ? normalize(d) : vec2(1.0, 0.0);
    vec2 n = vec2(-d.y, d.x);
    p.xy += n * a_side * u_width / u_viewport * p.w;
    p.z -= u_bias * p.w;
    gl_Position = p;
    v_color = a_color;
    v_world = (u_model * vec4(a_pos, 1.0)).xyz;
}
"#;

const LINE_FS: &str = r#"#version 330 core
in vec4 v_color;
in vec3 v_world;
uniform vec4 u_plane;
uniform int u_section;
out vec4 o_color;
void main() {
    if (u_section == 1 && dot(u_plane.xyz, v_world) + u_plane.w > 0.0) discard;
    o_color = v_color;
}
"#;

/// Adds the paint callback that draws `frame` into `rect`.
pub fn add_callback(ui: &egui::Ui, rect: egui::Rect, renderer: &Shared, frame: Frame) {
    let renderer = renderer.clone();
    let callback = egui_glow::CallbackFn::new(move |info, painter| {
        if let Ok(mut r) = renderer.lock() {
            r.paint(painter.gl(), &frame, &info);
        }
    });
    ui.painter().add(egui::PaintCallback { rect, callback: Arc::new(callback) });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{self, tests::cube};

    #[test]
    fn vertex_data_has_one_record_per_shading_vertex() {
        let m = cube();
        let sh = mesh::shading(&m, 40.0);
        let data = GpuData::build(&m, &sh);
        assert_eq!(data.vertices.len(), sh.source.len() * STRIDE);
        assert_eq!(data.indices.len(), 36);
        assert_eq!(data.parts.len(), 1);
    }

    #[test]
    fn line_quads_make_two_triangles_per_segment() {
        let (v, i) = line_quads(&[([0.0; 3], [1.0, 0.0, 0.0], [1.0; 4])]);
        assert_eq!(v.len(), 44);
        assert_eq!(i, vec![0, 1, 2, 0, 2, 3]);
    }

    #[test]
    fn grid_covers_the_model() {
        let g = grid_segments([100.0, 50.0, 10.0], false);
        let reach = g.iter().map(|s| s.0[0].abs().max(s.1[0].abs())).fold(0.0, f32::max);
        assert!(reach >= 80.0);
    }
}
