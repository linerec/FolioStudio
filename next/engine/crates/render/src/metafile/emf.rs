//! Reads EMF drawing records and maps them to the shared SVG output.

mod bitmap;
mod geometry;
mod record;
mod text;

use super::{
    Converted, M, Obj, Out, State, brush_of, colorref, content, f32le, i32le, pen_of, select, stock, svg_text,
};

pub(super) fn emf(bytes: &[u8]) -> Result<Converted, String> {
    let r = |at| i32le(bytes, at).map(f64::from).ok_or("EMF: short header");
    let (fl, ft, fr, fb) = (r(24)?, r(28)?, r(32)?, r(36)?);
    let (dev_w, dev_h) = (r(72)?, r(76)?);
    let (mm_w, mm_h) = (r(80)?, r(84)?);
    if dev_w <= 0.0 || dev_h <= 0.0 || mm_w <= 0.0 || mm_h <= 0.0 || fr <= fl || fb <= ft {
        return Err("EMF: empty frame or device size".into());
    }
    // device units per mm; the frame (0.01 mm) in device units is the picture
    let (px_mm_x, px_mm_y) = (dev_w / mm_w, dev_h / mm_h);
    let view = [
        fl / 100.0 * px_mm_x,
        ft / 100.0 * px_mm_y,
        (fr - fl) / 100.0 * px_mm_x,
        (fb - ft) / 100.0 * px_mm_y,
    ];
    let size = [(fr - fl) / 100.0 * 72.0 / 25.4, (fb - ft) / 100.0 * 72.0 / 25.4];
    let mut out = Out::new(px_mm_x / 100.0);
    let mut state = State::new();
    let mut stack = Vec::new();
    let mut objects: std::collections::HashMap<u32, Obj> = Default::default();
    for record in record::records(bytes) {
        let kind = record.kind;
        match kind {
            14 => break,
            9 => state.win_ext = record.pair(0),
            10 => state.win_org = record.pair(0),
            11 => state.vp_ext = record.pair(0),
            12 => state.vp_org = record.pair(0),
            17 => {
                let mode = record.unsigned(0);
                if !(matches!(state.mode, 2 | 3) && matches!(mode, 2 | 3)) {
                    state.mode = mode;
                    out.metric = metric(mode, px_mm_x);
                }
            }
            19 => state.evenodd = record.unsigned(0) != 2,
            33 => stack.push((state, out.metric)),
            34 => {
                let n = record.signed(0) as i64;
                let keep = if n < 0 { stack.len() as i64 + n } else { n - 1 };
                if keep >= 0 && (keep as usize) < stack.len() {
                    (state, out.metric) = stack[keep as usize];
                    stack.truncate(keep as usize);
                }
            }
            35 | 36 => state.world = world_transform(record, state.world),
            37 => {
                let i = record.unsigned(0);
                let o = if i & 0x8000_0000 != 0 {
                    stock(i)
                } else {
                    objects.get(&i).copied()
                };
                if let Some(o) = o {
                    select(&mut state, o);
                }
            }
            38 => {
                objects.insert(
                    record.unsigned(0),
                    Obj::Pen(pen_of(record.unsigned(1), record.signed(2), record.unsigned(4))),
                );
            }
            39 => {
                let (brush, hatched) = brush_of(record.unsigned(1), record.unsigned(2));
                if hatched {
                    out.skip("hatch/pattern brush");
                }
                objects.insert(record.unsigned(0), Obj::Brush(brush));
            }
            95 => {
                // EXTCREATEPEN: ihPen, offBmi, cbBmi, offBits, cbBits, then style, width, brush style, colour
                objects.insert(
                    record.unsigned(0),
                    Obj::Pen(pen_of(
                        record.unsigned(5),
                        f64::from(record.unsigned(6)),
                        record.unsigned(8),
                    )),
                );
            }
            40 => {
                objects.remove(&record.unsigned(0));
            }
            27 => geometry::move_to(record, &mut state, &mut out),
            54 => geometry::line_to(record, &mut state, &mut out),
            42..=44 => geometry::shape(record, &state, &mut out),
            2..=6 | 85..=89 => geometry::poly(record, &mut state, &mut out),
            7 | 8 | 90 | 91 => geometry::multi_poly(record, &state, &mut out),
            59 => out.path = Some(String::new()),
            60 => {}
            61 => {
                if let Some(path) = out.path.as_mut() {
                    path.push('Z');
                }
            }
            62..=64 => {
                if let Some(d) = out.path.take() {
                    out.draw(&state, &d, kind != 64, kind != 62);
                }
            }
            68 => out.path = None,
            // text: EXTCREATEFONTINDIRECTW, SETTEXTCOLOR, SETTEXTALIGN, SETBKMODE, SETBKCOLOR, EXTTEXTOUTA/W
            82 => {
                out.fonts.push(content::Font::emf(record.payload(), 4));
                objects.insert(record.unsigned(0), Obj::Font(out.fonts.len() - 1));
            }
            24 => state.text_color = colorref(record.unsigned(0)),
            22 => state.text_align = record.unsigned(0),
            18 => state.bk_mode = record.unsigned(0),
            25 => state.bk_color = colorref(record.unsigned(0)),
            83 | 84 => text::draw(record, &mut state, &mut out),
            96 | 97 | 108 => out.skip("text (poly or small text out)"),
            80 | 81 => bitmap::dib(record, &state, &mut out),
            76 | 77 | 114 => bitmap::blit(record, &state, &mut out),
            115 | 78 | 79 => out.skip("bitmap (transparent, mask or parallelogram blit)"),
            67 | 75 | 30 | 29 | 26 => out.skip("clipping"),
            _ => {}
        }
    }
    let skipped = out.skipped.into_iter().collect();
    Ok(Converted {
        svg: svg_text(&out.shapes, view, size),
        size,
        skipped,
    })
}

fn world_transform(record: record::Record<'_>, previous: M) -> M {
    let p = record.payload();
    let matrix = M([
        f32le(p, 0).unwrap_or(1.0),
        f32le(p, 4).unwrap_or(0.0),
        f32le(p, 8).unwrap_or(0.0),
        f32le(p, 12).unwrap_or(1.0),
        f32le(p, 16).unwrap_or(0.0),
        f32le(p, 20).unwrap_or(0.0),
    ]);
    if record.kind == 35 {
        return matrix;
    }
    match record.unsigned(6) {
        1 => M::ID,
        2 => matrix.then(&previous),
        3 => previous.then(&matrix),
        _ => matrix,
    }
}

fn metric(mode: u32, px_mm_x: f64) -> f64 {
    match mode {
        2 => px_mm_x / 10.0,          // 0.1 mm
        3 => px_mm_x / 100.0,         // 0.01 mm
        4 => px_mm_x * 25.4 / 100.0,  // 0.01 inch
        5 => px_mm_x * 25.4 / 1000.0, // 0.001 inch
        6 => px_mm_x * 25.4 / 1440.0, // twips
        _ => 1.0,
    }
}
