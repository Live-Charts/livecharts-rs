//! An SKPath's geometry as Skia stores it (verbs, points, conic weights) and SkParsePath::FromSVGString, ported from
//! the oracle's recording shim (oracle/Shim/SkiaSharp.Recording/Path/PathGeometry.cs, itself a port of Skia m88's
//! SkPath.cpp and SkParsePath.cpp; BSD 3-Clause, NOTICE). LiveCharts reads one thing back from an SVG path: its tight
//! bounds (`SKPath.GetTightBounds`, [`crate::pathops`]), which fit the path to its geometry's box. The drawing itself
//! is the path data's text, which the painter parses again (spec/BUFFER.md, the `Svg` verb).
//!
//! The arithmetic is the shim's: the same float and double steps in the same order, so the bounds are bit-identical
//! (conformance/tightbounds.tsv checks it).

/// An SVG path as LiveCharts draws it (SKPath.ParseSvgPathData, then GetTightBounds in Svg.Draw): the recorder's
/// path data (the `Svg` verb with the text) and the tight bounds, both computed once.
///
/// Immutable once parsed and holds no scene ids: a series' GeometrySvg is parsed once and `Rc`-shared with the
/// visuals it gives the path to (each VariableSVGPathGeometry parses its own SKPath in C#: the same value).
#[derive(Debug)]
pub struct SvgPath {
    pub text: String,
    /// The recorder's path data: `Svg`, the UTF-16 length, the UTF-16 units.
    pub commands: Vec<f32>,
    /// SKPath.GetTightBounds (left, top, right, bottom); empty when it fails, as SKRect.Empty.
    pub bounds: [f32; 4],
}

impl SvgPath {
    /// SKPath.ParseSvgPathData: None for invalid path data (C# gets a null path and draws nothing).
    pub fn parse(text: &str) -> Option<SvgPath> {
        let g = parse_svg(text)?;
        let (bounds, _) = crate::pathops::tight_bounds(&g);
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut commands = Vec::with_capacity(units.len() + 2);
        commands.push(crate::recorder::verb::SVG);
        commands.push(units.len() as f32);
        commands.extend(units.iter().map(|&u| u as f32));
        Some(SvgPath { text: text.to_string(), commands, bounds })
    }
}

/// SKPathVerb, as the shim keeps them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verb {
    Move,
    Line,
    Quad,
    Conic,
    Cubic,
    Close,
}

/// An SKPoint.
pub type Pt = (f32, f32);

/// The geometry of an SKPath (PathGeometry.cs).
#[derive(Clone, Default, Debug)]
pub struct PathGeometry {
    pub verbs: Vec<Verb>,
    pub points: Vec<Pt>,
    pub weights: Vec<f32>,
    /// `_lastMoveToIndex`: the index of the contour's move point, or its complement after a close (`~0` when empty).
    last_move_to_index: i32,
}

impl PathGeometry {
    pub fn new() -> PathGeometry {
        PathGeometry { verbs: Vec::new(), points: Vec::new(), weights: Vec::new(), last_move_to_index: !0 }
    }

    fn last_point(&self) -> Option<Pt> {
        self.points.last().copied()
    }

    fn set_last_point(&mut self, x: f32, y: f32) {
        match self.points.last_mut() {
            None => self.move_to(x, y),
            Some(p) => *p = (x, y),
        }
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        self.last_move_to_index = self.points.len() as i32;
        self.verbs.push(Verb::Move);
        self.points.push((x, y));
    }

    fn inject_move_to_if_needed(&mut self) {
        if self.last_move_to_index < 0 {
            let p = if self.verbs.is_empty() { (0.0, 0.0) } else { self.points[(!self.last_move_to_index) as usize] };
            self.move_to(p.0, p.1);
        }
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        self.inject_move_to_if_needed();
        self.verbs.push(Verb::Line);
        self.points.push((x, y));
    }

    pub fn quad_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32) {
        self.inject_move_to_if_needed();
        self.verbs.push(Verb::Quad);
        self.points.push((x1, y1));
        self.points.push((x2, y2));
    }

    /// SkPath::conicTo: w == 1 is a quad; a non-finite or non-positive w is a line.
    pub fn conic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, w: f32) {
        if !(w > 0.0) {
            self.line_to(x2, y2);
            return;
        }
        if !w.is_finite() {
            self.line_to(x1, y1);
            self.line_to(x2, y2);
            return;
        }
        if w == 1.0 {
            self.quad_to(x1, y1, x2, y2);
            return;
        }
        self.inject_move_to_if_needed();
        self.verbs.push(Verb::Conic);
        self.points.push((x1, y1));
        self.points.push((x2, y2));
        self.weights.push(w);
    }

    pub fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x3: f32, y3: f32) {
        self.inject_move_to_if_needed();
        self.verbs.push(Verb::Cubic);
        self.points.push((x1, y1));
        self.points.push((x2, y2));
        self.points.push((x3, y3));
    }

    pub fn close(&mut self) {
        if self.verbs.last().is_some_and(|v| *v != Verb::Close) {
            self.verbs.push(Verb::Close);
        }
        // SkPath::close: the next verb starts a new contour at the last move point
        if self.last_move_to_index >= 0 {
            self.last_move_to_index = !self.last_move_to_index;
        }
    }

    /// SkPath::arcTo(rx, ry, angle, largeArc, sweep, x, y): the SVG arc, as conics.
    pub fn svg_arc_to(&mut self, mut rx: f32, mut ry: f32, angle: f32, large: bool, clockwise: bool, x: f32, y: f32) {
        self.inject_move_to_if_needed();
        let p0 = self.last_point().unwrap_or((0.0, 0.0));
        if rx == 0.0 || ry == 0.0 {
            self.line_to(x, y);
            return;
        }
        let p1 = (x, y);
        if p0 == p1 {
            self.line_to(x, y);
            return;
        }
        rx = rx.abs();
        ry = ry.abs();
        let mid_x = (p0.0 - p1.0) * 0.5;
        let mid_y = (p0.1 - p1.1) * 0.5;

        let point_transform = Affine::rotate(-angle);
        let tm = point_transform.map(mid_x, mid_y);
        let square_rx = rx * rx;
        let square_ry = ry * ry;
        let square_x = tm.0 * tm.0;
        let square_y = tm.1 * tm.1;

        let mut radii_scale = square_x / square_rx + square_y / square_ry;
        if radii_scale > 1.0 {
            radii_scale = radii_scale.sqrt();
            rx *= radii_scale;
            ry *= radii_scale;
        }

        let point_transform = Affine::scale(1.0 / rx, 1.0 / ry).pre_concat(Affine::rotate(-angle));
        let u0 = point_transform.map(p0.0, p0.1);
        let u1 = point_transform.map(p1.0, p1.1);
        let (mut dx, mut dy) = (u1.0 - u0.0, u1.1 - u0.1);
        let d = dx * dx + dy * dy;
        let scale_factor_squared = net_maxf(1.0 / d - 0.25, 0.0);
        let mut scale_factor = scale_factor_squared.sqrt();
        if !clockwise != large {
            scale_factor = -scale_factor;
        }
        dx *= scale_factor;
        dy *= scale_factor;
        let mut cx = (u0.0 + u1.0) * 0.5;
        let mut cy = (u0.1 + u1.1) * 0.5;
        cx += -dy;
        cy += dx;
        let a0 = (u0.0 - cx, u0.1 - cy);
        let a1 = (u1.0 - cx, u1.1 - cy);
        let theta1 = a0.1.atan2(a0.0);
        let theta2 = a1.1.atan2(a1.0);
        let mut theta_arc = theta2 - theta1;
        // the shim's 3.14159265f: the same float as f32::consts::PI
        const PI: f32 = std::f32::consts::PI;
        if theta_arc < 0.0 && clockwise {
            theta_arc += PI * 2.0;
        } else if theta_arc > 0.0 && !clockwise {
            theta_arc -= PI * 2.0;
        }

        if theta_arc.abs() < PI / (1000.0 * 1000.0) {
            self.line_to(x, y);
            return;
        }

        let point_transform = Affine::rotate(angle).pre_scale(rx, ry);

        let segments = (theta_arc / (2.0 * PI / 3.0)).abs().ceil() as i32;
        let theta_width = theta_arc / segments as f32;
        let t = (0.5 * theta_width).tan();
        if !t.is_finite() {
            return;
        }
        let mut start_theta = theta1;
        let w = (0.5 + theta_width.cos() * 0.5).sqrt();
        let is_integer = |s: f32| s == s.floor();
        let expect_integers = nearly_zero(PI / 2.0 - theta_width.abs())
            && is_integer(rx)
            && is_integer(ry)
            && is_integer(x)
            && is_integer(y);

        for _ in 0..segments {
            let end_theta = start_theta + theta_width;
            let (sin_end, cos_end) = sin_cos_snap_to_zero(end_theta);
            let q1 = (cos_end + cx, sin_end + cy);
            let q0 = (q1.0 + t * sin_end, q1.1 + -t * cos_end);
            let mut m0 = point_transform.map(q0.0, q0.1);
            let mut m1 = point_transform.map(q1.0, q1.1);
            if expect_integers {
                m0 = (round_to_scalar(m0.0), round_to_scalar(m0.1));
                m1 = (round_to_scalar(m1.0), round_to_scalar(m1.1));
            }
            self.conic_to(m0.0, m0.1, m1.0, m1.1, w);
            start_theta = end_theta;
        }
        self.set_last_point(x, y);
    }

    /// SkPath::getBounds: the bounds of every point (control points included); empty with no points.
    pub fn bounds(&self) -> [f32; 4] {
        let Some(&(x0, y0)) = self.points.first() else { return [0.0; 4] };
        let (mut l, mut t, mut r, mut b) = (x0, y0, x0, y0);
        for &(x, y) in self.points.iter() {
            l = net_minf(l, x);
            t = net_minf(t, y);
            r = net_maxf(r, x);
            b = net_maxf(b, y);
        }
        [l, t, r, b]
    }
}

/// MathF.Min (.NET): NaN wins, -0 is less than +0.
pub(crate) fn net_minf(a: f32, b: f32) -> f32 {
    if a != b {
        if !a.is_nan() {
            return if a < b { a } else { b };
        }
        return a;
    }
    if a.is_sign_negative() {
        a
    } else {
        b
    }
}

/// MathF.Max (.NET): NaN wins, +0 is greater than -0.
pub(crate) fn net_maxf(a: f32, b: f32) -> f32 {
    if a != b {
        if !a.is_nan() {
            return if b < a { a } else { b };
        }
        return a;
    }
    if b.is_sign_negative() {
        a
    } else {
        b
    }
}

// ---------------------------------------------------------------------------------------------- scalar helpers

const NEARLY_ZERO_TOLERANCE: f32 = 1.0 / (1 << 12) as f32;

fn nearly_zero(x: f32) -> bool {
    x.abs() <= NEARLY_ZERO_TOLERANCE
}

/// The sine and the cosine of an angle, each snapped to zero (SkScalarSinSnapToZero, SkScalarCosSnapToZero). Two
/// separate calls, as the shim makes them (MathF.Sin, MathF.Cos): `black_box` keeps the compiler from merging them
/// into one sincos call, which on Apple platforms differs in the last bit for some angles.
fn sin_cos_snap_to_zero(r: f32) -> (f32, f32) {
    let s = r.sin();
    let c = std::hint::black_box(r).cos();
    (if nearly_zero(s) { 0.0 } else { s }, if nearly_zero(c) { 0.0 } else { c })
}

fn round_to_scalar(x: f32) -> f32 {
    (x + 0.5).floor()
}

/// The affine SkMatrix operations the SVG arc uses (setRotate, setScale, preConcat, preScale, mapPoints).
#[derive(Clone, Copy)]
struct Affine {
    sx: f32,
    kx: f32,
    tx: f32,
    ky: f32,
    sy: f32,
    ty: f32,
}

impl Affine {
    fn rotate(degrees: f32) -> Affine {
        let rad = degrees * (std::f32::consts::PI / 180.0); // 3.14159265f / 180
        let (s, c) = sin_cos_snap_to_zero(rad);
        Affine { sx: c, kx: -s, tx: 0.0, ky: s, sy: c, ty: 0.0 }
    }

    fn scale(sx: f32, sy: f32) -> Affine {
        Affine { sx, kx: 0.0, tx: 0.0, ky: 0.0, sy, ty: 0.0 }
    }

    fn is_identity(&self) -> bool {
        self.sx == 1.0 && self.kx == 0.0 && self.tx == 0.0 && self.ky == 0.0 && self.sy == 1.0 && self.ty == 0.0
    }

    fn scale_translate_only(&self) -> bool {
        self.kx == 0.0 && self.ky == 0.0
    }

    /// SkMatrix::preConcat: self * m.
    fn pre_concat(self, m: Affine) -> Affine {
        fn mul_add_mul(a: f32, b: f32, c: f32, d: f32) -> f32 {
            (a as f64 * b as f64 + c as f64 * d as f64) as f32
        }
        if m.is_identity() {
            return self;
        }
        if self.is_identity() {
            return m;
        }
        if self.scale_translate_only() && m.scale_translate_only() {
            return Affine {
                sx: self.sx * m.sx,
                kx: 0.0,
                tx: self.sx * m.tx + self.tx,
                ky: 0.0,
                sy: self.sy * m.sy,
                ty: self.sy * m.ty + self.ty,
            };
        }
        Affine {
            sx: mul_add_mul(self.sx, m.sx, self.kx, m.ky),
            kx: mul_add_mul(self.sx, m.kx, self.kx, m.sy),
            tx: mul_add_mul(self.sx, m.tx, self.kx, m.ty) + self.tx,
            ky: mul_add_mul(self.ky, m.sx, self.sy, m.ky),
            sy: mul_add_mul(self.ky, m.kx, self.sy, m.sy),
            ty: mul_add_mul(self.ky, m.tx, self.sy, m.ty) + self.ty,
        }
    }

    /// SkMatrix::preScale.
    fn pre_scale(self, sx: f32, sy: f32) -> Affine {
        if sx == 1.0 && sy == 1.0 {
            return self;
        }
        Affine { sx: self.sx * sx, kx: self.kx * sy, tx: self.tx, ky: self.ky * sx, sy: self.sy * sy, ty: self.ty }
    }

    /// SkMatrix::mapPoints (the scale/translate or the affine proc).
    fn map(&self, x: f32, y: f32) -> Pt {
        if self.scale_translate_only() {
            (x * self.sx + self.tx, y * self.sy + self.ty)
        } else {
            (x * self.sx + y * self.kx + self.tx, x * self.ky + y * self.sy + self.ty)
        }
    }
}

// ---------------------------------------------------------------------------------------------- SVG

/// SKPath.ParseSvgPathData (SkParsePath::FromSVGString): the geometry, or None when the data is invalid (the C#
/// returns null). The data is read as the C# string it is, by UTF-16 code units.
pub fn parse_svg(data: &str) -> Option<PathGeometry> {
    let s: Vec<u16> = data.encode_utf16().collect();
    let mut g = PathGeometry::new();
    let mut i: isize = 0;
    let mut first: Pt = (0.0, 0.0);
    let mut c: Pt = (0.0, 0.0);
    let mut lastc: Pt = (0.0, 0.0);
    let mut points: [Pt; 3] = [(0.0, 0.0); 3];
    let mut op: u16 = 0;
    let mut previous_op: u16 = 0;
    let mut relative = false;
    loop {
        if i < 0 {
            return None;
        }
        i = skip_ws(&s, i);
        if i as usize >= s.len() {
            break;
        }
        let ch = s[i as usize];
        if is_ascii_digit(ch) || ch == b'-' as u16 || ch == b'+' as u16 || ch == b'.' as u16 {
            // Skia also rejects a number after 'Z'; the shim lacks that test and loops on it forever
            if op == 0 || op == b'Z' as u16 {
                return None;
            }
        } else if is_sep(ch) {
            i = skip_sep(&s, i);
        } else {
            op = ch;
            relative = false;
            if (b'a' as u16..=b'z' as u16).contains(&op) {
                op -= 32; // char.ToUpperInvariant of an ASCII lower-case letter
                relative = true;
            }
            i += 1;
            i = skip_sep(&s, i);
        }
        match op as u8 {
            _ if op > 0x7f => return None,
            b'M' => {
                i = find_points(&s, i, &mut points, 0, 1, relative, c);
                g.move_to(points[0].0, points[0].1);
                previous_op = 0;
                op = b'L' as u16;
                c = points[0];
            }
            b'L' => {
                i = find_points(&s, i, &mut points, 0, 1, relative, c);
                g.line_to(points[0].0, points[0].1);
                c = points[0];
            }
            b'H' => {
                let x;
                (i, x) = find_scalar(&s, i, relative, c.0);
                g.line_to(x, c.1);
                c = (x, c.1);
            }
            b'V' => {
                let y;
                (i, y) = find_scalar(&s, i, relative, c.1);
                g.line_to(c.0, y);
                c = (c.0, y);
            }
            b'C' => {
                i = find_points(&s, i, &mut points, 0, 3, relative, c);
                g.cubic_to(points[0].0, points[0].1, points[1].0, points[1].1, points[2].0, points[2].1);
                lastc = points[1];
                c = points[2];
            }
            b'S' => {
                i = find_points(&s, i, &mut points, 1, 2, relative, c);
                points[0] = c;
                if previous_op == b'C' as u16 || previous_op == b'S' as u16 {
                    points[0] = (points[0].0 - (lastc.0 - c.0), points[0].1 - (lastc.1 - c.1));
                }
                g.cubic_to(points[0].0, points[0].1, points[1].0, points[1].1, points[2].0, points[2].1);
                lastc = points[1];
                c = points[2];
            }
            b'Q' => {
                i = find_points(&s, i, &mut points, 0, 2, relative, c);
                g.quad_to(points[0].0, points[0].1, points[1].0, points[1].1);
                lastc = points[0];
                c = points[1];
            }
            b'T' => {
                i = find_points(&s, i, &mut points, 1, 1, relative, c);
                points[0] = c;
                if previous_op == b'Q' as u16 || previous_op == b'T' as u16 {
                    points[0] = (points[0].0 - (lastc.0 - c.0), points[0].1 - (lastc.1 - c.1));
                }
                g.quad_to(points[0].0, points[0].1, points[1].0, points[1].1);
                lastc = points[0];
                c = points[1];
            }
            b'A' => {
                let mut radii = [(0.0f32, 0.0f32)];
                let mut ok = true;
                let (mut angle, mut large, mut sweep) = (0.0, false, false);
                i = find_points(&s, i, &mut radii, 0, 1, false, (0.0, 0.0));
                ok = ok && i >= 0;
                if ok {
                    i = skip_sep(&s, i);
                    (i, angle) = find_scalar(&s, i, false, 0.0);
                    ok = i >= 0;
                }
                if ok {
                    i = skip_sep(&s, i);
                    (i, large) = find_flag(&s, i);
                    ok = i >= 0;
                }
                if ok {
                    i = skip_sep(&s, i);
                    (i, sweep) = find_flag(&s, i);
                    ok = i >= 0;
                }
                if ok {
                    i = skip_sep(&s, i);
                    i = find_points(&s, i, &mut points, 0, 1, relative, c);
                    ok = i >= 0;
                }
                if ok {
                    g.svg_arc_to(radii[0].0, radii[0].1, angle, large, sweep, points[0].0, points[0].1);
                    c = g.last_point().unwrap_or((0.0, 0.0));
                }
            }
            b'Z' => {
                g.close();
                c = first;
            }
            b'~' => {
                let mut args = [(0.0f32, 0.0f32); 2];
                i = find_points(&s, i, &mut args, 0, 2, false, (0.0, 0.0));
                g.move_to(args[0].0, args[0].1);
                g.line_to(args[1].0, args[1].1);
            }
            _ => return None,
        }
        if previous_op == 0 {
            first = c;
        }
        previous_op = op;
    }
    Some(g)
}

fn is_ascii_digit(c: u16) -> bool {
    (b'0' as u16..=b'9' as u16).contains(&c)
}

fn is_ws(c: u16) -> bool {
    (1..=32).contains(&c)
}

fn is_sep(c: u16) -> bool {
    is_ws(c) || c == b',' as u16
}

fn skip_ws(s: &[u16], mut i: isize) -> isize {
    if i < 0 {
        return i;
    }
    while (i as usize) < s.len() && is_ws(s[i as usize]) {
        i += 1;
    }
    i
}

fn skip_sep(s: &[u16], mut i: isize) -> isize {
    if i < 0 {
        return i;
    }
    while (i as usize) < s.len() && is_sep(s[i as usize]) {
        i += 1;
    }
    i
}

/// SkParse::FindScalar: strtod after skipping whitespace, cast to float; (-1, 0) when nothing parsed.
fn parse_scalar(s: &[u16], i: isize) -> (isize, f32) {
    if i < 0 {
        return (-1, 0.0);
    }
    let i = skip_ws(s, i) as usize;
    let at = |j: usize| s.get(j).copied().unwrap_or(0);
    let start = i;
    let mut j = i;
    if at(j) == b'+' as u16 || at(j) == b'-' as u16 {
        j += 1;
    }
    let mut digits = 0;
    while is_ascii_digit(at(j)) {
        j += 1;
        digits += 1;
    }
    if at(j) == b'.' as u16 {
        j += 1;
        while is_ascii_digit(at(j)) {
            j += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return (-1, 0.0);
    }
    if at(j) == b'e' as u16 || at(j) == b'E' as u16 {
        let mut k = j + 1;
        if at(k) == b'+' as u16 || at(k) == b'-' as u16 {
            k += 1;
        }
        let mut ed = 0;
        while is_ascii_digit(at(k)) {
            k += 1;
            ed += 1;
        }
        if ed > 0 {
            j = k;
        }
    }
    // double.Parse (NumberStyles.Float, invariant): correctly rounded, as str::parse; then (float)
    let text: String = s[start..j].iter().map(|&u| u as u8 as char).collect();
    let v = parse_double(&text);
    (j as isize, v as f32)
}

/// double.Parse of `[+-]digits[.digits][e[+-]digits]` (at least one digit): str::parse, which rejects a trailing
/// '.' ("5.") and a leading '+' before '.', both of which .NET accepts.
fn parse_double(text: &str) -> f64 {
    let (sign, body) = match text.as_bytes().first() {
        Some(b'-') => (-1.0, &text[1..]),
        Some(b'+') => (1.0, &text[1..]),
        _ => (1.0, text),
    };
    let mut t = String::with_capacity(body.len() + 2);
    if body.starts_with('.') {
        t.push('0');
    }
    let mantissa_end = body.find(['e', 'E']).unwrap_or(body.len());
    t.push_str(&body[..mantissa_end]);
    if t.ends_with('.') {
        t.push('0');
    }
    t.push_str(&body[mantissa_end..]);
    sign * t.parse::<f64>().unwrap_or(f64::NAN)
}

fn find_scalar(s: &[u16], i: isize, is_relative: bool, relative: f32) -> (isize, f32) {
    let (i, mut value) = parse_scalar(s, i);
    if i < 0 {
        return (-1, value);
    }
    if is_relative {
        value += relative;
    }
    (skip_sep(s, i), value)
}

fn find_points(
    s: &[u16],
    mut i: isize,
    value: &mut [Pt],
    offset: usize,
    count: usize,
    is_relative: bool,
    relative: Pt,
) -> isize {
    // SkParse::FindScalars(str, &value[offset].fX, count * 2): scalars separated by skip_sep
    let mut n = count * 2;
    let mut scalars = [0f32; 6];
    let mut k = 0;
    loop {
        (i, scalars[k]) = parse_scalar(s, i);
        n -= 1;
        if n == 0 || i < 0 {
            break;
        }
        i = skip_sep(s, i);
        k += 1;
    }
    for k in 0..count {
        let mut x = scalars[2 * k];
        let mut y = scalars[2 * k + 1];
        if is_relative {
            x += relative.0;
            y += relative.1;
        }
        value[offset + k] = (x, y);
    }
    i
}

fn find_flag(s: &[u16], i: isize) -> (isize, bool) {
    let i = skip_ws(s, i);
    if i < 0 || i as usize >= s.len() {
        return (-1, false);
    }
    let c = s[i as usize];
    if c != b'0' as u16 && c != b'1' as u16 {
        return (-1, false);
    }
    (skip_sep(s, i + 1), c != b'0' as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_parse_as_dotnet_does() {
        for (t, v) in [("5.", 5.0), (".5", 0.5), ("+.5", 0.5), ("-.5", -0.5), ("+5", 5.0), ("1e2", 100.0), ("-0", -0.0)]
        {
            let r = parse_double(t);
            assert_eq!(r.to_bits(), f64::to_bits(v), "{t}");
        }
    }

    #[test]
    fn a_path_parses_and_an_invalid_one_does_not() {
        let g = parse_svg("M0 0L10 10h5v-5z").unwrap();
        assert_eq!(g.verbs, [Verb::Move, Verb::Line, Verb::Line, Verb::Line, Verb::Close]);
        assert_eq!(g.points, [(0.0, 0.0), (10.0, 10.0), (15.0, 10.0), (15.0, 5.0)]);
        assert!(parse_svg("10 10").is_none());
        assert!(parse_svg("M0 0 X 1").is_none());
    }
}
