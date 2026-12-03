//! Profile connection space encodings and D50 Lab/XYZ conversion.

/// PCS white (D50) as LittleCMS and ICC.1 use it.
pub const D50: [f64; 3] = [0.9642, 1.0, 0.8249];

/// How a table encodes the PCS side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pcs {
    /// Lab, legacy 16-bit encoding of `lut16Type`.
    LabLegacy,
    /// Lab, ICC v4 encoding (and the 8-bit encoding, which is the same).
    LabV4,
    /// XYZ, u1Fixed15.
    Xyz,
}

const XYZ_SCALE: f64 = 65535.0 / 32768.0;

impl Pcs {
    pub(super) fn decode(self, v: [f64; 3]) -> [f64; 3] {
        match self {
            Pcs::Xyz => v.map(|c| c * XYZ_SCALE),
            Pcs::LabLegacy => {
                let s = 65535.0 / 65280.0;
                lab_to_xyz([v[0] * s * 100.0, v[1] * 65535.0 / 256.0 - 128.0, v[2] * 65535.0 / 256.0 - 128.0])
            }
            Pcs::LabV4 => lab_to_xyz([v[0] * 100.0, v[1] * 255.0 - 128.0, v[2] * 255.0 - 128.0]),
        }
    }

    pub(super) fn encode(self, xyz: [f64; 3]) -> [f64; 3] {
        let v = match self {
            Pcs::Xyz => xyz.map(|c| c / XYZ_SCALE),
            Pcs::LabLegacy => {
                let [l, a, b] = xyz_to_lab(xyz);
                [l / 100.0 * 65280.0 / 65535.0, (a + 128.0) * 256.0 / 65535.0, (b + 128.0) * 256.0 / 65535.0]
            }
            Pcs::LabV4 => {
                let [l, a, b] = xyz_to_lab(xyz);
                [l / 100.0, (a + 128.0) / 255.0, (b + 128.0) / 255.0]
            }
        };
        v.map(|c| c.clamp(0.0, 1.0))
    }
}

/// CIE L*a*b* (D50) → XYZ (D50, white Y = 1).
pub fn lab_to_xyz(lab: [f64; 3]) -> [f64; 3] {
    let [l, a, b] = lab;
    let fy = (l + 16.0) / 116.0;
    let inv = |t: f64| {
        let d = 6.0 / 29.0;
        if t > d { t * t * t } else { 3.0 * d * d * (t - 4.0 / 29.0) }
    };
    [inv(fy + a / 500.0) * D50[0], inv(fy) * D50[1], inv(fy - b / 200.0) * D50[2]]
}

/// XYZ (D50) → CIE L*a*b* (D50).
pub fn xyz_to_lab(xyz: [f64; 3]) -> [f64; 3] {
    let f = |t: f64| {
        let d = 6.0 / 29.0;
        if t > d * d * d { t.cbrt() } else { t / (3.0 * d * d) + 4.0 / 29.0 }
    };
    let (fx, fy, fz) = (f(xyz[0] / D50[0]), f(xyz[1] / D50[1]), f(xyz[2] / D50[2]));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}
