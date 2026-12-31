//! Drawing at Bunni's own coordinates (points from the sheet's top left): what egui has no shape for is made here as
//! meshes: the Mac's corners, true shadows, gradients, coloured and dashed lines.

use crate::art::{Art, Picture};
use crate::fonts::Type;
use crate::theme::{alpha, at, Theme};
use eframe::egui::{
    epaint::{PathShape, PathStroke, TextShape},
    pos2, vec2, Align2, Color32, Galley, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind,
    TextureId, Vec2,
};
use std::sync::Arc;

/// A corner as the Mac draws it ("continuous"): it starts bending 1.53 radii before the corner.
fn corner(points: &mut Vec<Pos2>, tip: Pos2, along: Vec2, after: Vec2, r: f32, room: f32) {
    // `along` leads to the tip, `after` away from it.
    let at = |a: f32, b: f32| tip - along * (a * r) + after * (b * r);
    if r <= 0.01 {
        points.push(tip);
        return;
    }
    if 1.528_665 * r > room {
        for step in 0..=12 {
            let angle = step as f32 / 12.0 * std::f32::consts::FRAC_PI_2;
            points.push(at(1.0 - angle.sin(), 1.0 - angle.cos()));
        }
        return;
    }
    let mut curve = |a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32)| {
        for step in 0..=8 {
            let t = step as f32 / 8.0;
            let u = 1.0 - t;
            let mix = |a: f32, b: f32, c: f32, d: f32| {
                u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
            };
            points.push(at(mix(a.0, b.0, c.0, d.0), mix(a.1, b.1, c.1, d.1)));
        }
    };
    curve(
        (1.528_665, 0.0),
        (1.088_493, 0.0),
        (0.868_407, 0.0),
        (0.631_494, 0.074_911),
    );
    curve(
        (0.631_494, 0.074_911),
        (0.372_824, 0.169_059),
        (0.169_06, 0.372_824),
        (0.074_911, 0.631_494),
    );
    curve(
        (0.074_911, 0.631_494),
        (0.0, 0.868_407),
        (0.0, 1.088_493),
        (0.0, 1.528_665),
    );
}

/// A rounded rectangle's outline, clockwise from the top left (radii: top left, top right, bottom right, bottom left).
pub fn rounded(rect: Rect, radii: [f32; 4]) -> Vec<Pos2> {
    let room = rect.width().min(rect.height()) / 2.0;
    let radii = radii.map(|r| r.min(room));
    let (right, down) = (vec2(1.0, 0.0), vec2(0.0, 1.0));
    let mut points = Vec::with_capacity(4 * 27);
    corner(&mut points, rect.left_top(), -down, right, radii[0], room);
    corner(&mut points, rect.right_top(), right, down, radii[1], room);
    corner(
        &mut points,
        rect.right_bottom(),
        down,
        -right,
        radii[2],
        room,
    );
    corner(
        &mut points,
        rect.left_bottom(),
        -right,
        -down,
        radii[3],
        room,
    );
    points.dedup_by(|a, b| a.distance(*b) < 0.01);
    points
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

/// Added to the weight of light letters on a light page's dark stage, which brings them to a dark page's ink.
const ON_LIGHT_HEAVIER: f32 = 55.0;

#[derive(Clone)]
pub struct Pen<'a> {
    pub p: Painter,
    pub art: &'a Art,
    pub th: Theme,
    /// The window's own theme, which the letters' drawing is set for.
    pub page: Theme,
    /// Where everything is moved by (a page on its way in).
    pub at: Vec2,
    /// The layout's steps in a point: the screen's pixels, or 1 (`--whole-points`).
    pub grid: f32,
}

impl<'a> Pen<'a> {
    pub fn themed(&self, th: Theme) -> Self {
        Self { th, ..self.clone() }
    }

    pub fn faded(&self, opacity: f32) -> Self {
        let mut pen = self.clone();
        pen.p.multiply_opacity(opacity.clamp(0.0, 1.0));
        pen
    }

    pub fn moved(&self, by: Vec2) -> Self {
        Self {
            at: self.at + by,
            ..self.clone()
        }
    }

    pub fn clipped(&self, rect: Rect) -> Self {
        Self {
            p: self.p.with_clip_rect(rect.translate(self.at)),
            ..self.clone()
        }
    }

    pub fn px(&self) -> f32 {
        self.p.pixels_per_point()
    }

    /// To the nearest pixel.
    pub fn snap(&self, x: f32) -> f32 {
        (x * self.px()).round() / self.px()
    }

    /// Up to the layout's next step, as SwiftUI sizes text.
    pub fn up(&self, x: f32) -> f32 {
        (x * self.grid - 0.01).ceil() / self.grid
    }

    // Shapes

    pub fn fill(&self, rect: Rect, r: f32, color: Color32) {
        self.fill_corners(rect, [r; 4], color);
    }

    pub fn fill_corners(&self, rect: Rect, radii: [f32; 4], color: Color32) {
        let rect = rect.translate(self.at);
        if radii == [0.0; 4] {
            self.p.rect_filled(rect, 0.0, color);
        } else {
            self.p.add(PathShape::convex_polygon(
                rounded(rect, radii),
                color,
                PathStroke::NONE,
            ));
        }
    }

    /// A rounded box in light from its middle: `stops` by the distance, 1 at the middle of its sides.
    pub fn fill_from_middle(&self, rect: Rect, r: f32, stops: &[(f32, Color32)]) {
        const RINGS: u32 = 16;
        let edge = rounded(rect, [r; 4]);
        let mut around = Vec::new();
        for (index, from) in edge.iter().enumerate() {
            let to = edge[(index + 1) % edge.len()];
            let parts = (from.distance(to) / 12.0).ceil().max(1.0) as u32;
            for part in 0..parts {
                around.push(from.lerp(to, part as f32 / parts as f32));
            }
        }
        let (middle, half) = (rect.center(), rect.size() / 2.0);
        // The last ring fades over the edge's own pixel.
        let soft = 0.5 / self.p.pixels_per_point();
        let mut mesh = Mesh::default();
        mesh.colored_vertex(middle + self.at, at(stops, 0.0));
        for ring in 1..=RINGS + 1 {
            for point in &around {
                let out = *point - middle;
                let away = out.normalized() * soft;
                let from_middle = if ring > RINGS {
                    out + away
                } else {
                    (out - away) * (ring as f32 / RINGS as f32)
                };
                let color = if ring > RINGS {
                    Color32::TRANSPARENT
                } else {
                    at(stops, (from_middle / half).length())
                };
                mesh.colored_vertex(middle + self.at + from_middle, color);
            }
        }
        let count = around.len() as u32;
        for step in 0..count {
            let next = (step + 1) % count;
            mesh.add_triangle(0, 1 + step, 1 + next);
            for ring in 0..RINGS {
                let (near, far) = (1 + ring * count, 1 + (ring + 1) * count);
                mesh.add_triangle(near + step, near + next, far + step);
                mesh.add_triangle(near + next, far + next, far + step);
            }
        }
        self.p.add(mesh);
    }

    /// A line inside the edge.
    pub fn border(&self, rect: Rect, r: f32, width: f32, color: Color32) {
        self.p.add(PathShape {
            points: rounded(rect.translate(self.at), [r; 4]),
            closed: true,
            fill: Color32::TRANSPARENT,
            stroke: PathStroke::new(width, color).with_kind(StrokeKind::Inside),
        });
    }

    pub fn circle(&self, center: Pos2, r: f32, color: Color32) {
        self.p.circle_filled(center + self.at, r, color);
    }

    pub fn line(&self, points: Vec<Pos2>, width: f32, color: Color32) {
        self.p.line(
            points.into_iter().map(|p| p + self.at).collect(),
            Stroke::new(width, color),
        );
    }

    /// Several dots in one mesh.
    pub fn dots(&self, area: Rect, color: Color32) {
        let area = area.translate(self.at);
        let mut mesh = Mesh::default();
        let feather = 0.5 / self.px();
        let mut y = 7.0;
        while y < area.height() {
            let mut x = 7.0;
            while x < area.width() {
                disc(&mut mesh, area.min + vec2(x, y), 1.0, feather, color, 12);
                x += 14.0;
            }
            y += 14.0;
        }
        self.p.add(mesh);
    }

    /// A rectangle's shadow as Core Animation blurs it: `sigma` is SwiftUI's radius.
    pub fn shadow(&self, rect: Rect, sigma: f32, color: Color32) {
        let rect = rect.translate(self.at);
        let steps = |from: f32, to: f32| {
            let mut all = Vec::new();
            for edge in [from, to] {
                for step in -9..=9 {
                    all.push(edge + step as f32 / 3.0 * sigma);
                }
            }
            all.sort_by(f32::total_cmp);
            all
        };
        let part = |x: f32, from: f32, to: f32| {
            let phi = |x: f32| 0.5 * (1.0 + erf(x / std::f32::consts::SQRT_2));
            phi((x - from) / sigma) - phi((x - to) / sigma)
        };
        let (xs, ys) = (steps(rect.min.x, rect.max.x), steps(rect.min.y, rect.max.y));
        let mut mesh = Mesh::default();
        for y in &ys {
            for x in &xs {
                let a = part(*x, rect.min.x, rect.max.x) * part(*y, rect.min.y, rect.max.y);
                mesh.colored_vertex(pos2(*x, *y), alpha(color, a));
            }
        }
        let wide = xs.len() as u32;
        for row in 0..ys.len() as u32 - 1 {
            for column in 0..wide - 1 {
                let i = row * wide + column;
                mesh.add_triangle(i, i + 1, i + wide);
                mesh.add_triangle(i + 1, i + wide + 1, i + wide);
            }
        }
        self.p.add(mesh);
    }

    /// A sheet whose colour is worked out every `step` points and runs evenly between.
    pub fn shaded(&self, sheet: Rect, step: f32, color: impl Fn(Pos2) -> Color32) {
        let mut mesh = Mesh::default();
        let across = (sheet.width() / step).round() as u32;
        let down = (sheet.height() / step).round() as u32;
        for y in 0..=down {
            for x in 0..=across {
                let at = sheet.min + vec2(x as f32, y as f32) * step;
                mesh.colored_vertex(at + self.at, color(at));
            }
        }
        for y in 0..down {
            for x in 0..across {
                let a = y * (across + 1) + x;
                let b = a + across + 1;
                mesh.add_triangle(a, a + 1, b);
                mesh.add_triangle(a + 1, b + 1, b);
            }
        }
        self.p.add(mesh);
    }

    /// Light from a point: each ring of `stops` (0 to 1 of `radius`, across and down) in its colour.
    pub fn radial(&self, center: Pos2, radius: Vec2, stops: &[(f32, Color32)]) {
        let center = center + self.at;
        let mut mesh = Mesh::default();
        let around = 96;
        for (out, color) in stops {
            for step in 0..around {
                let angle = step as f32 / around as f32 * std::f32::consts::TAU;
                mesh.colored_vertex(
                    center + vec2(angle.cos() * radius.x, angle.sin() * radius.y) * *out,
                    *color,
                );
            }
        }
        for ring in 0..stops.len() as u32 - 1 {
            for step in 0..around {
                let (a, b) = (ring * around + step, ring * around + (step + 1) % around);
                mesh.add_triangle(a, b, a + around);
                mesh.add_triangle(b, b + around, a + around);
            }
        }
        self.p.add(mesh);
    }

    /// A band fading from one colour at its top to another at its bottom.
    pub fn fade(&self, rect: Rect, top: Color32, bottom: Color32) {
        let rect = rect.translate(self.at);
        let mut mesh = Mesh::default();
        mesh.colored_vertex(rect.left_top(), top);
        mesh.colored_vertex(rect.right_top(), top);
        mesh.colored_vertex(rect.left_bottom(), bottom);
        mesh.colored_vertex(rect.right_bottom(), bottom);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 3, 2);
        self.p.add(mesh);
    }

    /// The ribbon showing through a rounded bar, `shift` widths into its strip (three widths long).
    pub fn ribbon_bar(&self, rect: Rect, r: f32, stops: &[(f32, Color32)], shift: f32) {
        let rect = rect.translate(self.at);
        let mut mesh = Mesh::default();
        // Columns, their top and bottom following the corners; a soft edge of a pixel.
        let feather = 0.5 / self.px();
        let steps = (rect.width() / 1.5).ceil().max(2.0) as usize;
        for step in 0..=steps {
            let x = rect.width() * step as f32 / steps as f32;
            let near = x.min(rect.width() - x);
            let drop = if near < r {
                r - (r * r - (r - near) * (r - near)).max(0.0).sqrt()
            } else {
                0.0
            };
            let color = at(stops, ((shift + x / rect.width()) / 3.0).fract());
            let x = rect.min.x + x;
            let (top, bottom) = (rect.min.y + drop, rect.max.y - drop);
            for (y, color) in [
                (top - feather, Color32::TRANSPARENT),
                (top + feather, color),
                (bottom - feather, color),
                (bottom + feather, Color32::TRANSPARENT),
            ] {
                mesh.colored_vertex(pos2(x, y), color);
            }
        }
        for step in 0..steps as u32 {
            for row in 0..3 {
                let i = step * 4 + row;
                mesh.add_triangle(i, i + 4, i + 1);
                mesh.add_triangle(i + 1, i + 4, i + 5);
            }
        }
        self.p.add(mesh);
    }

    // Text

    /// Text in its letters' shapes. The window draws letters for its own theme (`fonts::follow`), too thin for light ones
    /// on the dark stage of a light page: those are made heavier, and as wide as before.
    fn letters(&self, text: &str, set: Type) -> Arc<Galley> {
        let plain = set.galley(&self.p, text);
        if self.page.dark || !self.th.dark {
            return plain;
        }
        let set = Type {
            weight: set.weight + ON_LIGHT_HEAVIER,
            ..set
        };
        let wider = width(&set.galley(&self.p, text)) - width(&plain);
        let apart = wider / text.chars().count().max(1) as f32;
        set.track(set.tracking - apart).galley(&self.p, text)
    }

    /// The width a text takes in a row.
    pub fn width(&self, text: &str, set: Type) -> f32 {
        self.up(self.own_width(text, set))
    }

    /// A text's own width, as the font gives it.
    pub fn own_width(&self, text: &str, set: Type) -> f32 {
        width(&set.galley(&self.p, text))
    }

    /// Text from `x`, its line's top at `top` (a CSS line height, or the font's own); its width.
    pub fn text(
        &self,
        x: f32,
        top: f32,
        text: &str,
        set: Type,
        line: Option<f32>,
        color: Color32,
    ) -> f32 {
        let width = self.width(text, set);
        let galley = self.letters(text, set);
        let baseline = top + set.line(line).1;
        self.place(x, baseline, galley, color, 1.0);
        width
    }

    /// Text in the middle of a row about `cy`.
    pub fn label(&self, x: f32, cy: f32, text: &str, set: Type, color: Color32) -> f32 {
        self.text(x, cy - set.line(None).0 / 2.0, text, set, None, color)
    }

    pub fn centered(&self, center: Pos2, text: &str, set: Type, color: Color32) {
        let width = self.width(text, set);
        self.label(center.x - width / 2.0, center.y, text, set, color);
    }

    pub fn right(&self, x: f32, cy: f32, text: &str, set: Type, color: Color32) -> f32 {
        let width = self.width(text, set);
        self.label(x - width, cy, text, set, color);
        width
    }

    /// Several lines, wrapped at `within`; how many. SwiftUI rounds each line's height up too, though not the whole
    /// text's (Swift: ExactLines).
    #[allow(clippy::too_many_arguments)]
    pub fn paragraph(
        &self,
        x: f32,
        top: f32,
        text: &str,
        set: Type,
        line: f32,
        within: f32,
        align: Align2,
        color: Color32,
    ) -> usize {
        let mut lines: Vec<String> = vec![String::new()];
        for word in text.split(' ') {
            let last = lines.last_mut().expect("one line at least");
            let longer = if last.is_empty() {
                word.to_owned()
            } else {
                format!("{last} {word}")
            };
            if last.is_empty() || self.own_width(&longer, set) <= within {
                *last = longer;
            } else {
                lines.push(word.to_owned());
            }
        }
        for (index, text) in lines.iter().enumerate() {
            let x = if align == Align2::CENTER_TOP {
                x + (within - self.width(text, set)) / 2.0
            } else {
                x
            };
            self.text(
                x,
                top + index as f32 * self.up(line),
                text,
                set,
                Some(line),
                color,
            );
        }
        lines.len()
    }

    /// `scale` grows it about its middle.
    pub fn place(&self, x: f32, baseline: f32, galley: Arc<Galley>, color: Color32, scale: f32) {
        let Some(row) = galley.rows.first() else {
            return;
        };
        let Some(glyph) = row.row.glyphs.first() else {
            return;
        };
        let drop = row.pos.y + glyph.pos.y;
        let at = pos2(x + self.at.x, self.snap(baseline + self.at.y) - drop);
        let middle = at + galley.size() / 2.0;
        let mut shape = Shape::Text(TextShape::new(at, galley, color));
        if (scale - 1.0).abs() > 1e-3 {
            shape.transform(eframe::egui::emath::TSTransform::new(
                middle.to_vec2() * (1.0 - scale),
                scale,
            ));
        }
        self.p.add(shape);
    }

    /// Text with the ribbon running through its letters.
    #[allow(clippy::too_many_arguments)]
    pub fn ribbon_text(
        &self,
        x: f32,
        top: f32,
        text: &str,
        set: Type,
        stops: &[(f32, Color32)],
        shift: f32,
        brighter: f32,
    ) -> f32 {
        let mut galley = (*set.galley(&self.p, text)).clone();
        let width = width(&galley);
        for row in &mut galley.rows {
            let left = row.pos.x;
            for vertex in &mut Arc::make_mut(&mut row.row).visuals.mesh.vertices {
                let x = (left + vertex.pos.x) / width;
                let color = at(stops, ((shift + x.clamp(0.0, 1.0)) / 3.0).fract());
                vertex.color = crate::theme::brighter(color, brighter);
            }
        }
        self.place(
            x,
            top + set.line(None).1,
            Arc::new(galley),
            Color32::WHITE,
            1.0,
        );
        self.up(width)
    }

    // Pictures

    /// An icon by its height, about a point, as it falls on the pixels (to a quarter of one).
    pub fn icon(&self, center: Pos2, name: &str, height: f32, color: Color32) {
        let px = self.px();
        let width = self.art.icon_width(name, height);
        let corner = (center + self.at - vec2(width, height) / 2.0).to_vec2() * px;
        let quarters = vec2((corner.x * 4.0).round(), (corner.y * 4.0).round());
        let whole = vec2((quarters.x / 4.0).floor(), (quarters.y / 4.0).floor());
        let shift = (
            (quarters.x - whole.x * 4.0) as u8,
            (quarters.y - whole.y * 4.0) as u8,
        );
        let made = self.art.icon(self.p.ctx(), name, height * px, shift);
        let rect = Rect::from_min_size((whole / px).to_pos2(), made.resolution_vec2() / px);
        self.image(made.id(), rect, color);
    }

    pub fn picture(&self, which: Picture, rect: Rect) {
        let px = self.px();
        let rect = rect.translate(self.at);
        let size = [
            (rect.width() * px).round().max(1.0) as u32,
            (rect.height() * px).round().max(1.0) as u32,
        ];
        let made = self.art.picture(self.p.ctx(), which, size);
        let rect = Rect::from_min_size(
            pos2(self.snap(rect.min.x), self.snap(rect.min.y)),
            made.resolution_vec2() / px,
        );
        self.image(made.id(), rect, Color32::WHITE);
    }

    fn image(&self, id: TextureId, rect: Rect, tint: Color32) {
        self.p.image(
            id,
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            tint,
        );
    }

    /// Dashes with round ends along a closed line, each point in the colour `color` gives it.
    pub fn dashes(
        &self,
        line: &[Pos2],
        width: f32,
        period: f32,
        phase: f32,
        color: impl Fn(Pos2) -> Color32,
    ) {
        let mut mesh = Mesh::default();
        let feather = 0.5 / self.px();
        let walk = Walk::new(line);
        let count = (walk.length / period).round() as i32;
        for index in 0..count {
            let from = (index as f32 + phase.rem_euclid(1.0)) * period;
            let steps = 5;
            let points: Vec<_> = (0..=steps)
                .map(|step| walk.at(from + period / 2.0 * step as f32 / steps as f32))
                .collect();
            capsule(&mut mesh, &points, width / 2.0, feather, self.at, &color);
        }
        self.p.add(mesh);
    }

    /// The first `part` of an open line, in gradient colours, with round ends.
    pub fn stroke_part(
        &self,
        line: &[Pos2],
        width: f32,
        part: f32,
        color: impl Fn(Pos2) -> Color32,
    ) {
        let walk = Walk::new(line);
        let steps = ((walk.length * part / 3.0).ceil() as usize).max(1);
        let points: Vec<_> = (0..=steps)
            .map(|step| walk.at(walk.length * part * step as f32 / steps as f32))
            .collect();
        let mut mesh = Mesh::default();
        capsule(
            &mut mesh,
            &points,
            width / 2.0,
            0.5 / self.px(),
            self.at,
            &color,
        );
        self.p.add(mesh);
    }
}

fn width(galley: &Galley) -> f32 {
    // With the last letter's own spacing, as SwiftUI counts it.
    galley.rows.first().map_or(0.0, |row| {
        row.row
            .glyphs
            .last()
            .map_or(0.0, |glyph| glyph.pos.x + glyph.advance_width)
    })
}

fn disc(mesh: &mut Mesh, center: Pos2, r: f32, feather: f32, color: Color32, around: u32) {
    let first = mesh.vertices.len() as u32;
    mesh.colored_vertex(center, color);
    for (r, color) in [(r - feather, color), (r + feather, Color32::TRANSPARENT)] {
        for step in 0..around {
            let angle = step as f32 / around as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(center + vec2(angle.cos(), angle.sin()) * r, color);
        }
    }
    for step in 0..around {
        let (a, b) = (first + 1 + step, first + 1 + (step + 1) % around);
        mesh.add_triangle(first, a, b);
        mesh.add_triangle(a, a + around, b);
        mesh.add_triangle(b, a + around, b + around);
    }
}

/// A line with round ends and soft edges, into a mesh.
fn capsule(
    mesh: &mut Mesh,
    points: &[(Pos2, Vec2)],
    half: f32,
    feather: f32,
    moved: Vec2,
    color: &impl Fn(Pos2) -> Color32,
) {
    let mut spine: Vec<(Pos2, Vec2, f32)> = Vec::new();
    let (first, last) = (points[0], points[points.len() - 1]);
    // The ends: a few cross-sections of the half circle.
    for step in 0..4 {
        let angle = step as f32 / 4.0 * std::f32::consts::FRAC_PI_2;
        spine.push((
            first.0 - first.1 * (half * angle.cos()),
            first.1,
            half * angle.sin(),
        ));
    }
    spine.extend(points.iter().map(|(at, along)| (*at, *along, half)));
    for step in (0..4).rev() {
        let angle = step as f32 / 4.0 * std::f32::consts::FRAC_PI_2;
        spine.push((
            last.0 + last.1 * (half * angle.cos()),
            last.1,
            half * angle.sin(),
        ));
    }
    let start = mesh.vertices.len() as u32;
    for (at, along, half) in &spine {
        let side = vec2(-along.y, along.x);
        let tint = color(*at);
        let inner = (half - feather).max(0.0);
        let soft = if *half < feather {
            alpha(tint, half / feather)
        } else {
            tint
        };
        for (out, color) in [
            (-half - feather, Color32::TRANSPARENT),
            (-inner, soft),
            (inner, soft),
            (half + feather, Color32::TRANSPARENT),
        ] {
            mesh.colored_vertex(*at + side * out + moved, color);
        }
    }
    for section in 0..spine.len() as u32 - 1 {
        for row in 0..3 {
            let i = start + section * 4 + row;
            mesh.add_triangle(i, i + 1, i + 4);
            mesh.add_triangle(i + 1, i + 5, i + 4);
        }
    }
}

/// Walking along a line by distance.
struct Walk<'a> {
    points: &'a [Pos2],
    until: Vec<f32>,
    length: f32,
}

impl<'a> Walk<'a> {
    fn new(points: &'a [Pos2]) -> Self {
        let mut length = 0.0;
        let mut until = vec![0.0];
        for pair in points.windows(2) {
            length += pair[0].distance(pair[1]);
            until.push(length);
        }
        Self {
            points,
            until,
            length,
        }
    }

    /// Where it is and which way it goes, `distance` along (past the end, from the start again).
    fn at(&self, distance: f32) -> (Pos2, Vec2) {
        let distance = if distance > self.length {
            distance - self.length
        } else {
            distance
        };
        let next = self
            .until
            .partition_point(|until| *until <= distance)
            .clamp(1, self.points.len() - 1);
        let (a, b) = (self.points[next - 1], self.points[next]);
        let long = (self.until[next] - self.until[next - 1]).max(1e-6);
        (
            a + (b - a) * ((distance - self.until[next - 1]) / long).clamp(0.0, 1.0),
            (b - a) / long,
        )
    }
}

/// Abramowitz and Stegun 7.1.26: within 1.5e-7.
fn erf(x: f32) -> f32 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let y = 1.0
        - (((((1.061_405_4 * t - 1.453_152) * t) + 1.421_413_7) * t - 0.284_496_74) * t
            + 0.254_829_6)
            * t
            * (-x * x).exp();
    y.copysign(x)
}
