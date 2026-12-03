//! Device/PCS transform stages built from ICC tables or matrix/TRC tags.

use moxcms::{ColorProfile, LutStore, LutType, LutWarehouse, ToneReprCurve};

use super::clut::Clut;
use super::curve::Curve;
use super::matrix::{M3, is_identity, mul};
use super::pcs::{D50, Pcs};
use super::{IccError, Space};

#[derive(Clone, Debug)]
enum Stages {
    /// `lut8Type` / `lut16Type`: [matrix, PCS XYZ input only] → input curves → table →
    /// output curves.
    Mft { matrix: Option<M3>, input: Vec<Curve>, clut: Clut, output: Vec<Curve> },
    /// `lutAtoBType`: A curves → table → M curves → matrix → B curves.
    AToB { a: Vec<Curve>, clut: Option<Clut>, m: Vec<Curve>, matrix: Option<(M3, [f64; 3])>, b: Vec<Curve> },
    /// `lutBtoAType`: B curves → matrix → M curves → table → A curves.
    BToA { b: Vec<Curve>, matrix: Option<(M3, [f64; 3])>, m: Vec<Curve>, clut: Option<Clut>, a: Vec<Curve> },
    /// Matrix/TRC model, device → PCS XYZ (colorants as columns).
    Shaper { curves: Vec<Curve>, matrix: M3 },
}

#[derive(Clone, Debug)]
pub(super) struct Pipeline {
    inputs: usize,
    outputs: usize,
    pcs: Pcs,
    stages: Stages,
}

fn apply_curves(curves: &[Curve], v: &mut [f64]) {
    for (c, x) in curves.iter().zip(v.iter_mut()) {
        *x = c.eval(*x);
    }
}

impl Pipeline {
    pub(super) fn from_profile_lut(
        lut: Option<&LutWarehouse>,
        pcs_lab: bool,
        to_pcs: bool,
        space: Space,
    ) -> Result<Option<Self>, IccError> {
        let Some(lut) = lut else { return Ok(None) };
        let pipeline = Self::from_lut(lut, pcs_lab, to_pcs)?;
        let (device_channels, pcs_channels) = if to_pcs {
            (pipeline.inputs, pipeline.outputs)
        } else {
            (pipeline.outputs, pipeline.inputs)
        };
        if device_channels != space.channels() || pcs_channels != 3 {
            return Err(IccError::Unsupported(format!("table with {} inputs and {} outputs", pipeline.inputs, pipeline.outputs)));
        }
        Ok(Some(pipeline))
    }

    pub(super) fn from_shaper(p: &ColorProfile, space: Space) -> Result<Option<Self>, IccError> {
        match space {
            Space::Rgb => {
                let (Some(r), Some(g), Some(b)) = (&p.red_trc, &p.green_trc, &p.blue_trc) else { return Ok(None) };
                let (rc, gc, bc) = (p.red_colorant, p.green_colorant, p.blue_colorant);
                let matrix = [[rc.x, gc.x, bc.x], [rc.y, gc.y, bc.y], [rc.z, gc.z, bc.z]];
                let curves = vec![Curve::from_icc(r)?, Curve::from_icc(g)?, Curve::from_icc(b)?];
                Ok(Some(Pipeline { inputs: 3, outputs: 3, pcs: Pcs::Xyz, stages: Stages::Shaper { curves, matrix } }))
            }
            Space::Gray => {
                let Some(k) = &p.gray_trc else { return Ok(None) };
                let matrix = [[D50[0], 0.0, 0.0], [0.0, D50[1], 0.0], [0.0, 0.0, D50[2]]];
                Ok(Some(Pipeline { inputs: 1, outputs: 3, pcs: Pcs::Xyz, stages: Stages::Shaper { curves: vec![Curve::from_icc(k)?], matrix } }))
            }
            Space::Cmyk => Ok(None),
        }
    }

    pub(super) fn shaper(&self) -> Option<(&[Curve], &M3)> {
        match &self.stages {
            Stages::Shaper { curves, matrix } => Some((curves, matrix)),
            _ => None,
        }
    }

    pub(super) fn to_xyz(&self, device: &[f64]) -> [f64; 3] {
        let out = self.eval(device);
        let xyz = [out[0], out[1], out[2]];
        match self.stages {
            Stages::Shaper { .. } => xyz,
            _ => self.pcs.decode(xyz),
        }
    }

    pub(super) fn device_values(&self, xyz: [f64; 3]) -> [f64; 4] {
        let out = self.eval(&self.pcs.encode(xyz));
        [out[0], out[1], out[2], out[3]]
    }

    fn from_lut(lut: &LutWarehouse, pcs_lab: bool, to_pcs: bool) -> Result<Pipeline, IccError> {
        let trilinear = pcs_lab && !to_pcs;
        match lut {
            LutWarehouse::Lut(l) => {
                let (nin, nout) = (l.num_input_channels as usize, l.num_output_channels as usize);
                let pcs = match (pcs_lab, l.lut_type) {
                    (false, _) => Pcs::Xyz,
                    (true, LutType::Lut16) => Pcs::LabLegacy,
                    (true, _) => Pcs::LabV4,
                };
                let ni = l.num_input_table_entries as usize;
                let no = l.num_output_table_entries as usize;
                let len = |s: &LutStore| match s {
                    LutStore::Store8(v) => v.len(),
                    LutStore::Store16(v) => v.len(),
                };
                if nin == 0 || nout == 0 || len(&l.input_table) < ni * nin || len(&l.output_table) < no * nout {
                    return Err(IccError::Parse("truncated lut tables".into()));
                }
                let input = (0..nin).map(|c| Curve::from_store(&l.input_table, c, ni)).collect();
                let output = (0..nout).map(|c| Curve::from_store(&l.output_table, c, no)).collect();
                let clut = Clut::new(vec![l.num_clut_grid_points as usize; nin], nout, &l.clut_table, trilinear)?;
                // The matrix applies only to XYZ input (PCS side of a PCS → device table).
                let matrix = (!to_pcs && pcs == Pcs::Xyz && !is_identity(&l.matrix.v)).then_some(l.matrix.v);
                Ok(Pipeline { inputs: nin, outputs: nout, pcs, stages: Stages::Mft { matrix, input, clut, output } })
            }
            LutWarehouse::Multidimensional(m) => {
                let (nin, nout) = (m.num_input_channels as usize, m.num_output_channels as usize);
                let pcs = if pcs_lab { Pcs::LabV4 } else { Pcs::Xyz };
                let curves = |v: &[ToneReprCurve]| v.iter().map(Curve::from_icc).collect::<Result<Vec<_>, _>>();
                let (a, b, mc) = (curves(&m.a_curves)?, curves(&m.b_curves)?, curves(&m.m_curves)?);
                if nin > 16 || nout > 16 {
                    return Err(IccError::Unsupported(format!("table with {nin} inputs and {nout} outputs")));
                }
                // The table maps the tag's inputs to its outputs in both directions.
                let clut = match &m.clut {
                    Some(store) => {
                        let grid = m.grid_points[..nin].iter().map(|&g| g as usize).collect();
                        Some(Clut::new(grid, nout, store, trilinear)?)
                    }
                    None if nin == nout => None,
                    None => return Err(IccError::Unsupported("table without CLUT changes the channel count".into())),
                };
                let matrix = (!mc.is_empty() || !is_identity(&m.matrix.v) || m.bias.v.iter().any(|&x| x != 0.0))
                    .then_some((m.matrix.v, m.bias.v));
                let stages = if to_pcs {
                    Stages::AToB { a, clut, m: mc, matrix, b }
                } else {
                    Stages::BToA { b, matrix, m: mc, clut, a }
                };
                Ok(Pipeline { inputs: nin, outputs: nout, pcs, stages })
            }
        }
    }

    /// Evaluates normalised inputs; returns normalised outputs (up to 16 channels).
    fn eval(&self, input: &[f64]) -> [f64; 16] {
        let mut v = [0.0f64; 16];
        v[..self.inputs].copy_from_slice(&input[..self.inputs]);
        let mut out = [0.0f64; 16];
        match &self.stages {
            Stages::Mft { matrix, input: curves_in, clut, output } => {
                if let Some(m) = matrix {
                    let r = mul(m, [v[0], v[1], v[2]]);
                    v[..3].copy_from_slice(&r.map(|c| c.clamp(0.0, 1.0)));
                }
                apply_curves(curves_in, &mut v[..self.inputs]);
                clut.eval(&v[..self.inputs], &mut out);
                apply_curves(output, &mut out[..self.outputs]);
            }
            Stages::AToB { a, clut, m, matrix, b } => {
                apply_curves(a, &mut v[..self.inputs]);
                match clut {
                    Some(c) => c.eval(&v[..self.inputs], &mut out),
                    None => out[..self.inputs].copy_from_slice(&v[..self.inputs]),
                }
                apply_curves(m, &mut out[..3]);
                if let Some((mx, bias)) = matrix {
                    let r = mul(mx, [out[0], out[1], out[2]]);
                    for k in 0..3 {
                        out[k] = (r[k] + bias[k]).clamp(0.0, 1.0);
                    }
                }
                apply_curves(b, &mut out[..3]);
            }
            Stages::BToA { b, matrix, m, clut, a } => {
                apply_curves(b, &mut v[..3]);
                if let Some((mx, bias)) = matrix {
                    let r = mul(mx, [v[0], v[1], v[2]]);
                    for k in 0..3 {
                        v[k] = (r[k] + bias[k]).clamp(0.0, 1.0);
                    }
                }
                apply_curves(m, &mut v[..3]);
                match clut {
                    Some(c) => c.eval(&v[..self.inputs], &mut out),
                    None => out[..self.inputs].copy_from_slice(&v[..self.inputs]),
                }
                apply_curves(a, &mut out[..self.outputs]);
            }
            Stages::Shaper { curves, matrix } => {
                apply_curves(curves, &mut v[..self.inputs]);
                let lin = if self.inputs == 1 { [v[0]; 3] } else { [v[0], v[1], v[2]] };
                let r = mul(matrix, lin);
                // Shaper output is XYZ itself, not an encoding.
                out[..3].copy_from_slice(&r);
            }
        }
        out
    }
}
