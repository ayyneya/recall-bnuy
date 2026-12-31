//! Customize under its stage: the card's parts down the left, the part being changed on the right (Swift:
//! DiscordEditor, EditorRail, LineTwoPanel).

use crate::art::Picture;
use crate::draw::{rect, Pen};
use crate::fonts::{card as noto, ui as face};
use crate::model::{Page, Slot};
use crate::motion::{Ease, Glide, Loop};
use crate::theme::{self, alpha, brighter, rgb, Theme};
use crate::view::{hit, View, LEFT, RIGHT};
use eframe::egui::{pos2, vec2, Align2, Color32, Rect, Ui, Vec2};
use ow_presence::Millis;

const TOP: f32 = 352.0;
const BOTTOM: f32 = 698.0;
/// The panel's content; its scroll is two points wider on each side.
const PANEL: f32 = 198.0;
const PANEL_END: f32 = 510.0;

/// Line 2's topics.
struct Topic {
    name: &'static str,
    /// None: a dot sending out rings.
    icon: Option<&'static str>,
    color: fn(Theme) -> Color32,
    about: &'static str,
}

const TOPICS: [Topic; 8] = [
    Topic {
        name: "Dynamic",
        icon: Some("rc:pick"),
        color: Theme::link,
        about: "One line that picks itself: Recall shows the first of these that applies right now.",
    },
    Topic {
        name: "Moments",
        icon: None,
        color: Theme::news,
        about: "Lines that appear only when something happens, the next time you play after it.",
    },
    Topic {
        name: "Rank",
        icon: Some("ph:medal-fill"),
        color: Theme::good,
        about: "Your rank from your profile. The role you pick here is the one every rank line and the badge show.",
    },
    Topic {
        name: "Record",
        icon: Some("ph:sword-fill"),
        color: Theme::in_match,
        about: "Wins and losses from your profile, for the time you pick.",
    },
    Topic {
        name: "Hero",
        icon: Some("rc:user-fill"),
        color: |_| rgb(196, 140, 255),
        about: "Pick a hero, then what to say. “Main” is earned: it goes to your most-played hero.",
    },
    Topic {
        name: "Best",
        icon: Some("ph:trophy-fill"),
        color: |_| rgb(255, 206, 84),
        about: "Your best games ever, from your profile.",
    },
    Topic {
        name: "Tonight",
        icon: Some("rc:moon-fill"),
        color: Theme::voice,
        about: "“Tonight” is tonight’s play, until four in the morning: a crash or a quick relaunch keeps counting. Recall counts it from the game’s log, so it needs no BattleTag.",
    },
    Topic {
        name: "You",
        icon: Some("rc:id-fill"),
        color: |_| rgb(255, 128, 170),
        about: "Titles and facts about you. Each bar fills as you play; reach the key to unlock it.",
    },
];

impl View {
    /// `still` doesn't come in with the page: Customize's Done is there at once.
    pub fn editor(&mut self, ui: &Ui, pen: &Pen, still: &Pen, now: Millis) {
        let line_two = self.model.card(now).line_two;
        self.rail(ui, pen);
        self.panel(ui, pen, line_two.as_deref().unwrap_or("Nothing right now"));
        let set = face(13.0, 600);
        let wide = still.width("Done", set) + 32.0;
        let done = rect(RIGHT - wide, 710.0, wide, 30.0);
        if self.fill_button(ui, still, ("done", 1), done, 15.0, "Done", set) {
            self.open(Page::Discord);
        }
    }

    fn rail(&mut self, ui: &Ui, pen: &Pen) {
        let th = pen.th;
        let place = |slot: Slot| match slot {
            Slot::Image => (TOP, 42.0),
            Slot::Badge => (TOP + 43.0, 36.0),
            Slot::LineOne => (TOP + 107.0, 42.0),
            Slot::LineTwo => (TOP + 150.0, 42.0),
            Slot::Timer => (TOP + 193.0, 42.0),
            Slot::Buttons => (TOP + 236.0, 42.0),
            Slot::Party => (TOP + 279.0, 42.0),
        };
        let progress = self
            .motion
            .running(("rail", 0), Glide::ROWS.duration)
            .map_or(1.0, |t| t / Glide::ROWS.duration);
        let (y, high, _) =
            Glide::ROWS.span(place(self.slot_from), place(self.model.slot), progress);
        pen.fill(rect(LEFT, y, 158.0, high), 11.0, th.veil(0.07));

        let mut picked = None;
        for (index, slot) in Slot::ALL.into_iter().enumerate() {
            let (y, high) = place(slot);
            let row = rect(LEFT, y, 158.0, high);
            let cy = row.center().y;
            let (indent, name) = if slot == Slot::Badge {
                (38.0, 12.0)
            } else {
                (11.0, 12.5)
            };
            let x = LEFT + indent;
            let tile = rect(x, cy - 13.0, 26.0, 26.0);
            let (icon, sub) = match slot {
                Slot::Image => ("", "From Line 2"),
                Slot::Badge => ("", "Mac badge"),
                Slot::LineOne => ("rc:line1", "Your name"),
                Slot::LineTwo => ("rc:line2", "Dynamic"),
                Slot::Timer => ("ph:timer-fill", "Each match"),
                Slot::Buttons => ("rc:buttons", "+ Career Profile"),
                Slot::Party => ("ph:users-three-fill", "Count on Line 2"),
            };
            let mut after = 26.0;
            match slot {
                // 2.6 in Swift; the drawn stand-in fills its box, the real picture doesn't quite.
                Slot::Image => pen.picture(Picture::Game, tile.shrink(3.0)),
                Slot::Badge => {
                    let badge = Rect::from_center_size(pos2(x + 10.0, cy), Vec2::splat(20.0));
                    pen.circle(badge.center(), 10.0, th.stage());
                    pen.picture(Picture::MacBadge, badge);
                    after = 20.0;
                    // The line from the picture down to its badge.
                    let (left, top) = (LEFT + 24.75, y - 6.0);
                    let foot = top + 22.75;
                    let mut line = vec![pos2(left, top)];
                    for step in 0..=10 {
                        let angle = std::f32::consts::FRAC_PI_2 * step as f32 / 10.0;
                        line.push(pos2(
                            left + 6.25 * (1.0 - angle.cos()),
                            foot - 6.25 * (1.0 - angle.sin()),
                        ));
                    }
                    line.push(pos2(LEFT + 35.5, foot));
                    pen.line(line, 1.5, th.veil(0.13));
                }
                _ => {
                    pen.fill(tile, 8.0, th.veil(0.06));
                    pen.icon(tile.center(), icon, 14.0, th.ink(0.65));
                }
            }
            let on = self.motion.toward(
                ("rail-on", index),
                f32::from(u8::from(slot == self.model.slot)),
                0.25,
                Ease::CSS,
            );
            let (title, small) = (face(name, 600), face(11.0, 400));
            let (high, below) = (title.line(None).0, small.line(None).0);
            let top = cy - (high + 1.0 + below) / 2.0;
            let x = x + after + 9.0;
            pen.text(
                x,
                top,
                slot.title(),
                title,
                None,
                theme::mix(th.ink(0.75), th.bright(), on),
            );
            pen.text(x, top + high + 1.0, sub, small, None, th.ink(0.5));
            if hit(ui, pen, ("rail", index), row).clicked {
                picked = Some(slot);
            }
        }

        // The game's row, between the badge and the lines: always there, never changed.
        let cy = TOP + 80.0 + 13.0;
        let x = LEFT + 17.0;
        pen.icon(
            pos2(x + 7.0, cy),
            "ph:game-controller-fill",
            12.0,
            th.ink(0.35),
        );
        let x = x + 14.0 + 4.0;
        let wide = pen.label(x, cy, "Game", face(11.0, 600), th.ink(0.42));
        pen.label(
            x + wide + 4.0,
            cy,
            "Overwatch",
            face(11.0, 400),
            th.ink(0.5),
        );
        pen.icon(
            pos2(LEFT + 158.0 - 9.0 - 5.5, cy),
            "lucide:lock",
            11.0,
            th.ink(0.35),
        );
        if let Some(slot) = picked {
            self.pick(slot);
        }
    }

    fn panel(&mut self, ui: &Ui, pen: &Pen, line_two: &str) {
        let th = pen.th;
        let view = Rect::from_min_max(pos2(PANEL - 2.0, TOP), pos2(PANEL_END + 2.0, BOTTOM));
        let page = view.height();
        let slot = self.model.slot;
        let wheel = ui.input(|input| {
            input
                .pointer
                .latest_pos()
                .filter(|at| view.contains(*at))
                .map_or(0.0, |_| input.smooth_scroll_delta().y)
        });

        let scrolled = self
            .motion
            .toward(("scroll", 0), self.model.scroll, 0.35, Ease::OUT);
        let body = pen.clipped(view).moved(vec2(0.0, -scrolled));
        let mut y = TOP;
        body.label(PANEL, y + 15.0, slot.title(), face(15.0, 700), th.bright());
        let line = 11.5 * 1.45;
        let lines = body.paragraph(
            PANEL,
            y + 29.0,
            slot.about(),
            face(11.5, 400),
            line,
            PANEL_END - PANEL,
            Align2::LEFT_TOP,
            th.ink(0.45),
        );
        y += 29.0 + (lines as f32 * line).max(34.0);
        if slot == Slot::LineTwo {
            y = self.line_two(ui, &body, y, line_two);
        }
        let most = (y + 12.0 - TOP - page).max(0.0);
        if wheel != 0.0 {
            self.model.scroll = (scrolled - wheel).clamp(0.0, most);
            self.motion.place(("scroll", 0), self.model.scroll);
        }

        // The edges fade where there's more. The ground is one flat colour here, so it's laid over.
        let ground = th.ground();
        if scrolled > 2.0 {
            pen.fade(
                Rect::from_min_size(view.min, vec2(view.width(), 18.0)),
                ground,
                alpha(ground, 0.0),
            );
        }
        let below = self.motion.toward(
            ("below", 0),
            f32::from(u8::from(scrolled + 2.0 < most)),
            0.25,
            Ease::EASE_OUT,
        );
        if below > 0.0 {
            pen.fade(
                Rect::from_min_max(pos2(view.min.x, view.max.y - 28.0), view.max),
                alpha(ground, 0.0),
                alpha(ground, below),
            );
            let more =
                Rect::from_center_size(pos2(view.center().x, view.max.y - 10.0), vec2(30.0, 20.0));
            let t = self.motion.endless(Loop::Bob) % 1.6 / 0.8;
            let down = Ease::EASE_IN_OUT.at(if t < 1.0 { t } else { 2.0 - t }) as f32;
            pen.icon(
                more.center() + vec2(0.0, -1.0 + 3.0 * down),
                "lucide:chevron-down",
                15.0,
                alpha(th.ink(0.7), below),
            );
            if hit(ui, pen, ("more", 0), more).clicked {
                self.model.scroll = (scrolled + 0.7 * page).min(most);
            }
        }
    }

    /// The notice, the card's lines and the topics; where they end.
    fn line_two(&mut self, ui: &Ui, pen: &Pen, top: f32, line_two: &str) -> f32 {
        let th = pen.th;
        let wide = PANEL_END - PANEL;
        let mut y = top + 8.0;

        // What the profile lacks.
        let notice = rect(PANEL, y, wide, 34.0);
        pen.fill(notice, 10.0, th.veil(0.04));
        let cy = notice.center().y;
        let mut x = PANEL + 11.0;
        pen.icon(
            pos2(x + 6.5, cy),
            "simple-icons:battledotnet",
            13.0,
            alpha(th.warning(), 0.85),
        );
        x += 21.0;
        let set = face(12.0, 600);
        x += pen.label(x, cy, "Needs your BattleTag", set, th.ink(0.75)) + 8.0;
        self.link(ui, pen, ("add", 0), x, cy, "Add");
        let example = pen.right(PANEL_END - 10.0, cy, "Example", set, th.ink(0.6));
        pen.icon(
            pos2(PANEL_END - 10.0 - example - 5.0 - 6.0, cy),
            "lucide:circle",
            12.0,
            th.ink(0.6),
        );
        y += 34.0 + 8.0;

        // The list, and what a hold does.
        let (main, small) = (noto(14.0, 500), face(11.0, 400));
        let row = (main.line(None).0 + 16.0 + 10.0).max(38.0);
        let hint = 7.0 + small.line(None).0 + 5.0;
        pen.fill(rect(PANEL, y, wide, 8.0 + row + hint), 13.0, th.veil(0.03));
        let cy = y + 4.0 + row / 2.0;
        let mut x = PANEL + 4.0 + 8.0;
        pen.centered(pos2(x + 9.0, cy), "1", face(11.0, 700), th.ink(0.4));
        x += 18.0 + 9.0;
        let tile = rect(x, cy - 12.0, 24.0, 24.0);
        pen.fill(tile, 7.0, th.veil(0.05));
        pen.icon(tile.center(), "rc:pick", 12.5, th.ink(0.7));
        x += 24.0 + 9.0;
        let text = y + 4.0 + 5.0;
        pen.text(x, text, line_two, main, None, th.ink(0.8));
        let under = text + main.line(None).0 + 8.0;
        let sub = pen.label(x, under, "Recall picks what to show", small, th.ink(0.45));
        let (tag, note) = (face(9.5, 700), "Matches too");
        let x = x + sub + 6.0;
        let sword = pen.art.icon_width("ph:sword-fill", 8.5);
        pen.fill(
            rect(
                x,
                under - 8.0,
                4.0 + sword + 3.0 + pen.width(note, tag) + 5.0,
                16.0,
            ),
            5.0,
            th.veil(0.06),
        );
        pen.icon(
            pos2(x + 4.0 + sword / 2.0, under),
            "ph:sword-fill",
            8.5,
            th.ink(0.55),
        );
        pen.label(x + 7.0 + sword, under, note, tag, th.ink(0.55));
        y += 4.0 + row;
        let cy = y + 7.0 + small.line(None).0 / 2.0;
        pen.icon(pos2(PANEL + 16.0 + 6.0, cy), "rc:hold", 12.0, th.accent());
        pen.label(
            PANEL + 16.0 + 19.0,
            cy,
            "Hold a line below to add it. They take turns.",
            small,
            th.ink(0.5),
        );
        y += hint + 4.0;

        // The topics.
        let heading = face(11.5, 600);
        let high = heading.line(None).0;
        let cy = y + 16.0 + high / 2.0;
        let words = pen.label(PANEL, cy, "Add a line", heading, th.ink(0.5));
        pen.fill(
            rect(PANEL + words + 8.0, cy - 0.5, wide - words - 8.0, 1.0),
            0.0,
            th.veil(0.07),
        );
        y += 16.0 + high + 4.0;
        let each = (wide - 15.0) / 4.0;
        for (index, topic) in TOPICS.iter().enumerate() {
            let tile = rect(
                PANEL + (index % 4) as f32 * (each + 5.0),
                y + (index / 4) as f32 * 63.0,
                each,
                58.0,
            );
            self.topic(ui, pen, index, topic, tile);
        }
        y += 58.0 + 5.0 + 58.0 + 9.0;

        let topic = &TOPICS[self.model.topic];
        pen.circle(pos2(PANEL + 5.0, y + 9.0), 3.0, (topic.color)(th));
        let line = 11.5 * 1.45;
        let lines = pen.paragraph(
            PANEL + 16.0,
            y,
            topic.about,
            face(11.5, 400),
            line,
            wide - 18.0,
            Align2::LEFT_TOP,
            th.ink(0.6),
        );
        y + (lines as f32 * line).max(34.0)
    }

    fn topic(&mut self, ui: &Ui, pen: &Pen, index: usize, topic: &Topic, tile: Rect) {
        let th = pen.th;
        let color = (topic.color)(th);
        let hit = hit(ui, pen, ("topic", index), tile);
        let over = self.hover(("topic", index), hit.over);
        let on = self.motion.toward(
            ("topic-on", index),
            f32::from(u8::from(self.model.topic == index)),
            0.2,
            Ease::EASE_OUT,
        );
        // Pointed at, everything in it is a little brighter.
        let lit = |color: Color32| brighter(color, 0.08 * over);
        pen.fill(
            tile,
            11.0,
            lit(theme::mix(th.veil(0.035), alpha(color, 0.13), on)),
        );
        let cx = tile.center().x;
        let set = face(11.0, 600);
        let high = set.line(None).0;
        let top = tile.min.y + (58.0 - 26.0 - 5.0 - high) / 2.0;
        let mark = rect(cx - 13.0, top, 26.0, 26.0);
        pen.fill(mark, 8.0, lit(alpha(color, 0.13 + 0.11 * on)));
        if let Some(icon) = topic.icon {
            pen.icon(mark.center(), icon, 14.0, lit(color));
        } else {
            let t = self.motion.endless(Loop::Ping) % 2.2 / 1.65;
            let out = Ease::Bezier(0.0, 0.0, 0.2, 1.0).at(t) as f32;
            pen.circle(
                mark.center(),
                4.5 * (1.0 + 1.5 * out),
                alpha(lit(color), 0.75 * (1.0 - out)),
            );
            pen.circle(mark.center(), 4.5, lit(color));
        }
        let words = theme::mix(
            th.ink(0.72),
            th.bright(),
            on.max(f32::from(u8::from(hit.over))),
        );
        // Half a point above the sums, as on Bunni's screenshots.
        pen.centered(
            pos2(cx, top + 30.5 + high / 2.0),
            topic.name,
            set,
            lit(words),
        );
        if on > 0.0 {
            pen.border(tile, 11.0, 1.5, lit(alpha(color, 0.65 * on)));
        }
        if index == 0 {
            // The card's lines from this topic.
            let badge =
                Rect::from_min_size(pos2(tile.max.x - 20.0, tile.min.y + 5.0), Vec2::splat(15.0));
            pen.circle(badge.center(), 7.5, th.accent());
            pen.centered(badge.center(), "1", face(9.5, 800), theme::ON_ACCENT);
        }
        if hit.clicked {
            self.model.topic = index;
        }
    }
}
