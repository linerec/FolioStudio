//! ICC profile evaluation in f64: device ↔ PCS (relative colorimetric), black point
//! compensation and the display encoding (sRGB).
//!
//! Profiles are parsed by moxcms (tags, LUT and curve data); evaluation is ours, because
//! moxcms resamples CMYK pipelines on a coarse grid and has no black point compensation.
//! The conventions follow ICC.1 and LittleCMS 2, the engine the reference PDF renderer
//! (MuPDF) uses:
//!
//! - Tag choice per intent: A2B1/B2A1 for relative colorimetric, falling back to the
//!   A2B0/B2A0 default and then to the matrix/TRC model.
//! - Multidimensional tables: tetrahedral interpolation for three inputs; for four inputs
//!   linear in the first channel between two tetrahedral evaluations of the other three.
//!   PCS → device tables of Lab-based profiles interpolate trilinearly (Lab is not
//!   uniform enough for tetrahedra; LittleCMS does the same).
//! - PCS Lab encoding: legacy 16-bit (L 0xFF00 = 100) in `lut16Type`, ICC v4 in `lut8Type`
//!   and `lutAtoBType`/`lutBtoAType`; PCS XYZ is u1Fixed15 (0x8000 = 1.0).
//! - Black point compensation (ISO 18619, Adobe's published algorithm): see
//!   [`source_black_point`], [`destination_black_point`] and [`Bpc`].
//! - Display: sRGB IEC 61966-2.1 primaries and D65 white adapted to the D50 PCS with the
//!   Bradford transform, as LittleCMS builds its sRGB profile.

mod black_point;
mod clut;
mod curve;
mod matrix;
mod pcs;
mod pipeline;
mod srgb;

pub use black_point::{Bpc, destination_black_point, source_black_point};
pub use pcs::{D50, lab_to_xyz, xyz_to_lab};
pub use srgb::{Srgb, srgb_decode, srgb_encode};

use matrix::{invert3, mul};
use moxcms::{ColorProfile, DataColorSpace, ProfileClass};
use pipeline::Pipeline;
use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Intent {
    Perceptual,
    #[default]
    Relative,
    Saturation,
    Absolute,
}

impl Intent {
    pub fn from_name(name: &str) -> Self {
        match name {
            "Perceptual" => Self::Perceptual,
            "Saturation" => Self::Saturation,
            "AbsoluteColorimetric" => Self::Absolute,
            _ => Self::Relative,
        }
    }
}

/// Why a profile cannot be used for display conversion.
#[derive(Debug, Clone, PartialEq)]
pub enum IccError {
    /// Not a well-formed ICC profile.
    Parse(String),
    /// A well-formed profile this converter does not handle (named here).
    Unsupported(String),
}

impl fmt::Display for IccError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IccError::Parse(m) => write!(f, "not a usable ICC profile ({m})"),
            IccError::Unsupported(m) => write!(f, "unsupported profile: {m}"),
        }
    }
}

impl std::error::Error for IccError {}

/// Device colour space of a profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    Gray,
    Rgb,
    Cmyk,
}

impl Space {
    pub fn channels(self) -> usize {
        match self {
            Space::Gray => 1,
            Space::Rgb => 3,
            Space::Cmyk => 4,
        }
    }
}

/// An RGB matrix/TRC model: per-channel linearisation of the 8-bit levels and the matrix
/// from linear RGB to PCS XYZ.
#[derive(Clone, Debug)]
pub struct MatrixShaper {
    pub lin: [[f64; 256]; 3],
    pub matrix: [[f64; 3]; 3],
}

/// A device profile prepared for evaluation.
#[derive(Clone, Debug)]
pub struct Profile {
    pub space: Space,
    output_class: bool,
    /// A2B1 (or A2B0, or matrix/TRC): device → PCS, relative colorimetric.
    to_pcs: Pipeline,
    /// B2A0: PCS → device, perceptual (black point detection only).
    from_pcs_perceptual: Option<Pipeline>,
    /// B2A1 (or B2A0): PCS → device, relative colorimetric.
    from_pcs: Option<Pipeline>,
    /// Whether the profile has a B2A1 table (Adobe's destination black point needs one).
    has_b2a1: bool,
    absolute_white: Option<[f64; 3]>,
}

impl Profile {
    pub fn parse(bytes: &[u8]) -> Result<Profile, IccError> {
        Self::parse_with_intent(bytes, Intent::Relative)
    }

    pub fn parse_with_intent(bytes: &[u8], intent: Intent) -> Result<Profile, IccError> {
        let p = ColorProfile::new_from_slice(bytes).map_err(|e| IccError::Parse(format!("{e:?}")))?;
        Profile::from_moxcms(&p, intent)
    }

    fn from_moxcms(p: &ColorProfile, intent: Intent) -> Result<Profile, IccError> {
        let space = match p.color_space {
            DataColorSpace::Cmyk => Space::Cmyk,
            DataColorSpace::Rgb => Space::Rgb,
            DataColorSpace::Gray => Space::Gray,
            other => return Err(IccError::Unsupported(format!("colour space {other:?}"))),
        };
        let pcs_lab = match p.pcs {
            DataColorSpace::Lab => true,
            DataColorSpace::Xyz => false,
            other => return Err(IccError::Unsupported(format!("connection space {other:?}"))),
        };
        if !matches!(p.profile_class, ProfileClass::InputDevice | ProfileClass::DisplayDevice | ProfileClass::OutputDevice | ProfileClass::ColorSpace) {
            return Err(IccError::Unsupported(format!("profile class {:?}", p.profile_class)));
        }
        let lut = |tag, to_pcs| Pipeline::from_profile_lut(tag, pcs_lab, to_pcs, space);
        let a2b0 = lut(p.lut_a_to_b_perceptual.as_ref(), true)?;
        let a2b1 = lut(p.lut_a_to_b_colorimetric.as_ref(), true)?;
        let b2a0 = lut(p.lut_b_to_a_perceptual.as_ref(), false)?;
        let b2a1 = lut(p.lut_b_to_a_colorimetric.as_ref(), false)?;
        let a2b2 = lut(p.lut_a_to_b_saturation.as_ref(), true)?;
        let b2a2 = lut(p.lut_b_to_a_saturation.as_ref(), false)?;
        let selected_a = match intent {
            Intent::Perceptual => a2b0.or(a2b1),
            Intent::Saturation => a2b2.or(a2b0).or(a2b1),
            _ => a2b1.or(a2b0),
        };
        let to_pcs = match selected_a {
            Some(pl) => pl,
            None => Pipeline::from_shaper(p, space)?.ok_or_else(|| IccError::Unsupported("no device-to-PCS table or matrix/TRC model".into()))?,
        };
        let has_b2a1 = b2a1.is_some();
        let from_pcs = match intent {
            Intent::Perceptual => b2a0.clone().or(b2a1),
            Intent::Saturation => b2a2.or_else(|| b2a0.clone()).or(b2a1),
            _ => b2a1.or_else(|| b2a0.clone()),
        };
        Ok(Profile {
            space,
            output_class: p.profile_class == ProfileClass::OutputDevice,
            to_pcs,
            from_pcs_perceptual: b2a0,
            from_pcs,
            has_b2a1,
            absolute_white: if intent == Intent::Absolute && p.profile_class == ProfileClass::OutputDevice { p.media_white_point.map(|w| [w.x, w.y, w.z]) } else { None },
        })
    }

    /// Device values (0–1, CMYK as ink) → PCS XYZ with the selected rendering intent.
    pub fn to_xyz(&self, device: &[f64]) -> [f64; 3] {
        let xyz = self.to_pcs.to_xyz(device);
        self.absolute_white.map_or(xyz, |w| std::array::from_fn(|i| xyz[i] * w[i] / D50[i]))
    }

    /// PCS XYZ → device values with the selected intent; `None` without a PCS → device table.
    pub fn from_xyz(&self, xyz: [f64; 3]) -> Option<[f64; 4]> {
        let pl = self.from_pcs.as_ref()?;
        let xyz = self.absolute_white.map_or(xyz, |w| std::array::from_fn(|i| xyz[i] * D50[i] / w[i]));
        Some(pl.device_values(xyz))
    }

    pub fn can_convert_from_pcs(&self) -> bool {
        self.from_pcs.is_some()
    }

    /// PCS XYZ → device values (0–1) of an RGB matrix/TRC profile: the inverse of the matrix, then the inverse of each curve
    /// (found by bisection; out-of-range linear values are clipped first). `None` for other profiles.
    pub fn from_xyz_shaper(&self, xyz: [f64; 3]) -> Option<[f64; 3]> {
        let (curves, matrix) = self.to_pcs.shaper()?;
        if self.space != Space::Rgb || curves.len() != 3 {
            return None;
        }
        let inv = invert3(matrix)?;
        let lin = mul(&inv, xyz).map(|v| v.clamp(0.0, 1.0));
        Some([0, 1, 2].map(|c| curves[c].inverse(lin[c])))
    }

    /// PCS XYZ → device value (0–1) of a gray profile: through its PCS → device table when it has one, else the luminance relative
    /// to the PCS white, clipped, through the inverse of the curve (bisection). `None` for other profiles.
    pub fn from_xyz_gray(&self, xyz: [f64; 3]) -> Option<f64> {
        if self.space != Space::Gray {
            return None;
        }
        if let Some(pl) = &self.from_pcs {
            return Some(pl.device_values(xyz)[0]);
        }
        let (curves, _) = self.to_pcs.shaper()?;
        if curves.len() != 1 {
            return None;
        }
        let y = (xyz[1] / D50[1]).clamp(0.0, 1.0);
        Some(curves[0].inverse(y))
    }

    /// For an RGB matrix/TRC profile: each channel's 8-bit levels linearised, and the
    /// matrix from linear RGB to PCS XYZ (colorants as columns).
    pub fn matrix_shaper(&self) -> Option<MatrixShaper> {
        let (curves, matrix) = self.to_pcs.shaper()?;
        if self.space != Space::Rgb || curves.len() != 3 {
            return None;
        }
        let lin = std::array::from_fn(|c| std::array::from_fn(|v| curves[c].eval(v as f64 / 255.0)));
        Some(MatrixShaper { lin, matrix: *matrix })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_profiles_return_errors() {
        for len in 0..=132 {
            assert!(Profile::parse(&vec![0; len]).is_err(), "zero ICC header of length {len}");
        }
    }

    #[test]
    fn lab_round_trip_and_white() {
        let xyz = lab_to_xyz([50.0, 20.0, -30.0]);
        let lab = xyz_to_lab(xyz);
        assert!((lab[0] - 50.0).abs() < 1e-9 && (lab[1] - 20.0).abs() < 1e-9 && (lab[2] + 30.0).abs() < 1e-9);
        let s = Srgb::new();
        assert_eq!(s.from_xyz8(D50), [255, 255, 255]);
        assert_eq!(s.from_xyz8([0.0; 3]), [0, 0, 0]);
        let w = s.to_xyz([1.0; 3]);
        assert!((0..3).all(|k| (w[k] - D50[k]).abs() < 1e-6), "{w:?}");
    }
}
