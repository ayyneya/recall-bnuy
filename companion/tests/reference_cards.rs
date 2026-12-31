//! The eight cards Bunni's Swift made for its example player, made again here and compared field by field.
//!
//! `tests/data/bunni-reference-cards.json` holds what the Swift gave: `inputs` tells how the cards were made, `cards`
//! the eight results. The player is Swift's own example (DiscordStudio.swift: exampleProfile, exampleHistory,
//! exampleName), ported below value for value. One test makes all eight and tells every difference at once.

use jiff::civil::Weekday;
use ow_presence::card::{PlayedWith, PresenceTexts};
use ow_presence::career::history::{CareerHistory, ProfileChange};
use ow_presence::career::model::{
    CareerCard, CareerHero, CareerIdentity, CareerRank, Heroes, LastSession, ModeStats, Modes,
    Role, Tally, COMPETITIVE, QUICKPLAY,
};
use ow_presence::design::catalog::{CardInputs, Known};
use ow_presence::design::template::DiscordCardDesign;
use ow_presence::event::{PresenceEvent, VoiceChannel};
use ow_presence::time::Calendar;
use ow_presence::tracker::{GroupVoice, PlayedRun, PresenceState, PresenceTracker};
use ow_presence::{rules, Millis};
use serde_json::Value;
use std::collections::BTreeMap;

const REFERENCE: &str = include_str!("data/bunni-reference-cards.json");

const SECOND: Millis = 1_000;
/// Swift: `let day:TimeInterval=24*3600` (exampleHistory).
const DAY: Millis = 24 * 3_600 * SECOND;

/// Swift: DiscordStudio.exampleName, `L("Player")`, in English.
const EXAMPLE_NAME: &str = "Player";

/// What differs from Swift and is known to: a card, a field of it, and why. The test prints these and lets them
/// pass; anything else that differs fails it, and so does one listed here that no longer differs. None now.
const KNOWN: [(&str, &str, &str); 0] = [];

fn seconds<const N: usize>(all: [(&str, i64); N]) -> BTreeMap<String, i64> {
    all.into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

/// Swift: DiscordStudio.exampleProfile.
fn example_profile() -> CareerCard {
    let base = "https://d15f34w2p8l1cc.cloudfront.net/overwatch/";
    let hero = |name: &str, file: &str, role: Role| CareerHero {
        name: name.into(),
        portrait: Some(format!("{base}{file}.png")),
        role: Some(role),
    };
    let heroes = Heroes::from([
        (
            "mercy".into(),
            hero(
                "Mercy",
                "3bfb8bd8ec827e53d870f1238ab73d8aa1f5dbfbcfaaf7f96ffcd35b5c6102ab",
                Role::Support,
            ),
        ),
        (
            "kiriko".into(),
            hero(
                "Kiriko",
                "408603fe037e8576078eaac5eab2fb251489ced4003b11f5f522776d43d0b83d",
                Role::Support,
            ),
        ),
        (
            "winston".into(),
            hero(
                "Winston",
                "46a10db3aa908c590ddc4e7606376a88143d1f1306ecfbea043263040f9529a5",
                Role::Tank,
            ),
        ),
        (
            "tracer".into(),
            hero(
                "Tracer",
                "4504f6f15cb3feaa92ecd38e01dcf751cb5abdac2e0bb52d0555727e53277502",
                Role::Damage,
            ),
        ),
    ]);
    let competitive = ModeStats {
        games: Tally::new(98, 46, 52),
        heroes: seconds([("winston", 25_560), ("tracer", 21_600), ("kiriko", 32_040)]),
        bests: seconds([
            ("eliminations_most_in_game", 53),
            ("all_damage_done_most_in_game", 39_448),
            ("healing_done_most_in_game", 16_163),
            ("kill_streak_best", 27),
            ("multikill_best", 6),
        ]),
        ..ModeStats::default()
    };
    let quickplay = ModeStats {
        games: Tally::new(578, 297, 281),
        heroes: seconds([("mercy", 55_800)]),
        hero_games: Some(BTreeMap::from([("mercy".into(), Tally::new(40, 22, 18))])),
        ..ModeStats::default()
    };
    // Blizzard's emblems as OverFast gives them: a Champion tank who plays damage in Bronze.
    let emblems = "https://static.playoverwatch.com/images/pages/career/icons/rank/";
    let emblem = |file: &str| format!("{emblems}{file}");
    let ranks = vec![
        CareerRank::new(
            Role::Tank,
            "champion",
            1,
            &emblem("Rank_UltimateTier.bc416c2102ab21d39b2398fdf7571cc56503ea2c.png"),
        ),
        CareerRank::new(
            Role::Damage,
            "bronze",
            5,
            &emblem("Rank_BronzeTier.f46bc3540601455a7768761396f9310d805052ad.png"),
        ),
    ];
    CareerCard {
        identity: Some(CareerIdentity {
            name: EXAMPLE_NAME.into(),
            title: None,
            endorsement: Some(3),
            avatar: None,
            namecard: None,
        }),
        ranks,
        season: None,
        last: Some(LastSession {
            competitive: Tally::new(1, 1, 0),
            other: Some(1),
            hero: Some("tracer".into()),
            role: Some(Role::Tank),
            eliminations: 31,
            deaths: 7,
            damage: 10_623,
            ..LastSession::default()
        }),
        hero: heroes.get("tracer").cloned(),
        page: Some("https://overwatch.blizzard.com/en-us/career/".into()),
        totals: Modes::from([
            (COMPETITIVE.into(), competitive),
            (QUICKPLAY.into(), quickplay),
        ]),
        heroes,
        bests: BTreeMap::new(),
    }
}

/// Swift: DiscordStudio.exampleHistory(now).
fn example_history(now: Millis) -> CareerHistory {
    let session = LastSession {
        competitive: Tally::new(4, 3, 1),
        ..LastSession::default()
    };
    let mut change = ProfileChange::new(now - DAY, None, session, &Modes::new(), &Modes::new());
    change.heroes = seconds([("mercy", 3_600)]);
    let run = |start: Millis, end: Millis, matches: i64| PlayedRun {
        start,
        end,
        matches: Some(matches),
        slept: None,
    };
    CareerHistory {
        changes: vec![change],
        runs: vec![
            run(now - 2 * DAY, now - 2 * DAY + 7_200 * SECOND, 5),
            run(now - DAY - 7_200 * SECOND, now - DAY, 4),
        ],
        ..CareerHistory::default()
    }
}

/// Every value of a card under its place in it: "assets.large_text", "buttons[1].url", "party.size[0]".
fn fields(card: &Value) -> BTreeMap<String, Value> {
    fn walk(value: &Value, place: String, all: &mut BTreeMap<String, Value>) {
        match value {
            Value::Object(inner) if !inner.is_empty() => {
                for (key, value) in inner {
                    let place = match place.as_str() {
                        "" => key.clone(),
                        outer => format!("{outer}.{key}"),
                    };
                    walk(value, place, all);
                }
            }
            Value::Array(inner) if !inner.is_empty() => {
                for (at, value) in inner.iter().enumerate() {
                    walk(value, format!("{place}[{at}]"), all);
                }
            }
            leaf => {
                all.insert(place, leaf.clone());
            }
        }
    }
    let mut all = BTreeMap::new();
    walk(card, String::new(), &mut all);
    all
}

/// The party id's shape in its value's place: it is random on both sides, so only how it is written can be compared.
fn shape(id: &Value) -> Value {
    let Some(id) = id.as_str() else {
        return id.clone();
    };
    let parts: Vec<&str> = id.split('-').collect();
    let lengths: Vec<usize> = parts.iter().map(|part| part.len()).collect();
    let hex = id.chars().all(|c| c == '-' || c.is_ascii_hexdigit());
    if lengths != [8, 4, 4, 4, 12] || !hex {
        return Value::String(format!("not a UUID: {id}"));
    }
    let version = &parts[2][..1];
    let case = if id.chars().any(|c| c.is_ascii_lowercase()) {
        "lower case"
    } else {
        "upper case"
    };
    Value::String(format!("a UUID, version {version}, {case}"))
}

/// The group's voice as the tracker tells it: the game joins the group's channel and names two others in it. The
/// party id is the tracker's own (Swift: DiscordPresence.swift, `UUID().uuidString` at that join).
fn group_of_three(now: Millis) -> GroupVoice {
    let channel = "reference";
    let ago = |seconds: Millis| now - seconds * SECOND;
    let member = |who: &str, time: Millis| PresenceEvent::Member {
        channel: channel.into(),
        who: who.into(),
        time,
    };
    let events = [
        PresenceEvent::VoiceReady(ago(300)),
        PresenceEvent::Joining {
            kind: VoiceChannel::Party,
            id: channel.into(),
            time: ago(200),
        },
        PresenceEvent::Channel(Some(VoiceChannel::Party), ago(199)),
        member("a@h", ago(198)),
        member("b@h", ago(197)),
    ];
    let mut tracker = PresenceTracker::default();
    for event in &events {
        tracker.apply(event);
    }
    let group = tracker.group_voice().expect("a group in voice");
    assert_eq!((group.count, group.channel.as_str()), (3, channel));
    group
}

#[test]
fn the_eight_cards_are_bunnis() {
    let reference: Value = serde_json::from_str(REFERENCE).expect("the reference file is JSON");
    let told = &reference["inputs"];
    let now = told["now"].as_i64().expect("inputs.now, in seconds") * SECOND;
    let matches = told["matches"].as_i64().expect("inputs.matches");
    let reference = reference["cards"].as_object().expect("cards");

    // inputs.zone: CET, where that moment is Thursday 31 Dec 2026 15:50:33. The reference doesn't tell the day its
    // weeks began on: Monday, as this program's own calendar has it (from Sunday these eight cards read the same).
    let calendar = Calendar::named("Europe/Amsterdam", Weekday::Monday).expect("the zone");
    let local = calendar.at(now);
    assert_eq!(local.datetime().to_string(), "2026-12-31T15:50:33");
    assert_eq!(local.weekday(), Weekday::Thursday);

    // inputs.texts: PresenceTexts.app, the brand reading Recall, on a Mac.
    let played_with = PlayedWith::RECALL;
    let texts = PresenceTexts::app(Some(&played_with), true);
    let (profile, history) = (example_profile(), example_history(now));
    let group = group_of_three(now);

    // inputs.designs and inputs.place: the ready-made ones in their order, in the menus; then the standard one in a
    // match, and in the group's voice where menus and matches can't be told apart.
    let standard = DiscordCardDesign::standard();
    let menus = DiscordCardDesign::ready_made()
        .iter()
        .map(|design| (design.id.clone(), design, PresenceState::Menu, false));
    let since = now - 260 * SECOND;
    let rest = [
        (
            "default, in a match".to_string(),
            standard,
            PresenceState::Match { since },
            false,
        ),
        (
            "default, group voice".to_string(),
            standard,
            PresenceState::Unknown,
            true,
        ),
    ];
    let cards: Vec<_> = menus.chain(rest).collect();
    let names: Vec<&str> = cards.iter().map(|(name, ..)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "default",
            "climber",
            "main",
            "grinder",
            "showoff",
            "private",
            "default, in a match",
            "default, group voice"
        ]
    );
    assert_eq!(reference.len(), cards.len(), "the reference's cards");

    let (mut compared, mut differences, mut tolerated) = (0, Vec::new(), Vec::new());
    for (name, design, place, voice) in &cards {
        let mut inputs =
            CardInputs::new(&history, &texts, &calendar, now - 1_500 * SECOND, now, true);
        inputs.played_with = Some(played_with);
        inputs.place = *place;
        inputs.voice = voice.then_some(&group);
        inputs.profile = Some(&profile);
        inputs.tag_name = Some(EXAMPLE_NAME);
        inputs.matches = matches;
        let made = rules::clean(design.activity(&Known::new(inputs), Some(0)));
        // As Discord gets it: written out and read again, as the reference was.
        let made: Value = serde_json::from_str(&made.to_string()).expect("the card is JSON");
        let theirs = reference
            .get(name)
            .unwrap_or_else(|| panic!("the reference has no card {name:?}"));

        let (theirs, ours) = (fields(theirs), fields(&made));
        let mut places: Vec<&String> = theirs.keys().chain(ours.keys()).collect();
        places.sort();
        places.dedup();
        for field in places {
            compared += 1;
            let (mut swift, mut rust) = (theirs.get(field).cloned(), ours.get(field).cloned());
            if field == "party.id" {
                (swift, rust) = (swift.as_ref().map(shape), rust.as_ref().map(shape));
            }
            let show = |value: &Option<Value>| match value {
                Some(value) => value.to_string(),
                None => "nothing".to_string(),
            };
            let known = KNOWN
                .iter()
                .find(|(card, place, _)| card == name && place == field);
            match (swift == rust, known) {
                (true, None) => {}
                (true, Some((.., why))) => differences.push(format!(
                    "{name}: {field} is listed as known to differ ({why}), and no longer does"
                )),
                (false, None) => differences.push(format!(
                    "{name}: {field}\n    Swift: {}\n    Rust:  {}",
                    show(&swift),
                    show(&rust)
                )),
                (false, Some((.., why))) => tolerated.push(format!(
                    "{name}: {field} ({why})\n    Swift: {}\n    Rust:  {}",
                    show(&swift),
                    show(&rust)
                )),
            }
        }
    }
    println!(
        "{compared} fields of {} cards compared; {} known to differ",
        cards.len(),
        tolerated.len()
    );
    for known in &tolerated {
        println!("  {known}");
    }
    assert!(
        differences.is_empty(),
        "{} of {compared} fields differ from Swift's:\n  {}",
        differences.len(),
        differences.join("\n  ")
    );
}
