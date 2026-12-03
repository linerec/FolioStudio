//! Source and destination black point detection and XYZ compensation.

use super::matrix::solve3;
use super::pcs::{D50, lab_to_xyz, xyz_to_lab};
use super::{Profile, Space};

/// L* clipped to [0, 50], neutral → XYZ.
fn neutral_black(l: f64) -> [f64; 3] {
    lab_to_xyz([l, 0.0, 0.0])
}

/// Black point of a profile used as the source of a relative colorimetric conversion.
///
/// A CMYK output profile: PCS black (L* 0) through the perceptual PCS → device table and
/// back through the colorimetric device → PCS table, made neutral, L* at most 50 (this
/// discounts ink limiting). Other profiles: the darkest colorant (RGB 0, CMYK 100 % of
/// each ink, gray 0) through the colorimetric table, made neutral; L* outside 0–50 → 0.
pub fn source_black_point(p: &Profile) -> [f64; 3] {
    if p.space == Space::Cmyk && p.output_class {
        let Some(perceptual) = &p.from_pcs_perceptual else { return [0.0; 3] };
        let device = perceptual.device_values([0.0; 3]);
        let lab = xyz_to_lab(p.to_xyz(&device));
        return neutral_black(lab[0].min(50.0));
    }
    let dark: &[f64] = match p.space {
        Space::Gray | Space::Rgb => &[0.0, 0.0, 0.0],
        Space::Cmyk => &[1.0, 1.0, 1.0, 1.0],
    };
    let l = xyz_to_lab(p.to_xyz(dark))[0];
    neutral_black(if (0.0..=50.0).contains(&l) { l } else { 0.0 })
}

/// Black point of a profile used as the destination of a relative colorimetric conversion
/// (Adobe's algorithm, ISO 18619 annex): a table-based gray, RGB or CMYK profile is
/// probed with an L* ramp through PCS → device → PCS. When the round trip is nearly
/// straight above the shadows, the source black point is used; otherwise the shadow
/// section (normalised output 0.1–0.5) is fitted with a least-squares quadratic whose
/// root is the black point L*. Other profiles use their source black point.
pub fn destination_black_point(p: &Profile) -> [f64; 3] {
    let Some(b2a) = p.from_pcs.as_ref().filter(|_| p.has_b2a1) else { return source_black_point(p) };
    let initial = xyz_to_lab(source_black_point(p));
    let (a0, b0) = (initial[1].clamp(-50.0, 50.0), initial[2].clamp(-50.0, 50.0));
    let mut input = [0.0f64; 256];
    let mut output = [0.0f64; 256];
    for l in 0..256 {
        let lab = [l as f64 * 100.0 / 255.0, a0, b0];
        let device = b2a.device_values(lab_to_xyz(lab));
        input[l] = lab[0];
        output[l] = xyz_to_lab(p.to_xyz(&device))[0];
    }
    for l in (1..255).rev() {
        output[l] = output[l].min(output[l + 1]);
    }
    if output[0] >= output[255] {
        return [0.0; 3];
    }
    let (min_l, max_l) = (output[0], output[255]);
    let straight = (0..256).all(|l| input[l] <= min_l + 0.2 * (max_l - min_l) || (input[l] - output[l]).abs() < 4.0);
    if straight {
        return lab_to_xyz(initial);
    }
    let (mut xs, mut ys) = (Vec::new(), Vec::new());
    for l in 0..256 {
        let y = (output[l] - min_l) / (max_l - min_l);
        if (0.1..0.5).contains(&y) {
            xs.push(input[l]);
            ys.push(y);
        }
    }
    if xs.len() < 3 {
        return [0.0; 3];
    }
    let l = quadratic_root(&xs, &ys).max(0.0);
    lab_to_xyz([l, initial[1], initial[2]])
}

/// Least-squares fit y = a·x² + b·x + c; the root (−b + √(b² − 4ac)) / 2a clamped to 0–50
/// (−c/b for a straight line), 0 when there is none.
fn quadratic_root(x: &[f64], y: &[f64]) -> f64 {
    let n = x.len() as f64;
    let (mut sx, mut sx2, mut sx3, mut sx4, mut sy, mut syx, mut syx2) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for (&xi, &yi) in x.iter().zip(y) {
        sx += xi;
        sx2 += xi * xi;
        sx3 += xi * xi * xi;
        sx4 += xi * xi * xi * xi;
        sy += yi;
        syx += yi * xi;
        syx2 += yi * xi * xi;
    }
    let Some([c, b, a]) = solve3([[n, sx, sx2], [sx, sx2, sx3], [sx2, sx3, sx4]], [sy, syx, syx2]) else { return 0.0 };
    if a.abs() < 1e-10 {
        if b.abs() < 1e-10 {
            return 0.0;
        }
        return (-c / b).clamp(0.0, 50.0);
    }
    let d = b * b - 4.0 * a * c;
    if d <= 0.0 {
        return 0.0;
    }
    ((-b + d.sqrt()) / (2.0 * a)).clamp(0.0, 50.0)
}

/// Black point compensation: a linear scaling in XYZ that maps the source black point to
/// the destination one and keeps the PCS white.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bpc {
    scale: [f64; 3],
    offset: [f64; 3],
}

impl Bpc {
    pub const NONE: Bpc = Bpc { scale: [1.0; 3], offset: [0.0; 3] };

    pub fn new(src: [f64; 3], dst: [f64; 3]) -> Bpc {
        if src == dst {
            return Bpc::NONE;
        }
        let mut b = Bpc::NONE;
        for k in 0..3 {
            let t = src[k] - D50[k];
            b.scale[k] = (dst[k] - D50[k]) / t;
            b.offset[k] = -D50[k] * (dst[k] - src[k]) / t;
        }
        b
    }

    #[inline]
    pub fn apply(&self, xyz: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|k| xyz[k] * self.scale[k] + self.offset[k])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bpc_maps_black_and_keeps_white() {
        let src = neutral_black(20.0);
        let b = Bpc::new(src, [0.0; 3]);
        let o = b.apply(src);
        assert!(o.iter().all(|v| v.abs() < 1e-12), "{o:?}");
        let w = b.apply(D50);
        assert!((0..3).all(|k| (w[k] - D50[k]).abs() < 1e-12));
    }

    #[test]
    fn quadratic_root_of_a_known_curve() {
        // y = (x² − 100) / 1000: roots at ±10, the larger one is the black point.
        let xs: Vec<f64> = (12..30).map(|v| v as f64).collect();
        let ys: Vec<f64> = xs.iter().map(|x| (x * x - 100.0) / 1000.0).collect();
        assert!((quadratic_root(&xs, &ys) - 10.0).abs() < 1e-6);
    }
}
