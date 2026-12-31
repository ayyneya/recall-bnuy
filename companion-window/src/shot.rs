//! A page as the window shows it once everything has settled, drawn off screen at any scale and saved as a PNG.

use crate::view::{View, SIZE};
use crate::{fonts, Options};
use eframe::egui::{self, Rect};
use eframe::glow::{self, HasContext as _};
use ow_presence::now_millis;
use std::sync::Arc;

/// The timer reads 42:21.
const TIMER: i64 = 2_541_000;

pub fn take(gl: &Arc<glow::Context>, options: &Options, view: &mut View) -> Result<(), String> {
    let path = options.shot.as_ref().ok_or("no file to write")?;
    let ctx = egui::Context::default();
    fonts::install(&ctx, options.inter);
    fonts::follow(&ctx, view.theme.dark);
    let size = [
        (SIZE.x * options.scale).round() as u32,
        (SIZE.y * options.scale).round() as u32,
    ];
    let mut painter = eframe::egui_glow::Painter::new(Arc::clone(gl), "", None, true)
        .map_err(|error| error.to_string())?;

    // On a whole second, so the engine's rounding can't show another.
    let opened = now_millis().div_euclid(1_000) * 1_000;
    view.model.opened = opened;
    let now = opened - crate::model::OPENED + TIMER;
    view.motion.posed.set(true);

    // SAFETY: plain OpenGL calls on the current context, which outlives them; what's made here is deleted below.
    unsafe {
        let texture = gl.create_texture()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            size[0] as i32,
            size[1] as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(None),
        );
        let target = gl.create_framebuffer()?;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(texture),
            0,
        );

        // Twice: the first gives egui its scale and fills the font's texture.
        for pass in 0..2 {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
                time: Some(10.0 + f64::from(pass)),
                max_texture_side: Some(painter.max_texture_side()),
                focused: true,
                ..egui::RawInput::default()
            };
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(options.scale);
            view.art.clear();
            let out = ctx.run_ui(input, |ui| {
                view.motion.begin(10.0, true);
                view.show(ui, now);
            });
            let shapes = ctx.tessellate(out.shapes, out.pixels_per_point);
            let mut textures = out.textures_delta;
            painter.clear(size, [0.0, 0.0, 0.0, 1.0]);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
            painter.paint_and_update_textures(size, out.pixels_per_point, &shapes, &mut textures);
        }
        let image = painter.read_screen_rgba(size);
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.delete_framebuffer(target);
        gl.delete_texture(texture);
        painter.destroy();
        save(path, size, &image).map_err(|error| format!("{}: {error}", path.display()))
    }
}

fn save(path: &std::path::Path, size: [u32; 2], image: &egui::ColorImage) -> std::io::Result<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, size[0], size[1]);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let data: Vec<u8> = image
        .pixels()
        .iter()
        .flat_map(|pixel| [pixel.r(), pixel.g(), pixel.b()])
        .collect();
    let mut writer = encoder.write_header().map_err(std::io::Error::other)?;
    writer
        .write_image_data(&data)
        .map_err(std::io::Error::other)
}
