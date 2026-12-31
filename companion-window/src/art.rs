//! Pictures and icons, each made once at the exact size in pixels it's shown at.

use crate::theme::{self, rgb};
use eframe::egui::{self, Color32, ColorImage, Context, TextureHandle, TextureOptions};
use resvg::{tiny_skia, usvg};
use std::cell::RefCell;
use std::collections::HashMap;

const ICONS: &str = include_str!("../../app/Resources/Discord/DiscordIcons.json");
const JUNO: &[u8] = include_bytes!("../../app/Resources/Discord/Juno.png");
const MAC_BADGE: &[u8] = include_bytes!("../../app/Resources/Discord/MacBadge.png");

/// The Overwatch picture the card shows. Bunni's GameIcon loads it from Discord; nothing is fetched here, so it's
/// drawn: a slate ring, the orange arc, the white mark.
const GAME: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><g transform="translate(50 50)">
<circle r="50" fill="#333e48"/>
<path fill="#ed6516" d="M-32.8 -32.4A46.2 46.2 0 0 1 32.8 -32.4L23.2 -23.1A32.8 32.8 0 0 0 -23.2 -23.1Z"/>
<path fill="#fff" d="M35.5 -29.4A46.2 46.2 0 1 1 -35.5 -29.4L-26 -20.4A33.1 33.1 0 0 0 -28.5 16.7L-11.7 -.2L-2.1 -20.6V7.8L-20.3 26.1A33.1 33.1 0 0 0 20.3 26.1L2.1 7.8V-20.6L11.7 -.2L28.5 16.7A33.1 33.1 0 0 0 26 -20.4Z"/>
</g></svg>"##;

struct Icon {
    w: f32,
    h: f32,
    body: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Picture {
    Game,
    Juno,
    MacBadge,
    /// The pop-out's banner.
    Banner,
}

pub struct Art {
    icons: HashMap<String, Icon>,
    made: RefCell<HashMap<(String, i32, u8, u8), TextureHandle>>,
    pictures: RefCell<HashMap<(Picture, u32, u32), TextureHandle>>,
}

impl Art {
    pub fn new() -> Self {
        let all: serde_json::Value = serde_json::from_str(ICONS).expect("DiscordIcons.json");
        let icons = all
            .as_object()
            .expect("icons by name")
            .iter()
            .map(|(name, icon)| {
                let number = |key: &str| icon[key].as_f64().unwrap_or(24.0) as f32;
                (
                    name.clone(),
                    Icon {
                        w: number("w"),
                        h: number("h"),
                        body: icon["svg"].as_str().unwrap_or_default().to_owned(),
                    },
                )
            })
            .collect();
        Self {
            icons,
            made: RefCell::default(),
            pictures: RefCell::default(),
        }
    }

    /// An icon's width for a height.
    pub fn icon_width(&self, name: &str, height: f32) -> f32 {
        self.icons
            .get(name)
            .map_or(height, |icon| height * icon.w / icon.h)
    }

    /// An icon in white, to be tinted, `height` pixels high and `shift` (quarters of a pixel) into its box.
    pub fn icon(&self, ctx: &Context, name: &str, height: f32, shift: (u8, u8)) -> TextureHandle {
        let key = (
            name.to_owned(),
            (height * 64.0).round() as i32,
            shift.0,
            shift.1,
        );
        if let Some(made) = self.made.borrow().get(&key) {
            return made.clone();
        }
        let image = self.icons.get(name).map_or_else(
            || ColorImage::filled([1, 1], Color32::TRANSPARENT),
            |icon| {
                let svg = format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {} {}" width="{}" height="{}">{}</svg>"#,
                    icon.w,
                    icon.h,
                    icon.w,
                    icon.h,
                    icon.body.replace("currentColor", "#fff")
                );
                let scale = height / icon.h;
                let (dx, dy) = (f32::from(shift.0) / 4.0, f32::from(shift.1) / 4.0);
                let size = [
                    ((icon.w * scale + dx).ceil() as usize).max(1),
                    ((height + dy).ceil() as usize).max(1),
                ];
                raster(
                    &svg,
                    size,
                    tiny_skia::Transform::from_scale(scale, scale).post_translate(dx, dy),
                )
            },
        );
        let made = ctx.load_texture(format!("{name}@{height}"), image, TextureOptions::NEAREST);
        self.made.borrow_mut().insert(key, made.clone());
        made
    }

    pub fn picture(&self, ctx: &Context, which: Picture, size: [u32; 2]) -> TextureHandle {
        let key = (which, size[0], size[1]);
        if let Some(made) = self.pictures.borrow().get(&key) {
            return made.clone();
        }
        let target = [size[0] as usize, size[1] as usize];
        let image = match which {
            Picture::Game => raster(
                GAME,
                target,
                tiny_skia::Transform::from_scale(size[0] as f32 / 100.0, size[1] as f32 / 100.0),
            ),
            Picture::Juno => round(shrink(JUNO, target, None)),
            Picture::MacBadge => shrink(MAC_BADGE, target, None),
            Picture::Banner => banner(target),
        };
        let made = ctx.load_texture("picture", image, TextureOptions::LINEAR);
        self.pictures.borrow_mut().insert(key, made.clone());
        made
    }

    /// Forgets what was made for another scale.
    pub fn clear(&self) {
        self.made.borrow_mut().clear();
        self.pictures.borrow_mut().clear();
    }
}

fn raster(svg: &str, size: [usize; 2], transform: tiny_skia::Transform) -> ColorImage {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default());
    let mut pixels =
        tiny_skia::Pixmap::new(size[0] as u32, size[1] as u32).expect("an icon has a size");
    if let Ok(tree) = tree {
        resvg::render(&tree, transform, &mut pixels.as_mut());
    }
    ColorImage::from_rgba_premultiplied(size, pixels.data())
}

/// A PNG at another size: each pixel the average of those it covers.
fn shrink(png: &[u8], size: [usize; 2], back: Option<Color32>) -> ColorImage {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .expect("a bundled picture");
    let mut data = vec![0; reader.output_buffer_size().expect("a picture that fits")];
    let info = reader.next_frame(&mut data).expect("a bundled picture");
    let channels = info.color_type.samples();
    let (w, h) = (info.width as usize, info.height as usize);
    let pixel = |x: usize, y: usize| {
        let p = &data[y * info.line_size + x * channels..][..channels];
        let a = if channels == 4 {
            f32::from(p[3]) / 255.0
        } else {
            1.0
        };
        [
            f32::from(p[0]) * a,
            f32::from(p[1]) * a,
            f32::from(p[2]) * a,
            255.0 * a,
        ]
    };
    let mut pixels = Vec::with_capacity(size[0] * size[1]);
    let (sx, sy) = (w as f32 / size[0] as f32, h as f32 / size[1] as f32);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let (x0, x1) = (x as f32 * sx, (x + 1) as f32 * sx);
            let (y0, y1) = (y as f32 * sy, (y + 1) as f32 * sy);
            let mut sum = [0.0_f32; 4];
            let mut area = 0.0;
            for py in y0 as usize..(y1.ceil() as usize).min(h) {
                let high = (y1.min(py as f32 + 1.0) - y0.max(py as f32)).max(0.0);
                for px in x0 as usize..(x1.ceil() as usize).min(w) {
                    let part = high * (x1.min(px as f32 + 1.0) - x0.max(px as f32)).max(0.0);
                    for (sum, value) in sum.iter_mut().zip(pixel(px, py)) {
                        *sum += part * value;
                    }
                    area += part;
                }
            }
            let [r, g, b, a] = sum.map(|value| (value / area).round() as u8);
            let color = Color32::from_rgba_premultiplied(r, g, b, a);
            pixels.push(back.map_or(color, |back| back.blend(color)));
        }
    }
    ColorImage::new(size, pixels)
}

/// Cut to a circle.
fn round(mut image: ColorImage) -> ColorImage {
    let width = image.width();
    let radius = width as f32 / 2.0;
    for (index, pixel) in image.pixels_mut().iter_mut().enumerate() {
        let at = egui::vec2(
            (index % width) as f32 + 0.5 - radius,
            (index / width) as f32 + 0.5 - radius,
        );
        *pixel = pixel.gamma_multiply((radius + 0.5 - at.length()).clamp(0.0, 1.0));
    }
    image
}

/// The banner: a slanted sweep from indigo through violet to pink, lit cyan near the top right; its top corners ten
/// points round.
fn banner(size: [usize; 2]) -> ColorImage {
    let stops = theme::banner();
    let (w, h) = (size[0] as f32, size[1] as f32);
    let scale = w / 372.0;
    // The gradient's line in points of the box, as SwiftUI takes unit points.
    let (from, to) = (
        egui::vec2(0.06 * w, -0.81 * h),
        egui::vec2(0.94 * w, 1.81 * h),
    );
    let along = to - from;
    let shape = crate::draw::rounded(
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h)),
        [10.0 * scale, 10.0 * scale, 0.0, 0.0],
    );
    let mask = mask(size, &shape);
    let mut pixels = Vec::with_capacity(size[0] * size[1]);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let at = egui::vec2(x as f32 + 0.5, y as f32 + 0.5);
            let sweep = theme::at(&stops, (at - from).dot(along) / along.length_sq());
            // An ellipse 2.4 by 2.8 boxes about (0.85, 0), out by 0.275 of it.
            let light = egui::vec2(
                (at.x - 0.85 * w) / (2.4 * w * 0.275),
                at.y / (2.8 * h * 0.275),
            )
            .length();
            let color = theme::mix(sweep, rgb(38, 183, 211), 0.55 * (1.0 - light).max(0.0));
            pixels.push(color.gamma_multiply(f32::from(mask[y * size[0] + x]) / 255.0));
        }
    }
    ColorImage::new(size, pixels)
}

fn mask(size: [usize; 2], shape: &[egui::Pos2]) -> Vec<u8> {
    let mut mask =
        tiny_skia::Mask::new(size[0] as u32, size[1] as u32).expect("a shape has a size");
    let mut path = tiny_skia::PathBuilder::new();
    for (index, point) in shape.iter().enumerate() {
        if index == 0 {
            path.move_to(point.x, point.y);
        } else {
            path.line_to(point.x, point.y);
        }
    }
    path.close();
    if let Some(path) = path.finish() {
        mask.fill_path(
            &path,
            tiny_skia::FillRule::Winding,
            true,
            tiny_skia::Transform::identity(),
        );
    }
    mask.data().to_vec()
}

impl Art {
    /// None at all, in the place of one lent out.
    pub fn empty() -> Self {
        Self {
            icons: HashMap::new(),
            made: RefCell::default(),
            pictures: RefCell::default(),
        }
    }
}
