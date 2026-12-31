//! Discord's pop-out with the card in it, on a computer and on a phone (Swift: DiscordShell, DiscordCardView,
//! PhoneFrame), the marching outline and the light that starts it.

use crate::art::Picture;
use crate::draw::{rect, Pen};
use crate::fonts::card as face;
use crate::model::{clock, Card, Page, Slot};
use crate::motion::{mix, Ease, Loop};
use crate::theme::{self, alpha, rgb};
use crate::view::{hit, View};
use eframe::egui::{pos2, vec2, Color32, Pos2, Rect, Ui, Vec2};
use ow_presence::settings::PresenceLevel;
use ow_presence::Millis;

const WIDTH: f32 = 372.0;
/// Added to the weight of the card's letters on dark.
const DARK_HEAVIER: u16 = 30;

/// Where each part of the card is.
type Parts = Vec<(Slot, Rect)>;

/// A card's measures: on a computer, on a phone.
struct Cut {
    pad: Vec2,
    foot: f32,
    head: f32,
    playing: f32,
    gap: f32,
    picture: f32,
    badge: f32,
    inner: f32,
    beside: f32,
    name: (f32, f32),
    line: (f32, f32),
    between: f32,
    buttons: bool,
}

const DESKTOP: Cut = Cut {
    pad: vec2(12.0, 10.0),
    foot: 12.0,
    head: 18.0,
    playing: 13.0,
    gap: 8.0,
    picture: 64.0,
    badge: 28.0,
    inner: 22.0,
    beside: 12.0,
    name: (16.0, 20.0),
    line: (14.0, 18.0),
    between: 1.0,
    buttons: true,
};

const PHONE: Cut = Cut {
    pad: vec2(14.0, 14.0),
    foot: 14.0,
    head: 19.0,
    playing: 14.0,
    gap: 12.0,
    picture: 76.0,
    badge: 30.0,
    inner: 24.0,
    beside: 14.0,
    name: (17.0, 22.0),
    line: (15.0, 20.0),
    between: 0.0,
    buttons: false,
};

impl Cut {
    fn lines(&self, card: &Card) -> f32 {
        let lines = 1 + usize::from(card.line_one.is_some()) + usize::from(card.line_two.is_some());
        self.name.1 + lines as f32 * (self.line.1 + self.between)
    }

    fn height(&self, card: &Card) -> f32 {
        let buttons = if self.buttons && !card.buttons.is_empty() {
            self.gap + 32.0
        } else {
            0.0
        };
        self.pad.y + self.head + self.gap + self.lines(card).max(self.picture) + buttons + self.foot
    }
}

impl View {
    /// The pop-out, `homely` of the way from Customize's (the card alone) to the Discord page's (with the profile).
    pub fn desktop(&mut self, ui: &Ui, pen: &Pen, stage: Rect, homely: f32, now: Millis) {
        let th = pen.th;
        let home = self.model.page == Page::Discord;
        let shown_at = self.off_since.filter(|_| home).unwrap_or(now);
        let card = self.model.card(shown_at);
        let whole = DESKTOP.height(&card);
        // Another level changes the parts at once; the box follows over 0.32 s, cutting them.
        let height = if home && self.motion.running(("level", 0), 0.9).is_some() {
            self.motion
                .toward(("card", 0), whole, 0.32, Ease::Bezier(0.3, 0.75, 0.35, 1.0))
        } else {
            self.motion.toward(("card", 0), whole, 0.32, Ease::OUT)
        };

        let k = f64::from(homely);
        let (banner, top) = (58.0 * homely, mix(10.0, 52.0, k));
        let high = banner + top + height + 10.0;
        let middle = stage.min.y + 34.0 * (1.0 - homely) / 2.0 + stage.height() / 2.0;
        // On a whole step of the layout, as SwiftUI places it.
        let shell = rect(
            stage.center().x - WIDTH / 2.0,
            if (0.001..0.999).contains(&homely) {
                middle - high / 2.0
            } else {
                pen.up(middle - high / 2.0)
            },
            WIDTH,
            high,
        );

        pen.shadow(
            shell.translate(vec2(0.0, if self.shadow_up { -12.0 } else { 12.0 })),
            16.0,
            alpha(th.shadow(), 0.3),
        );
        if banner > 12.0 {
            // From under the banner, or its white shows as a hairline round the banner's corners.
            let mut under = shell;
            under.min.y += banner - 1.0;
            pen.fill_corners(under, [0.0, 0.0, 10.0, 10.0], th.popout());
        } else {
            pen.fill(shell, 10.0, th.popout());
        }
        if banner > 1.0 {
            let strip = rect(shell.min.x, shell.min.y, WIDTH, banner);
            pen.clipped(strip)
                .picture(Picture::Banner, rect(shell.min.x, shell.min.y, WIDTH, 58.0));
        }
        if homely > 0.0 {
            self.profile(&pen.faded(homely), pos2(shell.min.x, shell.min.y + banner));
        }

        let place = rect(
            shell.min.x + 10.0,
            shell.min.y + banner + top,
            WIDTH - 20.0,
            height,
        );
        self.card = place;
        pen.fill(place, 8.0, th.card());
        let parts = self.parts(
            &pen.clipped(place.expand(7.0)),
            &card,
            &DESKTOP,
            place.min,
            place.width(),
            shown_at,
        );
        for (index, (slot, part)) in parts.iter().enumerate() {
            if hit(ui, pen, ("part", index), *part).clicked {
                if home {
                    self.model.slot = *slot;
                    self.open(Page::Customize);
                } else {
                    self.pick(*slot);
                }
            }
        }
        if home {
            self.marching(pen, place);
        } else {
            self.picked(pen, &parts, place.min, 0);
        }
    }

    /// The picture with its dot, "You", the tag and the quote.
    fn profile(&self, pen: &Pen, at: Pos2) {
        let th = pen.th;
        let ring = at + vec2(12.0 + 38.0, -36.0 + 38.0);
        pen.circle(ring, 38.0, th.popout());
        pen.picture(
            Picture::Juno,
            Rect::from_center_size(ring, Vec2::splat(66.0)),
        );
        let dot = ring + vec2(38.0 - 3.0 - 11.0, 38.0 - 3.0 - 11.0);
        pen.circle(dot, 11.0, th.popout());
        pen.circle(dot, 7.0, theme::ONLINE);

        let (x, y) = (at.x + 98.0, at.y + 2.0);
        let (you, tag) = (face(18.0, 700), face(11.0, 400));
        pen.text(x, y, "You", you, Some(22.0), th.title());
        // Placed by the font's own width, not the layout's.
        let wide = pen.own_width("You", you);
        let drop = you.line(Some(22.0)).1 - tag.line(Some(14.0)).1;
        pen.text(
            x + wide + 7.0,
            y + drop,
            "#1 Juno player on Mac",
            tag,
            Some(14.0),
            th.muted(),
        );
        pen.text(
            x,
            y + 23.0,
            "i have no idea what is going on :3",
            face(12.0, 400),
            Some(15.0),
            th.muted(),
        );
    }

    /// The card's words and pictures, from its top left corner.
    fn parts(&self, pen: &Pen, card: &Card, cut: &Cut, at: Pos2, width: f32, now: Millis) -> Parts {
        let th = pen.th;
        // The Mac thickens light letters on the dark card more than the window's one setting does; closer together, they
        // stay as wide.
        let face = |size: f32, weight: u16| {
            if th.dark {
                face(size, weight + DARK_HEAVIER).track(-0.0035 * size)
            } else {
                face(size, weight)
            }
        };
        let mut parts = Parts::new();
        // A level's new parts fade in one after another.
        let since = self.motion.running(("level", 0), 0.9);
        let come = |delay: f64| since.map_or(1.0, |t| Ease::OutCubic.at((t - delay) / 0.4) as f32);
        let desktop = cut.buttons;
        let (left, right) = (at.x + cut.pad.x, at.x + width - cut.pad.x);
        let head = at.y + cut.pad.y + cut.head / 2.0;
        pen.label(left, head, "Playing", face(cut.playing, 700), th.title());
        if desktop {
            pen.icon(
                pos2(right - 9.0, head),
                "mdi:dots-horizontal",
                18.0,
                th.text(),
            );
        }

        let lines = cut.lines(card);
        let row = lines.max(cut.picture);
        let top = at.y + cut.pad.y + cut.head + cut.gap;
        let picture = rect(
            left,
            top + (row - cut.picture) / 2.0,
            cut.picture,
            cut.picture,
        );
        pen.picture(Picture::Game, picture);
        parts.push((Slot::Image, picture));
        if card.badge {
            let back = if desktop { th.card() } else { th.tile() };
            let tile = if desktop { th.tile() } else { th.stage() };
            let badge = Rect::from_min_size(
                picture.max + Vec2::splat(6.0 - cut.badge),
                Vec2::splat(cut.badge),
            );
            pen.circle(badge.center(), cut.badge / 2.0, back);
            pen.circle(badge.center(), cut.inner / 2.0, tile);
            pen.picture(
                Picture::MacBadge,
                Rect::from_center_size(badge.center(), Vec2::splat(cut.inner)),
            );
            parts.push((Slot::Badge, badge));
        }

        let x = picture.max.x + cut.beside;
        let mut y = top + (row - lines) / 2.0;
        pen.text(
            x,
            y,
            "Overwatch",
            face(cut.name.0, 600),
            Some(cut.name.1),
            th.title(),
        );
        y += cut.name.1 + cut.between;
        let (set, high) = (face(cut.line.0, 400), cut.line.1);
        for (slot, text, delay) in [
            (Slot::LineOne, &card.line_one, 0.0),
            (Slot::LineTwo, &card.line_two, 0.07),
        ] {
            if let Some(text) = text {
                let wide = pen
                    .faded(come(delay))
                    .text(x, y, text, set, Some(high), th.text());
                parts.push((slot, rect(x, y, wide, high)));
                y += high + cut.between;
            }
        }
        pen.icon(
            pos2(x + 8.0, y + high / 2.0),
            "mdi:controller",
            16.0,
            th.timer(),
        );
        let time = clock((now.div_euclid(1_000) - card.start).max(0));
        let wide = pen.text(x + 21.0, y, &time, set, Some(high), th.timer());
        parts.push((Slot::Timer, rect(x, y, 21.0 + wide, high)));

        if desktop && !card.buttons.is_empty() {
            let pen = pen.faded(come(0.15));
            let all = rect(left, top + row + cut.gap, right - left, 32.0);
            let count = card.buttons.len() as f32;
            let each = (all.width() - 8.0 * (count - 1.0)) / count;
            for (index, label) in card.buttons.iter().enumerate() {
                let button = rect(
                    all.min.x + index as f32 * (each + 8.0),
                    all.min.y,
                    each,
                    32.0,
                );
                pen.fill(button, 8.0, th.button());
                pen.centered(button.center(), label, face(14.0, 500), th.button_text());
            }
            parts.push((Slot::Buttons, all));
        }
        parts
    }

    /// The outline round the part being changed: it glides to another, then quiets down.
    /// `card` is its top left corner: the outline glides from part to part, and simply goes along when the card moves.
    fn picked(&self, pen: &Pen, parts: &Parts, card: Pos2, keys: usize) {
        let slot = self.model.slot;
        let Some((_, part)) = parts.iter().find(|part| part.0 == slot) else {
            return;
        };
        let text = matches!(slot, Slot::LineOne | Slot::LineTwo | Slot::Timer);
        let (pad, r) = match slot {
            _ if text => (vec2(6.0, 1.0), 5.0),
            Slot::Badge => (Vec2::splat(4.0), part.height() / 2.0 + 4.0),
            _ => (Vec2::splat(4.0), 10.0),
        };
        let to = part.expand2(pad).translate(-card.to_vec2());
        let ease = Ease::Bezier(0.33, 1.0, 0.68, 1.0);
        // As Customize opens it's there at once, fading in after a moment.
        let opening = self.motion.running(("outline-in", 0), 0.36);
        let go = |index: usize, value: f32| {
            let key = ("outline", keys + index);
            if opening.is_some() {
                self.motion.place(key, value);
            }
            self.motion.toward(key, value, 0.3, ease)
        };
        let around = Rect::from_min_max(
            pos2(go(0, to.min.x), go(1, to.min.y)),
            pos2(go(2, to.max.x), go(3, to.max.y)),
        )
        .translate(card.to_vec2());
        let pen = &pen.faded(opening.map_or(1.0, |t| Ease::EASE_OUT.at((t - 0.1) / 0.26)) as f32);
        let quiet = self
            .motion
            .running(("picked", 0), 2.2)
            .map_or(1.0, |t| Ease::CSS.at((t - 1.3) / 0.9));
        pen.fill(around, r, alpha(theme::PICK, mix(0.13, 0.0, quiet)));
        pen.border(around, r, 1.5, alpha(theme::PICK, mix(0.8, 0.32, quiet)));
    }

    /// The card's edge from the bottom's middle, all round, or one side to the top's middle (-1 left, 1 right).
    fn edge(card: Rect, inset: f32, r: f32, side: i8) -> Vec<Pos2> {
        let box_ = card.shrink(inset);
        let (l, t, rt, b, middle) = (
            box_.min.x,
            box_.min.y,
            box_.max.x,
            box_.max.y,
            box_.center().x,
        );
        let mut line = vec![pos2(middle, b)];
        let mut arc = |center: Pos2, from: f32| {
            for step in 0..=12 {
                let angle = (from + 90.0 * step as f32 / 12.0).to_radians();
                line.push(center + vec2(angle.cos(), angle.sin()) * r);
            }
        };
        // Clockwise, as the Swift goes: bottom left, top left, top right, bottom right.
        arc(pos2(l + r, b - r), 90.0);
        arc(pos2(l + r, t + r), 180.0);
        if side == 0 {
            arc(pos2(rt - r, t + r), 270.0);
            arc(pos2(rt - r, b - r), 0.0);
            line.push(pos2(middle, b));
        } else {
            line.push(pos2(middle, t));
            if side == 1 {
                for point in &mut line {
                    point.x = 2.0 * middle - point.x;
                }
            }
        }
        line
    }

    /// Fine dashes marching round the card while it's the player's own; they divide it exactly.
    fn marching(&self, pen: &Pen, card: Rect) {
        let on = self.model.level == PresenceLevel::Custom && self.model.power;
        let (delay, length) = if on && self.motion.running(("flow", 0), 1.5).is_some() {
            (0.88, 0.38)
        } else {
            (0.0, if on { 0.38 } else { 0.22 })
        };
        let shown = self.motion.toward_after(
            ("marching", 0),
            f32::from(u8::from(on)),
            delay,
            length,
            if on { Ease::EASE_OUT } else { Ease::Linear },
        );
        if shown <= 0.0 {
            return;
        }
        let line = Self::edge(card, 0.75, 7.25, 0);
        let (w, h) = (card.width() - 16.0, card.height() - 16.0);
        let around = 2.0 * w + 2.0 * h + std::f32::consts::TAU * 7.25;
        let period = around / (around / 10.0).round().max(1.0);
        let march = self.motion.endless(Loop::March) / (1.2 * f64::from(period) / 10.0);
        pen.faded(0.9 * shown)
            .dashes(&line, 1.5, period, march.fract() as f32, |at| {
                theme::at(&theme::OUTLINE, (card.max.y - at.y) / card.height())
            });
    }

    /// Customize picked: sparks from the word, a light into the card, two strokes meeting at its top, their glow
    /// fading.
    pub fn flow(&self, pen: &Pen) {
        let Some(time) = self.motion.running(("flow", 0), 1.5) else {
            return;
        };
        if self.motion.still.get() {
            return;
        }
        let (from, card) = (self.word, self.card);
        let colors = [
            theme::AMBER,
            theme::FILL,
            rgb(255, 92, 138),
            rgb(214, 98, 230),
        ];
        let glow = |at: Pos2, r: f32, color: Color32, strength: f32| {
            let stops: Vec<_> = (0..=6)
                .map(|step| {
                    let x = step as f32 / 6.0;
                    (x, alpha(color, strength * (-4.5 * x * x).exp() * (1.0 - x)))
                })
                .collect();
            pen.radial(at, Vec2::splat(r), &stops);
        };
        for index in 0..7_usize {
            // The sparks' own chance, always the same.
            let chance = |which: usize| ((index * 4 + which) as f64 * 0.618_034 + 0.37).fract();
            let progress = time / (0.52 + chance(3) * 0.16);
            if progress >= 1.0 {
                continue;
            }
            let eased = Ease::Bezier(0.2, 0.7, 0.3, 1.0).at(progress);
            let angle = index as f64 / 7.0 * std::f64::consts::TAU + chance(0) * 0.6;
            let far = (18.0 + chance(1) * 14.0) * eased;
            let r = ((3.0 + chance(2) * 2.5) * (1.0 - 0.8 * eased) / 2.0) as f32;
            let at =
                from.center() + vec2((angle.cos() * far * 1.6) as f32, (angle.sin() * far) as f32);
            let color = alpha(colors[index % 4], 1.0 - eased as f32);
            glow(at, r + 7.0, color, 0.6);
            pen.circle(at, r, color);
        }
        if time < 0.44 {
            let progress = time / 0.44;
            let across = 1.0 - (1.0 - progress).powf(2.4);
            let up = if progress < 0.5 {
                4.0 * progress.powi(3)
            } else {
                1.0 - (2.0 - 2.0 * progress).powi(3) / 2.0
            };
            let at = pos2(
                mix(from.center().x, card.center().x, across),
                mix(from.min.y, card.max.y, up),
            );
            glow(at, 18.0, theme::FILL, 1.0);
            glow(at, 9.0, theme::AMBER, 1.0);
            pen.circle(at, 4.0 * (1.0 - 0.25 * progress as f32), rgb(255, 226, 190));
        } else {
            let time = time - 0.44;
            let drawn = Ease::Bezier(0.4, 0.0, 0.2, 1.0).at(time / 0.5) as f32;
            let fading = Ease::Bezier(0.42, 0.0, 1.0, 1.0).at(time / 0.95) as f32;
            let left = (2.0 * (1.0 - fading)).min(1.0);
            let color = |at: Pos2| theme::at(&theme::OUTLINE, (card.max.y - at.y) / card.height());
            for side in [-1, 1] {
                let line = Self::edge(card, 0.0, 8.0, side);
                for (width, strength) in [(14.0, 0.06), (9.0, 0.1), (5.0, 0.22), (2.0, 1.0)] {
                    pen.faded(left * strength)
                        .stroke_part(&line, width, drawn, color);
                }
            }
        }
    }

    /// A phone's top edge and notch round the card, running out under the stage.
    pub fn phone(&mut self, ui: &Ui, pen: &Pen, stage: Rect, now: Millis) {
        let th = pen.th;
        let card = self.model.card(now);
        let phone = rect(
            stage.center().x - 197.0,
            stage.min.y + 43.0,
            393.0,
            stage.height() - 43.0 + 30.0,
        );
        let radii = [44.0, 44.0, 0.0, 0.0];
        pen.fill_corners(phone, radii, rgb(58, 60, 66));
        let inside = Rect::from_min_max(
            phone.min + Vec2::splat(5.0),
            pos2(phone.max.x - 5.0, phone.max.y),
        );
        pen.fill_corners(
            inside,
            [39.0, 39.0, 0.0, 0.0],
            th.pair((26, 27, 30), (255, 255, 255)),
        );
        pen.fill(
            rect(phone.center().x - 60.0, phone.min.y + 14.0, 120.0, 26.0),
            13.0,
            Color32::BLACK,
        );
        let place = rect(
            phone.min.x + 21.0,
            phone.min.y + 41.0,
            phone.width() - 42.0,
            PHONE.height(&card),
        );
        pen.fill(place, 14.0, th.tile());
        let parts = self.parts(pen, &card, &PHONE, place.min, place.width(), now);
        for (index, (slot, part)) in parts.iter().enumerate() {
            if hit(ui, pen, ("phone-part", index), *part).clicked {
                self.pick(*slot);
            }
        }
        self.picked(pen, &parts, place.min, 4);
    }
}
