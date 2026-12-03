//! Tone reproduction curves and interpolation between samples.

use moxcms::{LutStore, ToneReprCurve};

use super::IccError;

#[derive(Clone, Debug)]
pub(super) enum Curve {
    Identity,
    Gamma(f64),
    /// Samples spanning [0, 1], values normalised to [0, 1].
    Table(Vec<f64>),
    /// ICC parametricCurveType parameters g, a, b, c, d, e, f (absent ones per type).
    Param(Vec<f64>),
}

impl Curve {
    pub(super) fn from_icc(c: &ToneReprCurve) -> Result<Curve, IccError> {
        Ok(match c {
            ToneReprCurve::Lut(t) if t.is_empty() => Curve::Identity,
            ToneReprCurve::Lut(t) if t.len() == 1 => Curve::Gamma(t[0] as f64 / 256.0),
            ToneReprCurve::Lut(t) => Curve::Table(t.iter().map(|&v| v as f64 / 65535.0).collect()),
            ToneReprCurve::Parametric(p) if matches!(p.len(), 1 | 3 | 4 | 5 | 7) => Curve::Param(p.iter().map(|&v| v as f64).collect()),
            ToneReprCurve::Parametric(p) => return Err(IccError::Unsupported(format!("parametric curve with {} parameters", p.len()))),
        })
    }

    pub(super) fn from_store(store: &LutStore, channel: usize, entries: usize) -> Curve {
        let t: Vec<f64> = match store {
            LutStore::Store8(v) => v[channel * entries..(channel + 1) * entries].iter().map(|&x| x as f64 / 255.0).collect(),
            LutStore::Store16(v) => v[channel * entries..(channel + 1) * entries].iter().map(|&x| x as f64 / 65535.0).collect(),
        };
        Curve::Table(t)
    }

    /// The curve at `x` (clamped to [0, 1]).
    pub(super) fn eval(&self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Curve::Identity => x,
            Curve::Gamma(g) => x.powf(*g),
            Curve::Table(t) => interp1(t, x),
            Curve::Param(p) => {
                let pw = |v: f64| v.max(0.0).powf(p[0]);
                match p.len() {
                    1 => pw(x),
                    3 => {
                        let (a, b) = (p[1], p[2]);
                        if x >= -b / a { pw(a * x + b) } else { 0.0 }
                    }
                    4 => {
                        let (a, b, c) = (p[1], p[2], p[3]);
                        if x >= -b / a { pw(a * x + b) + c } else { c }
                    }
                    5 => {
                        let (a, b, c, d) = (p[1], p[2], p[3], p[4]);
                        if x >= d { pw(a * x + b) } else { c * x }
                    }
                    _ => {
                        let (a, b, c, d, e, f) = (p[1], p[2], p[3], p[4], p[5], p[6]);
                        if x >= d { pw(a * x + b) + e } else { c * x + f }
                    }
                }
            }
        }
    }

    pub(super) fn inverse(&self, value: f64) -> f64 {
        let (mut lo, mut hi) = (0.0f64, 1.0f64);
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if self.eval(mid) < value { lo = mid } else { hi = mid }
        }
        0.5 * (lo + hi)
    }
}

/// Linear interpolation in samples spanning [0, 1].
fn interp1(t: &[f64], x: f64) -> f64 {
    match t.len() {
        0 => x,
        1 => t[0],
        n => {
            let p = x.clamp(0.0, 1.0) * (n - 1) as f64;
            let i = (p.floor() as usize).min(n - 2);
            let f = p - i as f64;
            t[i] + (t[i + 1] - t[i]) * f
        }
    }
}
