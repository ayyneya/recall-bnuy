//! The Discord page under its stage: the level's words, what the level shows, what's kept, and the buttons (Swift:
//! DiscordHome, LevelWords, DiscordRows).

use crate::draw::{rect, Pen};
use crate::fonts::ui as face;
use crate::model::{level_detail, level_title, Page};
use crate::motion::{Ease, Glide, Loop};
use crate::theme::{alpha, brighter, mix, rgb};
use crate::view::{hit, View, LEFT, RIGHT};
use eframe::egui::{pos2, vec2, Align2, Rect, Ui};
use ow_presence::settings::PresenceLevel;
use ow_presence::Millis;

const WORDS: f32 = 498.0;

impl View {
    pub fn home(&mut self, ui: &Ui, pen: &Pen, now: Millis) {
        let power = self.model.power;
        let dim = self.motion.toward(
            ("dim", 0),
            if power { 1.0 } else { 0.28 },
            0.35,
            Ease::EASE_OUT,
        );
        let quiet = pen.faded(dim);
        self.words(ui, &quiet, now);
        let about = if power {
            level_detail(self.model.level)
        } else {
            "Off. Nothing runs until you turn it back on."
        };
        quiet.paragraph(
            LEFT + 4.0,
            WORDS + 44.0,
            about,
            face(12.5, 400),
            12.5 * 1.45,
            RIGHT - LEFT - 4.0,
            Align2::LEFT_TOP,
            pen.th.ink(0.62),
        );
        self.rows(ui, &quiet);
        self.foot(ui, pen);
    }

    fn words(&mut self, ui: &Ui, pen: &Pen, now: Millis) {
        let th = pen.th;
        let cy = WORDS + 17.0;
        pen.icon(pos2(LEFT + 10.0, cy), "lucide:eye", 16.0, th.ink(0.42));
        let shift = (self.motion.endless(Loop::Ribbon) % 3.0) as f32;
        let chosen = self.model.level;
        let places = |level_now: PresenceLevel| {
            let mut x = LEFT + 32.0;
            PresenceLevel::ALL.map(|level| {
                let on = level == level_now;
                let wide = pen.width(level_title(level), setting(level, on));
                let at = (x, wide);
                x += wide + 18.0;
                at
            })
        };
        let spots = places(chosen);
        let mut picked = None;
        for (index, level) in PresenceLevel::ALL.into_iter().enumerate() {
            let (x, wide) = spots[index];
            let on = level == chosen;
            let custom = level == PresenceLevel::Custom;
            let word = rect(x, WORDS, wide, 34.0);
            let button = if custom && on {
                word.with_max_x(word.max.x + 17.0)
            } else {
                word
            };
            let hit = hit(ui, pen, ("level", index), button);
            let light = 0.15 * self.hover(("level-over", index), hit.over);
            if hit.clicked && self.model.power {
                picked = Some(level);
            }
            let set = setting(level, on);
            if custom {
                self.word = word;
                pen.ribbon_text(
                    x,
                    cy - set.line(None).0 / 2.0,
                    level_title(level),
                    set,
                    &self.ribbon,
                    shift,
                    light,
                );
                if on {
                    let come =
                        self.motion
                            .running(("level", 0), 0.35)
                            .map_or(1.0, |t| Ease::CSS.at(t / 0.35)) as f32;
                    pen.faded(come).icon(
                        pos2(x + wide + 3.0 + 7.0, cy + 8.0 * (1.0 - come)),
                        "lucide:chevron-right",
                        14.0,
                        brighter(alpha(rgb(255, 150, 120), 0.8), light),
                    );
                }
                continue;
            }
            let bright = self.motion.toward(
                ("level-on", index),
                f32::from(u8::from(on)),
                0.35,
                Ease::CSS,
            );
            let color = brighter(mix(th.ink(0.55), th.bright(), bright), light);
            // The one just picked springs back from a little larger.
            let scale = match self.motion.running(("level", 0), 0.9) {
                Some(t) if on && t < 0.52 => 1.14 - 0.14 * Ease::OutElastic.at(t / 0.52) as f32,
                _ => 1.0,
            };
            let galley = set.galley(&pen.p, level_title(level));
            let (high, base) = set.line(None);
            pen.place(x, cy - high / 2.0 + base, galley, color, scale);
        }

        // The line under the chosen word, gliding from the one before.
        let place = |level: PresenceLevel| {
            spots[PresenceLevel::ALL
                .iter()
                .position(|each| *each == level)
                .unwrap_or(0)]
        };
        let progress = self
            .motion
            .running(("level", 0), 0.9)
            .map_or(1.0, |t| t / Glide::WORDS.duration);
        let (x, wide, thin) = Glide::WORDS.span(place(self.level_from), place(chosen), progress);
        let high = 3.0 * thin;
        let bar = Rect::from_center_size(
            pos2(x + wide / 2.0, WORDS + 31.5),
            vec2(wide.max(0.0), high),
        );
        let ribbon = self.motion.toward(
            ("bar", 0),
            f32::from(u8::from(chosen == PresenceLevel::Custom)),
            0.45,
            Ease::CSS,
        );
        let glow = mix(th.ink(0.16), alpha(rgb(255, 140, 80), 0.38), ribbon);
        pen.shadow(bar, 5.0, glow);
        pen.shadow(bar, 1.5, glow);
        if ribbon < 1.0 {
            pen.fill(
                bar,
                2.0_f32.min(high / 2.0),
                alpha(th.ink(1.0), 1.0 - ribbon),
            );
        }
        if ribbon > 0.0 {
            pen.faded(ribbon)
                .ribbon_bar(bar, 1.5_f32.min(high / 2.0), &self.ribbon, shift);
        }
        if let Some(level) = picked {
            self.choose(level, now);
        }
    }

    fn rows(&mut self, ui: &Ui, pen: &Pen) {
        let th = pen.th;
        let tagged = matches!(
            self.model.level,
            PresenceLevel::Full | PresenceLevel::Custom
        );
        let top = if tagged { 700.0 - 87.0 } else { 658.0 };
        let all = rect(LEFT, top, RIGHT - LEFT, 700.0 - top);
        pen.fill(all, 13.0, th.veil(0.04));
        pen.border(all, 13.0, 1.0, th.veil(0.06));
        let mut y = top + 1.0;
        let (left, right) = (LEFT + 1.0, RIGHT - 1.0);
        for (index, high) in [(0, 44.0), (1, 40.0)] {
            if index == 0 && !tagged {
                continue;
            }
            let row = rect(left, y, right - left, high);
            let over = self.hover(("row", index), hit(ui, pen, ("row", index), row).over);
            if over > 0.0 {
                let (upper, lower) = match (tagged, index) {
                    (true, 0) => (12.0, 0.0),
                    (true, _) => (0.0, 12.0),
                    _ => (12.0, 12.0),
                };
                pen.fill_corners(row, [upper, upper, lower, lower], th.veil(0.04 * over));
            }
            let cy = row.center().y;
            let x = left + 13.0;
            pen.icon(
                pos2(right - 12.0 - 7.0, cy),
                "lucide:chevron-right",
                14.0,
                th.ink(0.4),
            );
            if index == 0 {
                pen.icon(
                    pos2(x + 7.5, cy),
                    "simple-icons:battledotnet",
                    15.0,
                    th.ink(0.55),
                );
                let wide = pen.label(
                    x + 25.0,
                    cy,
                    "Add your BattleTag",
                    face(13.0, 600),
                    th.body(),
                );
                pen.label(
                    x + 25.0 + wide + 10.0,
                    cy,
                    "for ranks and records",
                    face(11.5, 400),
                    th.ink(0.5),
                );
                pen.fill(
                    rect(left + 12.0, y + high, right - left - 24.0, 1.0),
                    0.0,
                    th.veil(0.06),
                );
            } else {
                pen.icon(pos2(x + 7.0, cy), "lucide:database", 14.0, th.ink(0.55));
                pen.label(
                    x + 24.0,
                    cy,
                    "What Recall remembers",
                    face(12.5, 500),
                    th.body(),
                );
                pen.right(
                    right - 12.0 - 14.0 - 10.0,
                    cy,
                    "Nothing kept",
                    face(11.5, 400),
                    th.ink(0.45),
                );
            }
            y += high + 1.0;
        }
    }

    fn foot(&mut self, ui: &Ui, pen: &Pen) {
        let th = pen.th;
        let cy = 725.0;
        let set = face(13.0, 500);
        pen.icon(pos2(LEFT + 6.5, cy), "lucide:trash-2", 13.0, th.red());
        pen.label(LEFT + 19.0, cy, "Uninstall Recall…", set, th.red());
        let wide = pen.width("Done", set) + 32.0;
        let done = rect(RIGHT - wide, 710.0, wide, 30.0);
        pen.fill(done, 15.0, th.veil(0.1));
        pen.centered(done.center(), "Done", set, th.body());
        if hit(ui, pen, ("done", 0), done).clicked && self.model.page == Page::Discord {
            Self::close(ui);
        }
    }
}

fn setting(level: PresenceLevel, on: bool) -> crate::fonts::Type {
    face(
        14.0,
        match (level == PresenceLevel::Custom, on) {
            (true, false) => 650,
            (_, true) => 700,
            _ => 500,
        },
    )
}
