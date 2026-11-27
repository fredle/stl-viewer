//! Small vector and matrix maths for the viewer: no egui, no GL, so the mesh
//! code, the snapshot renderer and a future thumbnail DLL can share it.
//! Matrices are column-major `[[f32; 4]; 4]` (`m[column][row]`), as OpenGL
//! expects them.

pub type Vec3 = [f32; 3];
pub type Mat4 = [[f32; 4]; 4];

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn length(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}

pub fn normalize(a: Vec3) -> Vec3 {
    let l = length(a);
    if l > 1e-20 { scale(a, 1.0 / l) } else { [0.0, 0.0, 1.0] }
}

pub fn identity() -> Mat4 {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

pub fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut out = [[0.0f32; 4]; 4];
    for c in 0..4 {
        for r in 0..4 {
            out[c][r] = (0..4).map(|k| a[k][r] * b[c][k]).sum();
        }
    }
    out
}

/// `m * (p, 1)`, returning the homogeneous result.
pub fn transform4(m: &Mat4, p: Vec3) -> [f32; 4] {
    let mut out = [0.0f32; 4];
    for (r, o) in out.iter_mut().enumerate() {
        *o = m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r];
    }
    out
}

/// `m * (p, 1)` for an affine matrix.
pub fn transform_point(m: &Mat4, p: Vec3) -> Vec3 {
    let v = transform4(m, p);
    [v[0], v[1], v[2]]
}

/// `m * (v, 0)`: a direction, ignoring translation.
pub fn transform_dir(m: &Mat4, v: Vec3) -> Vec3 {
    [
        m[0][0] * v[0] + m[1][0] * v[1] + m[2][0] * v[2],
        m[0][1] * v[0] + m[1][1] * v[1] + m[2][1] * v[2],
        m[0][2] * v[0] + m[1][2] * v[1] + m[2][2] * v[2],
    ]
}

pub fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fov_y / 2.0).tan();
    let nf = 1.0 / (near - far);
    [
        [f / aspect, 0.0, 0.0, 0.0],
        [0.0, f, 0.0, 0.0],
        [0.0, 0.0, (far + near) * nf, -1.0],
        [0.0, 0.0, 2.0 * far * near * nf, 0.0],
    ]
}

pub fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Mat4 {
    let f = normalize(sub(target, eye));
    let s = normalize(cross(f, up));
    let u = cross(s, f);
    [
        [s[0], u[0], -f[0], 0.0],
        [s[1], u[1], -f[1], 0.0],
        [s[2], u[2], -f[2], 0.0],
        [-dot(s, eye), -dot(u, eye), dot(f, eye), 1.0],
    ]
}

/// A 3x3 rotation (or any linear map) as a 4x4 matrix.
pub fn from_mat3(m: &[[f32; 3]; 3]) -> Mat4 {
    [
        [m[0][0], m[0][1], m[0][2], 0.0],
        [m[1][0], m[1][1], m[1][2], 0.0],
        [m[2][0], m[2][1], m[2][2], 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

pub fn translation(t: Vec3) -> Mat4 {
    let mut m = identity();
    m[3][0] = t[0];
    m[3][1] = t[1];
    m[3][2] = t[2];
    m
}

/// Ray / triangle intersection (Moller-Trumbore). Returns the distance along
/// the ray, hitting either side.
pub fn ray_triangle(origin: Vec3, dir: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let e1 = sub(b, a);
    let e2 = sub(c, a);
    let p = cross(dir, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let t0 = sub(origin, a);
    let u = dot(t0, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(t0, e1);
    let v = dot(dir, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = dot(e2, q) * inv;
    (t > 0.0).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_at_puts_the_target_in_front() {
        let view = look_at([0.0, -10.0, 0.0], [0.0; 3], [0.0, 0.0, 1.0]);
        let p = transform_point(&view, [0.0; 3]);
        assert!((p[2] + 10.0).abs() < 1e-5, "{p:?}");
        let up = transform_point(&view, [0.0, 0.0, 1.0]);
        assert!(up[1] > 0.9);
    }

    #[test]
    fn perspective_maps_near_and_far_to_clip_range() {
        let proj = perspective(1.0, 1.0, 1.0, 100.0);
        let near = transform4(&proj, [0.0, 0.0, -1.0]);
        let far = transform4(&proj, [0.0, 0.0, -100.0]);
        assert!((near[2] / near[3] + 1.0).abs() < 1e-5);
        assert!((far[2] / far[3] - 1.0).abs() < 1e-4);
    }

    #[test]
    fn ray_hits_triangle() {
        let t = ray_triangle([0.2, 0.2, 5.0], [0.0, 0.0, -1.0], [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert!((t.unwrap() - 5.0).abs() < 1e-5);
        assert!(ray_triangle([2.0, 2.0, 5.0], [0.0, 0.0, -1.0], [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]).is_none());
    }

    #[test]
    fn matrix_product_composes() {
        let m = mul(&translation([1.0, 2.0, 3.0]), &translation([1.0, 0.0, 0.0]));
        assert_eq!(transform_point(&m, [0.0; 3]), [2.0, 2.0, 3.0]);
    }
}
