//! The sRGB display space and its transfer functions.

use super::matrix::{M3, mul, solve3};
use super::pcs::D50;

/// sRGB (IEC 61966-2.1) as the display space: D65 primaries adapted to D50 with Bradford.
#[derive(Clone, Copy, Debug)]
pub struct Srgb {
    to_xyz: M3,
    from_xyz: M3,
}

fn inverse(m: &M3) -> Option<M3> {
    let mut out = [[0.0; 3]; 3];
    for c in 0..3 {
        let mut e = [0.0; 3];
        e[c] = 1.0;
        let col = solve3(*m, e)?;
        for r in 0..3 {
            out[r][c] = col[r];
        }
    }
    Some(out)
}

fn matmul(a: &M3, b: &M3) -> M3 {
    let mut out = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = (0..3).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    out
}

impl Default for Srgb {
    fn default() -> Self {
        Srgb::new()
    }
}

impl Srgb {
    pub fn new() -> Srgb {
        // Primaries and white (x, y).
        let (r, g, b, w) = ((0.64, 0.33), (0.30, 0.60), (0.15, 0.06), (0.3127, 0.3290));
        let prim: M3 = [[r.0, g.0, b.0], [r.1, g.1, b.1], [1.0 - r.0 - r.1, 1.0 - g.0 - g.1, 1.0 - b.0 - b.1]];
        let white = [w.0 / w.1, 1.0, (1.0 - w.0 - w.1) / w.1];
        let coef = mul(&inverse(&prim).expect("sRGB primaries"), white);
        let rgb_xyz: M3 = [0, 1, 2].map(|row| [0, 1, 2].map(|c| prim[row][c] * coef[c]));
        // Bradford adaptation D65 → D50.
        let brad: M3 = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];
        let (cs, cd) = (mul(&brad, white), mul(&brad, D50));
        let diag: M3 = [[cd[0] / cs[0], 0.0, 0.0], [0.0, cd[1] / cs[1], 0.0], [0.0, 0.0, cd[2] / cs[2]]];
        let adapt = matmul(&inverse(&brad).expect("Bradford"), &matmul(&diag, &brad));
        let to_xyz = matmul(&adapt, &rgb_xyz);
        Srgb { to_xyz, from_xyz: inverse(&to_xyz).expect("sRGB matrix") }
    }

    /// Display RGB (0–1) → XYZ (D50).
    pub fn to_xyz(&self, rgb: [f64; 3]) -> [f64; 3] {
        mul(&self.to_xyz, rgb.map(srgb_decode))
    }

    /// XYZ (D50) → linear display RGB, not clipped.
    pub fn linear_from_xyz(&self, xyz: [f64; 3]) -> [f64; 3] {
        mul(&self.from_xyz, xyz)
    }

    /// XYZ (D50) → display RGB (0–1), clipped to the gamut.
    pub fn from_xyz(&self, xyz: [f64; 3]) -> [f64; 3] {
        mul(&self.from_xyz, xyz).map(|c| srgb_encode(c.clamp(0.0, 1.0)))
    }

    /// XYZ (D50) → 8-bit display RGB.
    pub fn from_xyz8(&self, xyz: [f64; 3]) -> [u8; 3] {
        self.from_xyz(xyz).map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8)
    }
}

pub fn srgb_decode(v: f64) -> f64 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

pub fn srgb_encode(l: f64) -> f64 {
    if l <= 0.0031308 { 12.92 * l } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
}
