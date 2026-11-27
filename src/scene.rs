//! What is on screen besides the mesh itself: where the model stands, how it
//! is drawn and lit. Shared by the live OpenGL view and the snapshot
//! renderer so a saved PNG looks like the window. No egui.

use crate::math::{self, Mat4, Vec3};
use crate::mesh::{self, Mat3, Stats};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub enum DisplayMode {
    #[default]
    Solid,
    Edges,
    Wireframe,
    SeeThrough,
}

pub const DISPLAY_MODES: [DisplayMode; 4] = [DisplayMode::Solid, DisplayMode::Edges, DisplayMode::Wireframe, DisplayMode::SeeThrough];

impl DisplayMode {
    pub fn label(self) -> &'static str {
        match self {
            DisplayMode::Solid => "Solid",
            DisplayMode::Edges => "Edges",
            DisplayMode::Wireframe => "Wire",
            DisplayMode::SeeThrough => "X-ray",
        }
    }
}

/// How the model is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub mode: DisplayMode,
    pub smooth: bool,
    /// sRGB 0 to 1, used when the file has no colours or they are off.
    pub model_color: [f32; 3],
    pub file_colors: bool,
    /// Cut away everything beyond `value` along world axis `axis`.
    pub section: Option<(usize, f32)>,
    /// Highlight open and flipped edges.
    pub problems: bool,
    /// sRGB backdrop; also decides the grid colour.
    pub backdrop: [f32; 3],
}

/// Placement of the model in the world: turned upright, centred over the
/// origin and standing on the ground (z = 0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub orientation: Mat3,
    /// File-unit centre of the bounding box.
    pub centre: Vec3,
    /// World size of the bounding box (file units).
    pub size: Vec3,
}

impl Placement {
    pub fn new(stats: &Stats, orientation: Mat3) -> Self {
        Self { orientation, centre: stats.centre(), size: stats.size_oriented(&orientation) }
    }

    /// File coordinates to world coordinates.
    pub fn model_matrix(&self) -> Mat4 {
        let lift = math::translation([0.0, 0.0, self.size[2] / 2.0]);
        let turn = mesh::mat3_to_mat4(&self.orientation);
        let centre = math::translation(math::scale(self.centre, -1.0));
        math::mul(&lift, &math::mul(&turn, &centre))
    }

    pub fn to_world(&self, p: Vec3) -> Vec3 {
        let q = mesh::mat3_apply(&self.orientation, math::sub(p, self.centre));
        [q[0], q[1], q[2] + self.size[2] / 2.0]
    }

    /// World point to file coordinates.
    pub fn to_model(&self, p: Vec3) -> Vec3 {
        let q = [p[0], p[1], p[2] - self.size[2] / 2.0];
        math::add(mesh::mat3_apply(&mesh::mat3_transpose(&self.orientation), q), self.centre)
    }

    /// Centre of the world bounding box.
    pub fn world_centre(&self) -> Vec3 {
        [0.0, 0.0, self.size[2] / 2.0]
    }

    pub fn radius(&self) -> f32 {
        (math::length(self.size) / 2.0).max(1e-4)
    }

    /// World range of the box along `axis`.
    pub fn range(&self, axis: usize) -> (f32, f32) {
        if axis == 2 { (0.0, self.size[2]) } else { (-self.size[axis] / 2.0, self.size[axis] / 2.0) }
    }
}

/// The two studio lights, fixed to the camera: a key light from the upper
/// left and a weaker fill from the right. Returns world directions.
pub fn lights(right: Vec3, up: Vec3, toward_eye: Vec3) -> [Vec3; 2] {
    let key = math::normalize(math::add(
        math::add(math::scale(right, -0.4), math::scale(up, 0.85)),
        math::scale(toward_eye, 0.5),
    ));
    let fill = math::normalize(math::add(
        math::add(math::scale(right, 0.7), math::scale(up, -0.1)),
        math::scale(toward_eye, 0.5),
    ));
    [key, fill]
}

pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub fn linear_to_srgb(c: f32) -> f32 {
    crate::formats::linear_to_srgb(c)
}

/// The studio lighting, the same formula as the live view's shader.
/// `albedo` is linear; `n` faces the viewer; returns linear colour.
pub fn shade(albedo: [f32; 3], n: Vec3, view: Vec3, lights: &[Vec3; 2]) -> [f32; 3] {
    let key = math::dot(n, lights[0]).max(0.0);
    let fill = math::dot(n, lights[1]).max(0.0);
    // Sky above, floor bounce below.
    let hemi = 0.5 + 0.5 * n[2];
    let ambient = 0.20 + 0.12 * hemi;
    let h = math::normalize(math::add(lights[0], view));
    let spec = math::dot(n, h).max(0.0).powf(48.0) * 0.18;
    let rim = (1.0 - math::dot(n, view).max(0.0)).powf(3.0) * 0.10;
    let diffuse = ambient + 0.78 * key + 0.25 * fill;
    [
        albedo[0] * diffuse + spec + rim,
        albedo[1] * diffuse + spec + rim,
        albedo[2] * diffuse + spec + rim,
    ]
}

/// Colour of the cut face in a cross-section (sRGB).
pub fn section_color(model: [f32; 3]) -> [f32; 3] {
    [model[0] * 0.55, model[1] * 0.55, model[2] * 0.55]
}

pub const OPEN_EDGE_COLOR: [f32; 3] = [0.90, 0.16, 0.13];
pub const FLIP_EDGE_COLOR: [f32; 3] = [0.98, 0.62, 0.05];

/// Spacing of the ground grid for a model of world `size`: 1, 2 or 5 times
/// a power of ten, about a tenth of the model's footprint.
pub fn grid_step(size: Vec3) -> f32 {
    let span = size[0].max(size[1]).max(1e-6);
    let raw = span / 8.0;
    let p = 10f32.powf(raw.log10().floor());
    let m = raw / p;
    let k = if m < 1.5 {
        1.0
    } else if m < 3.5 {
        2.0
    } else if m < 7.5 {
        5.0
    } else {
        10.0
    };
    k * p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_stands_the_model_on_the_ground() {
        let stats = Stats { triangles: 0, vertices: 0, min: [10.0, 10.0, 10.0], max: [12.0, 14.0, 16.0], volume: 0.0, area: 0.0 };
        let p = Placement::new(&stats, mesh::IDENTITY3);
        let low = p.to_world([10.0, 10.0, 10.0]);
        assert_eq!(low, [-1.0, -2.0, 0.0]);
        let m = p.model_matrix();
        assert_eq!(math::transform_point(&m, [12.0, 14.0, 16.0]), [1.0, 2.0, 6.0]);
        let back = p.to_model([1.0, 2.0, 6.0]);
        assert_eq!(back, [12.0, 14.0, 16.0]);
        // Y-up: the file's Y becomes the height.
        let p = Placement::new(&stats, mesh::default_orientation(true));
        assert_eq!(p.size, [2.0, 6.0, 4.0]);
    }

    #[test]
    fn grid_steps_are_round_numbers() {
        assert_eq!(grid_step([80.0, 40.0, 1.0]), 10.0);
        assert_eq!(grid_step([16.0, 4.0, 1.0]), 2.0);
        assert!((grid_step([0.4, 0.1, 1.0]) - 0.05).abs() < 1e-6);
    }

    #[test]
    fn light_from_the_front_is_brighter() {
        let l = lights([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]);
        let lit = shade([0.5; 3], [0.0, -1.0, 0.0], [0.0, -1.0, 0.0], &l);
        let side = shade([0.5; 3], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0], &l);
        assert!(lit[0] > side[0]);
    }
}
