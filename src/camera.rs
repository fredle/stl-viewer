//! The orbit camera: a target point, two angles and a distance, in the
//! viewer's Z-up world. Shared by the live view and the snapshot renderer.
//! No egui.

use crate::math::{self, Mat4, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewPreset {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
    Iso,
}

pub const PRESETS: [ViewPreset; 7] = [
    ViewPreset::Iso,
    ViewPreset::Front,
    ViewPreset::Back,
    ViewPreset::Left,
    ViewPreset::Right,
    ViewPreset::Top,
    ViewPreset::Bottom,
];

impl ViewPreset {
    pub fn label(self) -> &'static str {
        match self {
            ViewPreset::Front => "Front",
            ViewPreset::Back => "Back",
            ViewPreset::Left => "Left",
            ViewPreset::Right => "Right",
            ViewPreset::Top => "Top",
            ViewPreset::Bottom => "Bottom",
            ViewPreset::Iso => "3D",
        }
    }

    /// (yaw, pitch) in radians.
    fn angles(self) -> (f32, f32) {
        use std::f32::consts::FRAC_PI_2;
        match self {
            ViewPreset::Front => (-FRAC_PI_2, 0.0),
            ViewPreset::Back => (FRAC_PI_2, 0.0),
            ViewPreset::Left => (std::f32::consts::PI, 0.0),
            ViewPreset::Right => (0.0, 0.0),
            ViewPreset::Top => (-FRAC_PI_2, FRAC_PI_2),
            ViewPreset::Bottom => (-FRAC_PI_2, -FRAC_PI_2),
            ViewPreset::Iso => (-std::f32::consts::FRAC_PI_4 - 0.35, 0.52),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub target: Vec3,
    /// Angle about Z of the direction from target to eye.
    pub yaw: f32,
    /// Height angle of that direction, -90 to 90 degrees.
    pub pitch: f32,
    pub distance: f32,
    /// Vertical field of view, radians.
    pub fov_y: f32,
}

impl Default for Camera {
    fn default() -> Self {
        let (yaw, pitch) = ViewPreset::Iso.angles();
        Self { target: [0.0; 3], yaw, pitch, distance: 100.0, fov_y: 30f32.to_radians() }
    }
}

impl Camera {
    /// Unit vector from the target to the eye.
    pub fn direction(&self) -> Vec3 {
        let (cp, sp) = (self.pitch.cos(), self.pitch.sin());
        [cp * self.yaw.cos(), cp * self.yaw.sin(), sp]
    }

    /// The screen's up, perpendicular to the view even looking straight down.
    pub fn up(&self) -> Vec3 {
        let sp = self.pitch.sin();
        [-sp * self.yaw.cos(), -sp * self.yaw.sin(), self.pitch.cos()]
    }

    pub fn right(&self) -> Vec3 {
        math::normalize(math::cross(math::scale(self.direction(), -1.0), self.up()))
    }

    pub fn eye(&self) -> Vec3 {
        math::add(self.target, math::scale(self.direction(), self.distance))
    }

    pub fn view(&self) -> Mat4 {
        math::look_at(self.eye(), self.target, self.up())
    }

    /// Near and far planes that hold a scene of `radius` around the origin.
    pub fn clip_range(&self, scene_radius: f32) -> (f32, f32) {
        let reach = math::length(self.eye()) + scene_radius * 3.0;
        let near = (self.distance - scene_radius * 3.0).max(self.distance * 0.01).max(1e-4);
        (near, reach.max(near * 2.0))
    }

    pub fn projection(&self, aspect: f32, scene_radius: f32) -> Mat4 {
        let (near, far) = self.clip_range(scene_radius);
        math::perspective(self.fov_y, aspect.max(1e-3), near, far)
    }

    pub fn view_projection(&self, aspect: f32, scene_radius: f32) -> Mat4 {
        math::mul(&self.projection(aspect, scene_radius), &self.view())
    }

    /// Looks at a sphere so it fills the view with a little room around it.
    pub fn fit(&mut self, centre: Vec3, radius: f32, aspect: f32) {
        self.target = centre;
        let half_v = self.fov_y / 2.0;
        let half_h = (half_v.tan() * aspect.max(0.2)).atan();
        let half = half_v.min(half_h);
        self.distance = radius.max(1e-4) / half.sin() * 1.08;
    }

    /// Looks at a box from the current angle, as close as keeps all eight
    /// corners in view with a margin.
    pub fn fit_box(&mut self, min: Vec3, max: Vec3, aspect: f32) {
        let centre = math::scale(math::add(min, max), 0.5);
        self.target = centre;
        let (dir, right, up) = (self.direction(), self.right(), self.up());
        let tan_v = (self.fov_y / 2.0).tan() * 0.86;
        let tan_h = tan_v * aspect.max(0.2);
        let mut distance: f32 = 1e-4;
        for i in 0..8 {
            let corner = [
                if i & 1 == 0 { min[0] } else { max[0] },
                if i & 2 == 0 { min[1] } else { max[1] },
                if i & 4 == 0 { min[2] } else { max[2] },
            ];
            let d = math::sub(corner, centre);
            let toward = math::dot(d, dir);
            distance = distance
                .max(toward + math::dot(d, right).abs() / tan_h)
                .max(toward + math::dot(d, up).abs() / tan_v);
        }
        let radius = math::length(math::sub(max, min)) / 2.0;
        self.distance = distance.max(radius * 1.05);
    }

    /// Which side of a section plane on `axis` is cut away: the side facing
    /// the eye, so the cut shows the inside. +1 removes larger values.
    pub fn section_side(&self, axis: usize) -> f32 {
        if self.direction()[axis] >= 0.0 { 1.0 } else { -1.0 }
    }

    pub fn set_preset(&mut self, preset: ViewPreset) {
        (self.yaw, self.pitch) = preset.angles();
    }

    /// Turns by a mouse drag in pixels.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.008;
        self.pitch = (self.pitch + dy * 0.008).clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
    }

    /// Slides the view by a drag in pixels, in a viewport `height` pixels tall.
    pub fn pan(&mut self, dx: f32, dy: f32, height: f32) {
        let per_pixel = 2.0 * self.distance * (self.fov_y / 2.0).tan() / height.max(1.0);
        let shift = math::add(math::scale(self.right(), -dx * per_pixel), math::scale(self.up(), dy * per_pixel));
        self.target = math::add(self.target, shift);
    }

    /// Moves closer (`factor` < 1) or further away.
    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).clamp(1e-4, 1e7);
    }

    /// Makes `point` the centre of rotation without moving the eye.
    pub fn set_pivot(&mut self, point: Vec3) {
        let eye = self.eye();
        let d = math::sub(eye, point);
        let dist = math::length(d);
        if dist < 1e-6 {
            return;
        }
        let dir = math::scale(d, 1.0 / dist);
        self.target = point;
        self.distance = dist;
        self.pitch = dir[2].clamp(-1.0, 1.0).asin();
        self.yaw = dir[1].atan2(dir[0]);
    }

    /// The ray through a point of the viewport, given in -1 to 1 (y up).
    pub fn ray(&self, ndc_x: f32, ndc_y: f32, aspect: f32) -> (Vec3, Vec3) {
        let t = (self.fov_y / 2.0).tan();
        let forward = math::scale(self.direction(), -1.0);
        let dir = math::add(
            forward,
            math::add(math::scale(self.right(), ndc_x * t * aspect), math::scale(self.up(), ndc_y * t)),
        );
        (self.eye(), math::normalize(dir))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4)
    }

    #[test]
    fn presets_look_from_the_named_side() {
        let mut c = Camera { distance: 10.0, ..Default::default() };
        c.set_preset(ViewPreset::Front);
        assert!(close(c.eye(), [0.0, -10.0, 0.0]), "{:?}", c.eye());
        assert!(close(c.up(), [0.0, 0.0, 1.0]));
        c.set_preset(ViewPreset::Top);
        assert!(close(c.eye(), [0.0, 0.0, 10.0]));
        // Looking down, the back of the model is at the top of the screen.
        assert!(close(c.up(), [0.0, 1.0, 0.0]), "{:?}", c.up());
        c.set_preset(ViewPreset::Right);
        assert!(close(c.eye(), [10.0, 0.0, 0.0]));
    }

    #[test]
    fn centre_ray_points_at_target() {
        let c = Camera { target: [1.0, 2.0, 3.0], ..Default::default() };
        let (o, d) = c.ray(0.0, 0.0, 1.5);
        let to_target = math::normalize(math::sub(c.target, o));
        assert!(close(d, to_target));
    }

    #[test]
    fn pivot_keeps_the_eye_still() {
        let mut c = Camera::default();
        let eye = c.eye();
        c.set_pivot([5.0, -3.0, 2.0]);
        assert!(close(c.eye(), eye), "{:?} {:?}", c.eye(), eye);
        assert_eq!(c.target, [5.0, -3.0, 2.0]);
    }

    #[test]
    fn fit_shows_the_whole_sphere() {
        let mut c = Camera::default();
        c.fit([0.0; 3], 10.0, 1.0);
        let half = c.fov_y / 2.0;
        assert!(c.distance * half.sin() > 10.0);
        assert!(c.distance < 60.0);
    }

    #[test]
    fn pan_moves_target_sideways() {
        let mut c = Camera::default();
        c.set_preset(ViewPreset::Front);
        c.pan(-100.0, 0.0, 500.0);
        assert!(c.target[0] > 0.0 && c.target[1].abs() < 1e-4);
    }
}
