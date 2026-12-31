//! Bunni's colours (Swift: DiscordColors, BunniTheme's own look), light and dark, and its gradients.

use eframe::egui::Color32;

pub fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// A colour with an opacity, blended as the Mac does it (sRGB, not linear).
pub fn alpha(color: Color32, alpha: f32) -> Color32 {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let a = f32::from(a) / 255.0 * alpha.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(r, g, b, (a * 255.0).round() as u8)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

/// SwiftUI's `.brightness`: every channel up by `by`.
pub fn brighter(color: Color32, by: f32) -> Color32 {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let up = |x: u8| (f32::from(x) + 255.0 * by).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(up(r), up(g), up(b), a)
}

pub const PICK: Color32 = Color32::from_rgb(255, 128, 64);
pub const ON_ACCENT: Color32 = Color32::from_rgb(28, 28, 32);
pub const AMBER: Color32 = Color32::from_rgb(255, 184, 92);
pub const FILL: Color32 = Color32::from_rgb(236, 106, 46);
pub const FILL_HOVER: Color32 = Color32::from_rgb(246, 120, 58);
pub const ONLINE: Color32 = Color32::from_rgb(35, 165, 90);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
}

macro_rules! pairs {
    ($($name:ident: $dark:expr, $light:expr;)*) => {
        $(pub fn $name(self) -> Color32 {
            let (d, l): ((u8, u8, u8), (u8, u8, u8)) = ($dark, $light);
            self.pair(d, l)
        })*
    };
}

impl Theme {
    pub const DARK: Self = Self { dark: true };

    pub fn pair(self, dark: (u8, u8, u8), light: (u8, u8, u8)) -> Color32 {
        let (r, g, b) = if self.dark { dark } else { light };
        rgb(r, g, b)
    }

    pairs! {
        ground: (27, 17, 32), (255, 240, 246);
        popout: (35, 36, 40), (255, 255, 255);
        card: (71, 71, 77), (239, 240, 243);
        title: (242, 243, 245), (6, 6, 7);
        text: (219, 222, 225), (49, 51, 56);
        muted: (181, 186, 193), (78, 80, 88);
        timer: (134, 197, 153), (30, 122, 64);
        button: (97, 98, 106), (222, 224, 229);
        button_text: (255, 255, 255), (36, 37, 41);
        tile: (43, 45, 49), (242, 243, 245);
        stage: (30, 31, 34), (232, 233, 238);
        good: (94, 214, 160), (18, 130, 80);
        warning: (255, 110, 100), (198, 44, 34);
        news: (255, 110, 110), (204, 46, 46);
        in_match: (110, 170, 255), (36, 100, 206);
        voice: (96, 206, 222), (0, 124, 148);
        glow: (255, 170, 120), (214, 92, 32);
        accent: (255, 150, 96), (222, 96, 36);
        link: (255, 152, 104), (186, 70, 16);
        power: (90, 220, 140), (26, 140, 72);
        cover: (23, 24, 27), (244, 244, 247);
        red: (255, 66, 69), (255, 56, 60);
        shadow: (0, 0, 0), (60, 20, 40);
    }

    /// Words in a shade: a cool white on dark; on light black, a little stronger.
    pub fn ink(self, a: f32) -> Color32 {
        if self.dark {
            alpha(rgb(235, 235, 245), a)
        } else {
            alpha(Color32::BLACK, (1.15 * a).min(1.0))
        }
    }

    /// The Mac's label colour on light, white on dark.
    pub fn bright(self) -> Color32 {
        if self.dark {
            Color32::WHITE
        } else {
            alpha(Color32::BLACK, 0.85)
        }
    }

    pub fn body(self) -> Color32 {
        if self.dark {
            alpha(Color32::WHITE, 0.92)
        } else {
            alpha(Color32::BLACK, 0.85)
        }
    }

    /// A thin layer over the ground: white on dark, black on light.
    pub fn veil(self, a: f32) -> Color32 {
        alpha(
            if self.dark {
                Color32::WHITE
            } else {
                Color32::BLACK
            },
            a,
        )
    }

    pub fn raised(self) -> Color32 {
        alpha(Color32::WHITE, if self.dark { 0.16 } else { 0.95 })
    }
}

/// A gradient's colours at 0 to 1.
pub type Stops = Vec<(f32, Color32)>;

pub fn at(stops: &[(f32, Color32)], x: f32) -> Color32 {
    let Some(next) = stops.iter().position(|stop| stop.0 >= x) else {
        return stops.last().map_or(Color32::TRANSPARENT, |stop| stop.1);
    };
    if next == 0 {
        return stops[0].1;
    }
    let (a, b) = (stops[next - 1], stops[next]);
    mix(a.1, b.1, (x - a.0) / (b.0 - a.0).max(1e-6))
}

/// The ribbon: amber, orange, pink, violet, orange, amber, blended "in oklch", eight steps between each two.
pub fn ribbon() -> Stops {
    let points: Vec<_> = [
        (255.0, 184.0, 92.0),
        (255.0, 128.0, 64.0),
        (255.0, 92.0, 138.0),
        (214.0, 98.0, 230.0),
        (236.0, 106.0, 46.0),
        (255.0, 184.0, 92.0),
    ]
    .map(|(r, g, b): (f64, f64, f64)| oklch::point(r / 255.0, g / 255.0, b / 255.0))
    .into();
    let mut stops = Stops::new();
    for (index, pair) in points.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        let mut turn = (b.2 - a.2) % std::f64::consts::TAU;
        if turn > std::f64::consts::PI {
            turn -= std::f64::consts::TAU;
        }
        if turn < -std::f64::consts::PI {
            turn += std::f64::consts::TAU;
        }
        for step in 0..8 {
            let t = f64::from(step) / 8.0;
            stops.push((
                ((index as f64 + t) / 5.0) as f32,
                oklch::color(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + turn * t),
            ));
        }
    }
    stops.push((1.0, rgb(255, 184, 92)));
    stops
}

/// The marching outline's colours, from the card's bottom to its top.
pub const OUTLINE: [(f32, Color32); 5] = [
    (0.0, AMBER),
    (0.3, Color32::from_rgb(255, 140, 70)),
    (0.55, Color32::from_rgb(255, 112, 104)),
    (0.8, Color32::from_rgb(255, 92, 138)),
    (1.0, Color32::from_rgb(214, 98, 230)),
];

/// The banner's sweep, indigo to violet to pink, blended straight through OKLab.
pub fn banner() -> Stops {
    let points = [
        (0.42_f64, 0.15_f64, 285.0_f64, 0.0_f64),
        (0.52, 0.19, 315.0, 0.55),
        (0.6, 0.19, 345.0, 1.0),
    ];
    let flat = |p: (f64, f64, f64, f64)| {
        let h = p.2.to_radians();
        (p.0, p.1 * h.cos(), p.1 * h.sin(), p.3)
    };
    let mut stops = Stops::new();
    for pair in points.windows(2) {
        let (a, b) = (flat(pair[0]), flat(pair[1]));
        for step in 0..=8 {
            let t = f64::from(step) / 8.0;
            let (x, y) = (a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t);
            stops.push((
                (a.3 + (b.3 - a.3) * t) as f32,
                oklch::color(a.0 + (b.0 - a.0) * t, x.hypot(y), y.atan2(x)),
            ));
        }
    }
    stops
}

/// sRGB to OKLCH and back; channels out of range are clipped.
mod oklch {
    use eframe::egui::Color32;

    pub fn point(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
        let linear = |x: f64| {
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        let (r, g, b) = (linear(r), linear(g), linear(b));
        let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
        let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
        let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
        let lightness = 0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s;
        let a = 1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s;
        let b = 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s;
        (lightness, a.hypot(b), b.atan2(a))
    }

    pub fn color(lightness: f64, chroma: f64, hue: f64) -> Color32 {
        let (a, b) = (chroma * hue.cos(), chroma * hue.sin());
        let l = (lightness + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
        let m = (lightness - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
        let s = (lightness - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
        let encoded = |x: f64| {
            let x = if x <= 0.003_130_8 {
                12.92 * x
            } else {
                1.055 * x.powf(1.0 / 2.4) - 0.055
            };
            (x.clamp(0.0, 1.0) * 255.0).round() as u8
        };
        Color32::from_rgb(
            encoded(4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s),
            encoded(-1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s),
            encoded(-0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701_0 * s),
        )
    }
}
