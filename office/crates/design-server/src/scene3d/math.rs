//! Minimal pure-Rust 3D vector & 4×4 matrix math for camera projection and lighting.

use serde::{Deserialize, Serialize};
use std::ops::{Add, Mul, Neg, Sub};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0, z: 0.0 };
    pub const ONE: Self = Self { x: 1.0, y: 1.0, z: 1.0 };
    pub const UP: Self = Self { x: 0.0, y: 1.0, z: 0.0 };

    #[inline]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    #[inline]
    pub fn from_arr(a: [f32; 3]) -> Self {
        Self::new(a[0], a[1], a[2])
    }

    #[inline]
    pub fn to_arr(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    #[inline]
    pub fn dot(self, rhs: Self) -> f32 {
        self.x * rhs.x + self.y * rhs.y + self.z * rhs.z
    }

    #[inline]
    pub fn cross(self, rhs: Self) -> Self {
        Self::new(
            self.y * rhs.z - self.z * rhs.y,
            self.z * rhs.x - self.x * rhs.z,
            self.x * rhs.y - self.y * rhs.x,
        )
    }

    #[inline]
    pub fn len_sq(self) -> f32 {
        self.dot(self)
    }

    #[inline]
    pub fn len(self) -> f32 {
        self.len_sq().sqrt()
    }

    #[inline]
    pub fn normalize(self) -> Self {
        let l = self.len();
        if l > 1e-6 {
            Self::new(self.x / l, self.y / l, self.z / l)
        } else {
            Self::new(0.0, 1.0, 0.0)
        }
    }

    #[inline]
    pub fn lerp(self, rhs: Self, t: f32) -> Self {
        Self::new(
            self.x + (rhs.x - self.x) * t,
            self.y + (rhs.y - self.y) * t,
            self.z + (rhs.z - self.z) * t,
        )
    }

    #[inline]
    pub fn min(self, rhs: Self) -> Self {
        Self::new(self.x.min(rhs.x), self.y.min(rhs.y), self.z.min(rhs.z))
    }

    #[inline]
    pub fn max(self, rhs: Self) -> Self {
        Self::new(self.x.max(rhs.x), self.y.max(rhs.y), self.z.max(rhs.z))
    }
}

impl Add for Vec3 {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y, self.z + rhs.z)
    }
}

impl Sub for Vec3 {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }
}

impl Mul<f32> for Vec3 {
    type Output = Self;
    #[inline]
    fn mul(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }
}

impl Neg for Vec3 {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

/// Column-major 4×4 matrix (`m[col * 4 + row]`).
#[derive(Debug, Clone, Copy)]
pub struct Mat4 {
    pub m: [f32; 16],
}

impl Mat4 {
    pub const IDENTITY: Self = Self {
        m: [
            1.0, 0.0, 0.0, 0.0,
            0.0, 1.0, 0.0, 0.0,
            0.0, 0.0, 1.0, 0.0,
            0.0, 0.0, 0.0, 1.0,
        ],
    };

    #[inline]
    pub fn mul_mat(&self, rhs: &Self) -> Self {
        let mut out = [0.0f32; 16];
        for col in 0..4 {
            for row in 0..4 {
                out[col * 4 + row] = self.m[row] * rhs.m[col * 4]
                    + self.m[4 + row] * rhs.m[col * 4 + 1]
                    + self.m[8 + row] * rhs.m[col * 4 + 2]
                    + self.m[12 + row] * rhs.m[col * 4 + 3];
            }
        }
        Self { m: out }
    }

    pub fn translate(t: Vec3) -> Self {
        let mut mat = Self::IDENTITY;
        mat.m[12] = t.x;
        mat.m[13] = t.y;
        mat.m[14] = t.z;
        mat
    }

    pub fn scale(s: Vec3) -> Self {
        let mut mat = Self::IDENTITY;
        mat.m[0] = s.x;
        mat.m[5] = s.y;
        mat.m[10] = s.z;
        mat
    }

    pub fn rotate_x(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        let mut mat = Self::IDENTITY;
        mat.m[5] = c;
        mat.m[6] = s;
        mat.m[9] = -s;
        mat.m[10] = c;
        mat
    }

    pub fn rotate_y(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        let mut mat = Self::IDENTITY;
        mat.m[0] = c;
        mat.m[2] = -s;
        mat.m[8] = s;
        mat.m[10] = c;
        mat
    }

    pub fn rotate_z(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        let mut mat = Self::IDENTITY;
        mat.m[0] = c;
        mat.m[1] = s;
        mat.m[4] = -s;
        mat.m[5] = c;
        mat
    }

    /// Compose `T * Ry * Rx * Rz * S` (Euler degrees `[rx, ry, rz]`).
    pub fn from_trs(pos: Vec3, rot_deg: [f32; 3], scale: Vec3) -> Self {
        let t = Self::translate(pos);
        let ry = Self::rotate_y(rot_deg[1].to_radians());
        let rx = Self::rotate_x(rot_deg[0].to_radians());
        let rz = Self::rotate_z(rot_deg[2].to_radians());
        let s = Self::scale(scale);
        t.mul_mat(&ry).mul_mat(&rx).mul_mat(&rz).mul_mat(&s)
    }

    /// Right-handed look-at view matrix (camera looks along `-Z`).
    pub fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Self {
        let f = (target - eye).normalize();
        let mut r = f.cross(up);
        if r.len_sq() < 1e-6 {
            r = f.cross(Vec3::new(0.0, 0.0, 1.0));
        }
        r = r.normalize();
        let u = r.cross(f);
        Self {
            m: [
                r.x, u.x, -f.x, 0.0,
                r.y, u.y, -f.y, 0.0,
                r.z, u.z, -f.z, 0.0,
                -r.dot(eye), -u.dot(eye), f.dot(eye), 1.0,
            ],
        }
    }

    /// Right-handed perspective projection (`z_ndc ∈ [0, 1]`).
    pub fn perspective(fov_y_deg: f32, aspect: f32, near: f32, far: f32) -> Self {
        let f = 1.0 / (fov_y_deg.clamp(5.0, 140.0).to_radians() * 0.5).tan();
        let aspect = aspect.max(0.05);
        let nf = 1.0 / (near - far);
        Self {
            m: [
                f / aspect, 0.0, 0.0, 0.0,
                0.0, f, 0.0, 0.0,
                0.0, 0.0, far * nf, -1.0,
                0.0, 0.0, far * near * nf, 0.0,
            ],
        }
    }

    /// Right-handed orthographic projection (`z_ndc ∈ [0, 1]`) for directional shadow maps.
    pub fn ortho(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Self {
        let rl = 1.0 / (right - left);
        let tb = 1.0 / (top - bottom);
        let fn_ = 1.0 / (far - near);
        Self {
            m: [
                2.0 * rl, 0.0, 0.0, 0.0,
                0.0, 2.0 * tb, 0.0, 0.0,
                0.0, 0.0, -fn_, 0.0,
                -(right + left) * rl, -(top + bottom) * tb, -near * fn_, 1.0,
            ],
        }
    }

    #[inline]
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        let x = self.m[0] * p.x + self.m[4] * p.y + self.m[8] * p.z + self.m[12];
        let y = self.m[1] * p.x + self.m[5] * p.y + self.m[9] * p.z + self.m[13];
        let z = self.m[2] * p.x + self.m[6] * p.y + self.m[10] * p.z + self.m[14];
        Vec3::new(x, y, z)
    }

    #[inline]
    pub fn transform_dir(&self, v: Vec3) -> Vec3 {
        let x = self.m[0] * v.x + self.m[4] * v.y + self.m[8] * v.z;
        let y = self.m[1] * v.x + self.m[5] * v.y + self.m[9] * v.z;
        let z = self.m[2] * v.x + self.m[6] * v.y + self.m[10] * v.z;
        Vec3::new(x, y, z)
    }

    /// Project a 3D point into clip/NDC space: returns `Some((ndc_x, ndc_y, ndc_z, clip_w))`
    /// if in front of the camera (`clip_w > 1e-4`).
    #[inline]
    pub fn project(&self, p: Vec3) -> Option<[f32; 4]> {
        let x = self.m[0] * p.x + self.m[4] * p.y + self.m[8] * p.z + self.m[12];
        let y = self.m[1] * p.x + self.m[5] * p.y + self.m[9] * p.z + self.m[13];
        let z = self.m[2] * p.x + self.m[6] * p.y + self.m[10] * p.z + self.m[14];
        let w = self.m[3] * p.x + self.m[7] * p.y + self.m[11] * p.z + self.m[15];
        if w <= 1e-4 {
            return None;
        }
        let inv = 1.0 / w;
        Some([x * inv, y * inv, z * inv, w])
    }
}
