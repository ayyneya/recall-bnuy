//! The two faces: the interface's (the Mac's own SF Pro, read from the system at run time and never bundled; Inter
//! elsewhere) and the card's Noto Sans, Bunni's stand-in for Discord's font.

use eframe::egui::{
    epaint::{text::VariationCoords, FontColorTransferFunction},
    text::{LayoutJob, TextFormat, TextWrapping},
    Color32, Context, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Galley, Painter,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const NOTO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/noto.ttf"));
const INTER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/inter.ttf"));
/// SF Pro, variable in weight and optical size.
const MAC_FONT: &str = "/System/Library/Fonts/SFNS.ttf";

/// Whether the interface is set in SF Pro (its letter spacing differs from Inter's).
static MAC: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Ui,
    Card,
}

/// A text's setting: face, size, weight (the font's own axis), and letter spacing on top of the face's.
#[derive(Clone, Copy)]
pub struct Type {
    pub face: Face,
    pub size: f32,
    pub weight: f32,
    pub tracking: f32,
}

pub fn ui(size: f32, weight: u16) -> Type {
    Type {
        face: Face::Ui,
        size,
        weight: f32::from(weight),
        tracking: 0.0,
    }
}

pub fn card(size: f32, weight: u16) -> Type {
    Type {
        face: Face::Card,
        ..ui(size, weight)
    }
}

/// SF Pro's spacing by size in points (Apple's table; Core Text applies it by itself, egui doesn't).
const SF_TRACKING: [(f32, f32); 12] = [
    (9.0, 0.17),
    (10.0, 0.12),
    (11.0, 0.06),
    (12.0, 0.0),
    (13.0, -0.08),
    (14.0, -0.15),
    (15.0, -0.23),
    (16.0, -0.31),
    (17.0, -0.43),
    (18.0, -0.44),
    (20.0, -0.45),
    (24.0, 0.07),
];

/// What brings Inter to SF Pro's widths, measured on Bunni's screenshots.
const INTER_TRACKING: [(f32, f32); 7] = [
    (9.0, 0.0),
    (11.0, 0.0),
    (12.0, 0.0),
    (13.0, 0.0),
    (14.0, 0.0),
    (15.0, 0.0),
    (24.0, 0.0),
];

fn table(table: &[(f32, f32)], size: f32) -> f32 {
    let next = table
        .iter()
        .position(|entry| entry.0 >= size)
        .unwrap_or(table.len() - 1);
    if next == 0 || table[next].0 < size {
        return table[next].1;
    }
    let (a, b) = (table[next - 1], table[next]);
    a.1 + (b.1 - a.1) * (size - a.0) / (b.0 - a.0)
}

impl Type {
    pub fn track(self, tracking: f32) -> Self {
        Self { tracking, ..self }
    }

    fn spacing(self) -> f32 {
        self.tracking
            + match self.face {
                Face::Card => 0.0,
                Face::Ui if MAC.load(Ordering::Relaxed) => table(&SF_TRACKING, self.size),
                Face::Ui => table(&INTER_TRACKING, self.size),
            }
    }

    /// A line's height and its baseline below the line's top (Swift: DesignText.line): ascent and descent rounded to
    /// the half point, a CSS line height adding half above. SF Pro's own numbers also where Inter stands in, so
    /// everything sits where Bunni has it.
    pub fn line(self, height: Option<f32>) -> (f32, f32) {
        let (up, down) = match self.face {
            Face::Ui => (0.966_8, 0.241_4),
            Face::Card => (1.069, 0.293),
        };
        let half = |x: f32| (x * 2.0).round() / 2.0;
        let (up, down) = (half(up * self.size), half(down * self.size));
        let height = height.unwrap_or(up + down);
        (height, up + (height - up - down + 0.001).floor() / 2.0)
    }

    pub fn galley(self, painter: &Painter, text: &str) -> Arc<Galley> {
        let axes: Vec<(&[u8; 4], f32)> = match self.face {
            Face::Card => vec![(b"wght", self.weight)],
            Face::Ui => vec![
                (b"wght", self.weight),
                // Below its range the font holds its text design by itself.
                (b"opsz", self.size),
            ],
        };
        let family = match self.face {
            Face::Ui => FontFamily::Proportional,
            Face::Card => FontFamily::Name("card".into()),
        };
        let format = TextFormat {
            font_id: FontId::new(self.size, family),
            extra_letter_spacing: self.spacing(),
            color: Color32::PLACEHOLDER,
            coords: VariationCoords::new(axes),
            ..TextFormat::default()
        };
        let mut job = LayoutJob::single_section(text.to_owned(), format);
        job.wrap = TextWrapping::no_max_width();
        painter.layout_job(job)
    }
}

/// The Mac's font file, mapped rather than read: only the pages used count, and the system shares them.
#[cfg(target_os = "macos")]
fn mac_font() -> Option<&'static [u8]> {
    let file = std::fs::File::open(MAC_FONT).ok()?;
    // SAFETY: a file of the sealed system volume; nothing changes it while the system runs.
    let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    Some(&Box::leak(Box::new(map))[..])
}

#[cfg(not(target_os = "macos"))]
fn mac_font() -> Option<&'static [u8]> {
    let _ = MAC_FONT;
    None
}

/// Gives a context the fonts; `inter` keeps to the bundled one on a Mac too.
pub fn install(ctx: &Context, inter: bool) {
    let mut fonts = FontDefinitions::empty();
    let plain = |data: &'static [u8]| {
        Arc::new(FontData::from_static(data).tweak(FontTweak {
            hinting: Some(false),
            ..FontTweak::default()
        }))
    };
    let mac = if inter { None } else { mac_font() };
    MAC.store(mac.is_some(), Ordering::Relaxed);
    fonts
        .font_data
        .insert("ui".into(), plain(mac.unwrap_or(INTER)));
    fonts.font_data.insert("noto".into(), plain(NOTO));
    fonts
        .families
        .insert(FontFamily::Proportional, vec!["ui".into(), "noto".into()]);
    fonts.families.insert(
        FontFamily::Name("card".into()),
        vec!["noto".into(), "ui".into()],
    );
    fonts
        .families
        .insert(FontFamily::Monospace, vec!["noto".into()]);
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|style| {
        style.visuals.text_options.font_hinting = false;
        style.visuals.text_options.color_transfer_function = FontColorTransferFunction::Off;
    });
}

pub fn is_mac_font() -> bool {
    MAC.load(Ordering::Relaxed)
}
