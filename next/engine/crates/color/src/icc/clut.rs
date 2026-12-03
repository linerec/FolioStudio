//! Interpolation on a multidimensional colour table.

use moxcms::LutStore;

use super::IccError;

/// A multidimensional table (first input varies slowest), values normalised to [0, 1].
#[derive(Clone, Debug)]
pub(super) struct Clut {
    grid: Vec<usize>,
    strides: Vec<usize>,
    outputs: usize,
    data: Vec<f64>,
    /// Multilinear instead of tetrahedral interpolation.
    trilinear: bool,
}

impl Clut {
    pub(super) fn new(grid: Vec<usize>, outputs: usize, store: &LutStore, trilinear: bool) -> Result<Clut, IccError> {
        if grid.is_empty() || grid.contains(&0) || outputs == 0 {
            return Err(IccError::Parse("empty colour table".into()));
        }
        let mut strides = vec![outputs; grid.len()];
        for i in (0..grid.len() - 1).rev() {
            strides[i] = strides[i + 1] * grid[i + 1];
        }
        let len = strides[0] * grid[0];
        let data: Vec<f64> = match store {
            LutStore::Store8(v) => v.iter().take(len).map(|&x| x as f64 / 255.0).collect(),
            LutStore::Store16(v) => v.iter().take(len).map(|&x| x as f64 / 65535.0).collect(),
        };
        if data.len() < len {
            return Err(IccError::Parse("colour table shorter than its grid".into()));
        }
        Ok(Clut { grid, strides, outputs, data, trilinear })
    }

    /// Cell index and fraction of input `x` on axis `d`.
    fn cell(&self, d: usize, x: f64) -> (usize, f64) {
        let g = self.grid[d];
        if g < 2 {
            return (0, 0.0);
        }
        let p = x.clamp(0.0, 1.0) * (g - 1) as f64;
        let i = (p.floor() as usize).min(g - 2);
        (i, p - i as f64)
    }

    /// Tetrahedral interpolation over three axes from `base`: walk from the cell's first
    /// corner to its opposite one along the axes in decreasing fraction order.
    fn tetra(&self, base: usize, axes: [usize; 3], x: [f64; 3], out: &mut [f64]) {
        let mut idx = [(0usize, 0.0f64, 0usize); 3];
        let mut offset = base;
        for k in 0..3 {
            let d = axes[k];
            let (i, f) = self.cell(d, x[k]);
            offset += i * self.strides[d];
            let step = if self.grid[d] < 2 { 0 } else { self.strides[d] };
            idx[k] = (step, f, d);
        }
        idx.sort_by(|a, b| b.1.total_cmp(&a.1));
        let n = self.outputs;
        let v0 = offset;
        let v1 = v0 + idx[0].0;
        let v2 = v1 + idx[1].0;
        let v3 = v2 + idx[2].0;
        let (f0, f1, f2) = (idx[0].1, idx[1].1, idx[2].1);
        let d = &self.data;
        for o in 0..n {
            let (c0, c1, c2, c3) = (d[v0 + o], d[v1 + o], d[v2 + o], d[v3 + o]);
            out[o] = c0 + f0 * (c1 - c0) + f1 * (c2 - c1) + f2 * (c3 - c2);
        }
    }

    pub(super) fn eval(&self, x: &[f64], out: &mut [f64]) {
        if self.trilinear {
            return self.multilinear(x, out);
        }
        match self.grid.len() {
            3 => self.tetra(0, [0, 1, 2], [x[0], x[1], x[2]], out),
            4 => {
                let (i, f) = self.cell(0, x[0]);
                let base = i * self.strides[0];
                self.tetra(base, [1, 2, 3], [x[1], x[2], x[3]], out);
                if f > 0.0 && self.grid[0] >= 2 {
                    let mut hi = [0.0f64; 16];
                    self.tetra(base + self.strides[0], [1, 2, 3], [x[1], x[2], x[3]], &mut hi);
                    for (o, h) in out.iter_mut().zip(&hi).take(self.outputs) {
                        *o += f * (h - *o);
                    }
                }
            }
            _ => self.multilinear(x, out),
        }
    }

    /// Multilinear interpolation (1, 2 or more than 4 inputs).
    fn multilinear(&self, x: &[f64], out: &mut [f64]) {
        let dims = self.grid.len().min(16);
        let mut cells = [(0usize, 0.0f64); 16];
        for (d, c) in cells.iter_mut().enumerate().take(dims) {
            *c = self.cell(d, x[d]);
        }
        let cells = &cells[..dims];
        out[..self.outputs].fill(0.0);
        for corner in 0..(1usize << dims) {
            let mut w = 1.0;
            let mut offset = 0;
            for (d, &(i, f)) in cells.iter().enumerate() {
                let up = corner >> (dims - 1 - d) & 1 == 1;
                if up && self.grid[d] < 2 {
                    w = 0.0;
                    break;
                }
                w *= if up { f } else { 1.0 - f };
                offset += (i + up as usize) * self.strides[d];
            }
            if w == 0.0 {
                continue;
            }
            for (o, v) in out[..self.outputs].iter_mut().zip(&self.data[offset..offset + self.outputs]) {
                *o += w * v;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_colour_tables_return_errors() {
        let empty = LutStore::Store16(vec![]);
        for (grid, outputs) in [(vec![], 1), (vec![0], 1), (vec![2], 0), (vec![2, 2, 2], 3)] {
            assert!(Clut::new(grid, outputs, &empty, false).is_err());
        }
        assert!(Clut::new(vec![2, 2, 2], 3, &LutStore::Store8(vec![0; 23]), false).is_err());
    }

    #[test]
    fn tetrahedral_is_exact_on_a_linear_table() {
        // 3 inputs, 2 grid points, output = (x + 2y + 3z) / 6.
        let mut data = Vec::new();
        for x in 0..2 {
            for y in 0..2 {
                for z in 0..2 {
                    data.push(((x + 2 * y + 3 * z) as f64 / 6.0 * 65535.0).round() as u16);
                }
            }
        }
        let clut = Clut::new(vec![2, 2, 2], 1, &LutStore::Store16(data), false).unwrap();
        let mut out = [0.0; 16];
        clut.eval(&[0.3, 0.7, 0.1], &mut out);
        assert!((out[0] - (0.3 + 1.4 + 0.3) / 6.0).abs() < 1e-4, "{}", out[0]);
    }
}
