//! The window's sheet, 540 by 760 points: the ground and its glow, the header, the stage with the card, and the page
//! under it. Bunni's Swift gives every number (DiscordSettings.swift, DiscordEditor.swift).

use crate::art::Art;
use crate::draw::{rect, Pen};
use crate::fonts::ui as face;
use crate::model::{Device, Model, Page, Scene, Slot};
use crate::motion::{mix, Ease, Key, Loop, Motion};
use crate::theme::{self, alpha, Stops, Theme};
use eframe::egui::{pos2, vec2, Color32, Id, Pos2, Rect, Sense, Ui, Vec2, ViewportCommand};
use ow_presence::settings::PresenceLevel;
use ow_presence::Millis;

pub const SIZE: Vec2 = vec2(540.0, 760.0);
pub const LEFT: f32 = 28.0;
pub const RIGHT: f32 = 512.0;
const STAGE_TOP: f32 = 88.0;
const STAGE_HOME: f32 = 396.0;
const STAGE_EDITOR: f32 = 252.0;

pub struct View {
    pub model: Model,
    pub motion: Motion,
    pub art: Art,
    pub ribbon: Stops,
    pub theme: Theme,
    /// The stage in the page's own colours, as Bunni 1.6.7.2 had it in light mode; dark always since.
    pub stage_follows: bool,
    /// Everything laid out on whole points, as Bunni's own screenshots are, rather than on the screen's pixels.
    pub whole_points: bool,
    /// A light card on the dark stage of a light page. Bunni's comments say so, but its dark `colorScheme` is set round
    /// the whole stage (DiscordEditor.swift, CardStage), so the card is dark too.
    pub card_light: bool,
    /// The pop-out's shadow above it, as in Bunni's own screenshots: the way those were taken turns shadows over. On the
    /// Mac's screen it falls.
    pub shadow_up: bool,
    /// The level and the part the marks glide from.
    pub level_from: PresenceLevel,
    pub slot_from: Slot,
    /// The card stands still as it was when switched off.
    pub off_since: Option<Millis>,
    /// Where Customize's word is, for its sparks, and where the card is.
    pub word: Rect,
    pub card: Rect,
}

#[derive(Clone, Copy, Default)]
pub struct Hit {
    pub over: bool,
    pub clicked: bool,
}

/// What's under the pointer, pressed or not; `rect` where it's drawn.
pub fn hit(ui: &Ui, pen: &Pen, key: Key, rect: Rect) -> Hit {
    let rect = rect.translate(pen.at).intersect(pen.p.clip_rect());
    if !rect.is_positive() {
        return Hit::default();
    }
    let found = ui.interact(rect, Id::unique(key), Sense::click());
    Hit {
        over: found.hovered(),
        clicked: found.clicked(),
    }
}

impl View {
    pub fn new(opened: Millis, theme: Theme) -> Self {
        Self {
            model: Model::new(opened),
            motion: Motion::default(),
            art: Art::new(),
            ribbon: theme::ribbon(),
            theme,
            stage_follows: false,
            whole_points: false,
            card_light: false,
            shadow_up: false,
            level_from: PresenceLevel::STANDARD,
            slot_from: Slot::LineTwo,
            off_since: None,
            word: Rect::ZERO,
            card: Rect::ZERO,
        }
    }

    /// The colours of what sits on the stage.
    pub fn on_stage(&self) -> Theme {
        if self.stage_follows {
            self.theme
        } else {
            Theme::DARK
        }
    }

    /// The colours of the pop-out and its card.
    fn on_card(&self) -> Theme {
        if self.card_light {
            self.theme
        } else {
            self.on_stage()
        }
    }

    /// How far a hover has come (0.25 s).
    pub fn hover(&self, key: Key, over: bool) -> f32 {
        self.motion
            .toward(key, f32::from(u8::from(over)), 0.25, Ease::EASE_OUT)
    }

    pub fn open(&mut self, page: Page) {
        if self.model.page != page {
            self.model.page = page;
            self.motion.begin_run(("page", 0));
            self.motion.begin_run(("picked", 0));
            self.motion.begin_run(("outline-in", 0));
        }
    }

    pub fn pick(&mut self, slot: Slot) {
        if self.model.slot != slot {
            self.slot_from = self.model.slot;
            self.model.slot = slot;
            self.model.scroll = 0.0;
            self.motion.place(("scroll", 0), 0.0);
            self.motion.begin_run(("rail", 0));
            self.motion.begin_run(("picked", 0));
        }
    }

    pub fn set_power(&mut self, on: bool, now: Millis) {
        self.model.power = on;
        self.off_since = (!on).then_some(now);
    }

    pub fn choose(&mut self, level: PresenceLevel, now: Millis) {
        if !self.model.power {
            self.set_power(true, now);
        }
        if self.model.level != level {
            self.level_from = self.model.level;
            self.model.level = level;
            self.motion.begin_run(("level", 0));
            if level == PresenceLevel::Custom {
                self.motion.begin_run(("flow", 0));
            }
        } else if level == PresenceLevel::Custom {
            self.open(Page::Customize);
        }
    }

    /// The whole sheet at a moment.
    pub fn show(&mut self, ui: &Ui, now: Millis) {
        let sheet = Rect::from_min_size(Pos2::ZERO, SIZE);
        // The art is lent to the pen while the rest of the view changes.
        let art = std::mem::replace(&mut self.art, Art::empty());
        let pen = Pen {
            p: ui.painter().with_clip_rect(ui.max_rect()),
            art: &art,
            th: self.theme,
            page: self.theme,
            at: Vec2::ZERO,
            grid: if self.whole_points {
                1.0
            } else {
                ui.ctx().pixels_per_point()
            },
        };
        self.ground(&pen, ui.max_rect().union(sheet));

        let home = self.model.page == Page::Discord;
        let homely = self
            .motion
            .toward(("home", 0), f32::from(u8::from(home)), 0.52, Ease::OUT);
        self.header(ui, &pen);

        let height = mix(STAGE_EDITOR, STAGE_HOME, f64::from(homely));
        let stage = rect(LEFT, STAGE_TOP, RIGHT - LEFT, height);

        // The page coming in starts where the stage's foot still is, 22 points further, and fades in.
        let come = self
            .motion
            .running(("page", 0), 0.52)
            .map_or(1.0, |t| Ease::OUT.at(t / 0.52)) as f32;
        let rest = if home { STAGE_HOME } else { STAGE_EDITOR };
        let further = if home { -22.0 } else { 22.0 };
        let coming = pen
            .faded(come)
            .moved(vec2(0.0, height - rest + further * (1.0 - come)));
        if home {
            self.home(ui, &coming, now);
        } else {
            self.editor(ui, &coming, &pen, now);
        }
        self.stage(ui, &pen, stage, homely, now);
        if home {
            self.flow(&pen);
        }
        drop(pen);
        self.art = art;
    }

    fn ground(&self, pen: &Pen, all: Rect) {
        pen.fill(all, 0.0, self.theme.ground());
        // Two soft lights, laid on the ground here: as sheets of their own, faint as they are, each would be rounded to
        // a few steps of colour that show as rings.
        let lights = [
            (pos2(228.4, 0.0), 213.2, theme::PICK, 0.13),
            (pos2(332.4, 25.2), 239.4, theme::rgb(255, 92, 138), 0.08),
        ];
        pen.shaded(rect(10.0, 0.0, 520.0, 210.0), 10.0, |at| {
            lights.iter().fold(
                self.theme.ground(),
                |under, (center, radius, color, most)| {
                    let near = (1.0 - at.distance(*center) / radius).max(0.0);
                    theme::mix(under, *color, most * near)
                },
            )
        });
    }

    /// A link in the breadcrumb or a panel; its width.
    pub fn link(&self, ui: &Ui, pen: &Pen, key: Key, x: f32, cy: f32, text: &str) -> (f32, bool) {
        let set = face(12.0, 600);
        let width = pen.width(text, set);
        let hit = hit(
            ui,
            pen,
            key,
            Rect::from_center_size(pos2(x + width / 2.0, cy), vec2(width, 18.0)),
        );
        let color = if hit.over {
            pen.th.bright()
        } else {
            pen.th.link()
        };
        pen.label(x, cy, text, set, color);
        (width, hit.clicked)
    }

    fn header(&mut self, ui: &Ui, pen: &Pen) {
        let th = pen.th;
        // 52 points, its foot at 74: the title's 32, 7 between, the breadcrumb.
        let cy = 35.0 - face(12.0, 600).line(None).0 / 2.0;
        let (wide, _) = self.link(ui, pen, ("crumb", 0), LEFT, cy, "Settings");
        let title = 58.0;
        if self.model.page == Page::Discord {
            pen.label(
                LEFT,
                title,
                "Discord",
                face(24.0, 700).track(-0.7),
                th.body(),
            );
            return;
        }
        let x = LEFT + wide + 5.0;
        pen.icon(
            pos2(x + 5.5, cy),
            "lucide:chevron-right",
            11.0,
            th.ink(0.55),
        );
        if self.link(ui, pen, ("crumb", 1), x + 16.0, cy, "Discord").1 {
            self.open(Page::Discord);
        }
        pen.fill(
            rect(LEFT, title - 15.0, 30.0, 30.0),
            9.0,
            alpha(th.accent(), 0.12),
        );
        pen.icon(pos2(LEFT + 15.0, title), "rc:cards", 18.0, th.link());
        let wide = pen.label(
            LEFT + 44.0,
            title,
            "Default",
            face(24.0, 700).track(-0.7),
            th.body(),
        );
        pen.icon(
            pos2(LEFT + 44.0 + wide + 22.0, title),
            "lucide:chevron-down",
            16.0,
            th.ink(0.45),
        );
    }

    // The stage

    fn stage(&mut self, ui: &Ui, pen: &Pen, stage: Rect, homely: f32, now: Millis) {
        let on = self.on_stage();
        let home = self.model.page == Page::Discord;
        let power = self.model.power;
        pen.fill(stage, 20.0, on.stage());
        let inner = pen.clipped(stage);
        // The dots keep their places as the stage changes height.
        inner.dots(stage.shrink(1.0), on.veil(0.05));

        // Off, what's on the stage blurs away under a cover.
        let off = self.motion.toward(
            ("off", 0),
            f32::from(u8::from(home && !power)),
            0.3,
            Ease::EASE_OUT,
        );
        if off < 1.0 {
            self.on_the_stage(ui, &inner.faded(1.0 - off), stage, homely, now);
        } else if self.card == Rect::ZERO {
            // Opened switched off: only to know where the card is.
            self.on_the_stage(ui, &inner.faded(0.0), stage, homely, now);
        }
        if off > 0.0 {
            self.blurred(&inner.faded(off), stage);
            self.cover(ui, &inner.faded(off), stage, now);
        }
        pen.border(stage, 20.0, 1.0, on.veil(0.06));
        self.bars(ui, &pen.themed(on), home, now);
    }

    fn on_the_stage(&mut self, ui: &Ui, pen: &Pen, stage: Rect, homely: f32, now: Millis) {
        let pen = &pen.themed(self.on_card());
        let phone = self.model.page == Page::Customize && self.model.device == Device::Phone;
        let shown = self.motion.toward(
            ("phone", 0),
            f32::from(u8::from(phone)),
            0.3,
            Ease::EASE_OUT,
        );
        if shown < 1.0 {
            self.desktop(ui, &pen.faded(1.0 - shown), stage, homely, now);
        }
        if shown > 0.0 {
            self.phone(ui, &pen.faded(shown), stage, now);
        }
    }

    /// The chips along the stage's top.
    fn bars(&mut self, ui: &Ui, pen: &Pen, home: bool, now: Millis) {
        let th = pen.th;
        let power = self.model.power;
        let (top, cy) = (STAGE_TOP + 9.0, STAGE_TOP + 22.0);
        let small = face(11.0, 600);

        pen.fill(rect(39.0, top, 26.0, 26.0), 8.0, th.veil(0.05));
        pen.icon(pos2(52.0, cy), "ic:baseline-discord", 16.0, th.ink(0.45));
        let hint = "Point at pictures";
        if home {
            let wide = pen.label(71.0, cy, "In Discord", small.track(0.44), th.ink(0.45));
            if power {
                self.chip(pen, 71.0 + wide + 6.0, cy, "lucide:mouse", hint, true);
            }
        } else {
            self.device(ui, pen, top);
            if self.model.device == Device::Phone {
                self.chip(
                    pen,
                    LEFT + 153.0,
                    cy,
                    "lucide:smartphone",
                    "No hover or buttons",
                    false,
                );
            } else {
                self.chip(pen, LEFT + 164.0, cy, "lucide:mouse", hint, true);
            }
        }

        let mut right = 501.0;
        if home {
            let button = rect(475.0, top, 26.0, 26.0);
            let hit = hit(ui, pen, ("power", 0), button);
            pen.fill(button, 8.0, th.veil(if power { 0.06 } else { 0.1 }));
            pen.icon(
                button.center(),
                "lucide:power",
                14.0,
                if power { th.power() } else { th.ink(0.6) },
            );
            if hit.clicked {
                self.set_power(!power, now);
            }
            right = 471.0;
        }
        if self.model.level != PresenceLevel::Normal && power {
            self.scene(ui, pen, right, top);
        }
    }

    /// A quiet chip, its icon nudging every 2.6 seconds.
    fn chip(&self, pen: &Pen, x: f32, cy: f32, icon: &str, text: &str, nudge: bool) {
        let th = pen.th;
        let set = face(11.0, 600);
        let wide = pen.width(text, set);
        pen.fill(rect(x, cy - 12.0, 34.0 + wide, 24.0), 7.0, th.veil(0.06));
        let mut shift = 0.0;
        if nudge {
            let t = self.motion.endless(Loop::Nudge) % 2.6;
            let ease = |t: f64| Ease::EASE_IN_OUT.at(t / 0.26);
            shift = match t {
                t if t < 1.82 => 0.0,
                t if t < 2.08 => ease(t - 1.82),
                t if t < 2.34 => 1.0 - 2.0 * ease(t - 2.08),
                t => ease(t - 2.34) - 1.0,
            } as f32;
        }
        pen.icon(pos2(x + 13.0 + shift, cy - shift), icon, 12.0, th.glow());
        pen.label(x + 25.0, cy, text, set, th.ink(0.62));
    }

    fn device(&mut self, ui: &Ui, pen: &Pen, top: f32) {
        let th = pen.th;
        let set = face(11.5, 600);
        let choices = [
            (Device::Desktop, "lucide:monitor", "Desktop"),
            (Device::Phone, "lucide:smartphone", "Phone"),
        ];
        let widths = choices.map(|(device, icon, name)| {
            let icon = self_icon(pen, icon);
            if device == self.model.device {
                7.0 + icon + 5.0 + pen.width(name, set) + 9.0
            } else {
                12.0 + icon
            }
        });
        pen.fill(
            rect(71.0, top, widths[0] + widths[1] + 6.0, 26.0),
            8.0,
            th.veil(0.05),
        );
        let mut x = 73.0;
        for (index, (device, icon, name)) in choices.into_iter().enumerate() {
            let on = device == self.model.device;
            let button = rect(x, top + 2.0, widths[index], 22.0);
            let (pad, color) = if on {
                pen.fill(button, 6.0, th.raised());
                (7.0, th.bright())
            } else {
                (6.0, th.ink(0.45))
            };
            let wide = self_icon(pen, icon);
            let cy = button.center().y;
            pen.icon(pos2(x + pad + wide / 2.0, cy), icon, 13.0, color);
            if on {
                pen.label(x + pad + wide + 5.0, cy, name, set, color);
            }
            if hit(ui, pen, ("device", index), button).clicked {
                self.model.device = device;
            }
            x += widths[index] + 2.0;
        }
    }

    /// Where the player is; a click tries the next.
    fn scene(&mut self, ui: &Ui, pen: &Pen, right: f32, top: f32) {
        let th = pen.th;
        let scene: Scene = self.model.scene;
        let set = face(11.5, 600);
        let (icon, size, name) = if scene.in_match() {
            ("ph:sword-fill", 12.5, "In a Match")
        } else {
            ("ph:squares-four-fill", 14.0, "In Menus")
        };
        let voice = scene.voice();
        let and = pen.width("&", set);
        let mut wide = 8.0 + size + 6.0 + pen.width(name, set) + 9.0;
        if voice {
            wide += 6.0 + and + 6.0 + 14.0 + 6.0 + pen.width("Voice", set);
        }
        let chip = rect(right - wide, top, wide, 26.0);
        let hit = hit(ui, pen, ("scene", 0), chip);
        let over = self.hover(("scene", 0), hit.over);
        pen.fill(chip, 8.0, th.veil(0.06 * over));
        // Another state rolls in from five points below.
        let come = self
            .motion
            .running(("scene", 0), 0.28)
            .map_or(1.0, |t| Ease::OUT.at(t / 0.28)) as f32;
        let pen = pen
            .faded(0.2 + 0.8 * come)
            .moved(vec2(0.0, 5.0 * (1.0 - come)));
        let color = th.ink(0.5 + 0.35 * over);
        let cy = chip.center().y;
        let mut x = chip.min.x + 8.0;
        pen.icon(pos2(x + size / 2.0, cy), icon, size, color);
        x += size + 6.0;
        x += pen.label(x, cy, name, set, color) + 6.0;
        if voice {
            pen.label(x, cy, "&", set, alpha(color, 0.6));
            x += and + 6.0;
            pen.icon(pos2(x + 7.0, cy), "ph:users-three-fill", 14.0, color);
            pen.label(x + 20.0, cy, "Voice", set, color);
        }
        if hit.clicked {
            self.model.scene = scene.next();
            self.motion.begin_run(("scene", 0));
        }
    }

    /// The pop-out blurred by 18 points: its boxes as light spreads them (egui has no blur of what's drawn).
    fn blurred(&self, pen: &Pen, stage: Rect) {
        let th = self.on_card();
        let card = self.card;
        let shell = Rect::from_min_max(card.min - vec2(10.0, 110.0), card.max + vec2(10.0, 10.0))
            .intersect(stage);
        pen.shadow(shell, 18.0, th.popout());
        pen.shadow(
            rect(shell.min.x, shell.min.y, shell.width(), 58.0),
            18.0,
            theme::rgb(128, 62, 176),
        );
        pen.shadow(card, 18.0, th.card());
    }

    fn cover(&mut self, ui: &Ui, pen: &Pen, stage: Rect, now: Millis) {
        let th = self.on_stage();
        let pen = &pen.themed(th);
        let cover = th.cover();
        // Lightest in the middle, out to the stage's edges, the same past them.
        pen.fill_from_middle(
            stage,
            20.0,
            &[
                (0.0, alpha(cover, 0.7)),
                (0.7, alpha(cover, 0.72)),
                (0.8, alpha(cover, 0.8)),
                (0.9, alpha(cover, 0.89)),
                (1.0, alpha(cover, 0.94)),
                (1.5, alpha(cover, 0.94)),
            ],
        );
        let cx = stage.center().x;
        // 22 + 8 + 17 + 8 + 54 + 8 + 6 + 30
        let title = face(14.0, 600);
        let high = title.line(None).0;
        let mut y = stage.center().y - (22.0 + 8.0 + high + 8.0 + 54.0 + 14.0 + 30.0) / 2.0;
        pen.icon(pos2(cx, y + 11.0), "lucide:power-off", 22.0, th.ink(0.6));
        y += 30.0;
        pen.centered(
            pos2(cx, y + high / 2.0),
            "Discord activity is off",
            title,
            th.body(),
        );
        y += high + 8.0;
        let lines = pen.paragraph(
            cx - 150.0,
            y,
            "Recall stops reading the game log and disconnects from Discord: nothing stays loaded. When on, it uses well under 0.1% of your CPU.",
            face(12.0, 400),
            18.0,
            300.0,
            eframe::egui::Align2::CENTER_TOP,
            th.ink(0.62),
        );
        y += lines as f32 * 18.0 + 14.0;
        let set = face(12.5, 700);
        let wide = pen.width("Turn on", set) + 28.0;
        if self.fill_button(
            ui,
            pen,
            ("turn-on", 0),
            rect(cx - wide / 2.0, y, wide, 30.0),
            9.0,
            "Turn on",
            set,
        ) {
            self.set_power(true, now);
        }
    }

    /// The design's orange button, a little lighter while pointed at.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_button(
        &self,
        ui: &Ui,
        pen: &Pen,
        key: Key,
        button: Rect,
        r: f32,
        text: &str,
        set: crate::fonts::Type,
    ) -> bool {
        let hit = hit(ui, pen, key, button);
        pen.fill(
            button,
            r,
            if hit.over {
                theme::FILL_HOVER
            } else {
                theme::FILL
            },
        );
        pen.centered(button.center(), text, set, Color32::WHITE);
        hit.clicked
    }

    pub fn close(ui: &Ui) {
        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
    }
}

fn self_icon(pen: &Pen, icon: &str) -> f32 {
    pen.art.icon_width(icon, 13.0)
}
