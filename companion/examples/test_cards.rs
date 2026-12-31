//! Shows made-up cards on Discord one after another, without the game, a BattleTag or any settings: the engine's own
//! card code, its rules and its connection, with an invented player ("Tester").
//!
//!   cargo run --release --example test_cards -- [--seconds 25] [--rounds 1] [--history <career-history.json>]
//!                                               [--dry-run]
//!
//! Heroes' names and portraits come from OverFast's public hero list. `--history` is only read, for one rank emblem's
//! address and its division. Ctrl-C takes the card down.

use ow_presence::card::{PlayedWith, PresenceTexts};
use ow_presence::career::history::{CareerHistory, ProfileChange};
use ow_presence::career::model::{
    CareerCard, CareerHero, CareerIdentity, CareerRank, Heroes, LastSession, ModeStats, Modes,
    Role, Tally, COMPETITIVE, QUICKPLAY,
};
#[cfg(feature = "net")]
use ow_presence::career::overfast;
use ow_presence::design::catalog::{CardInputs, Known};
use ow_presence::design::template::*;
use ow_presence::ipc::{Config, DiscordIpc};
use ow_presence::settings::STANDARD_APPLICATION_ID;
use ow_presence::time::Calendar;
use ow_presence::tracker::{GroupVoice, PresenceState};
use ow_presence::{now_millis, rules, transport, Millis};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::mpsc;
use std::time::Duration;

const MINUTE: Millis = 60_000;
const DAY: Millis = 24 * 60 * MINUTE;

struct Card {
    about: &'static str,
    design: DiscordCardDesign,
    in_match: bool,
    voice: bool,
}

fn design(pieces: Vec<CardPiece>) -> DiscordCardDesign {
    DiscordCardDesign {
        line_two: pieces.into_iter().map(CardLine::new).collect(),
        button: None,
        ..DiscordCardDesign::new("test", "Test")
    }
}

fn phrase(words: PhraseWords, blank: PhraseBlank) -> (Vec<LineOne>, Option<LinePhrase>) {
    (vec![LineOne::Phrase], Some(LinePhrase { words, blank }))
}

fn cards() -> Vec<Card> {
    let card = |about, design, in_match, voice| Card {
        about,
        design,
        in_match,
        voice,
    };
    let said = |words, blank, pieces, picture| {
        let (line_one, phrase) = phrase(words, blank);
        DiscordCardDesign {
            line_one,
            phrase,
            pictures: Some(vec![picture]),
            ..design(pieces)
        }
    };
    let week = CardPiece::Record {
        period: CareerPeriod::Week,
        mode: RecordMode::Competitive,
        win_rate: false,
    };
    let hours = CardPiece::Hero(None, HeroLine::Hours);
    let more = CardPiece::More;
    let hero = |key: &str| CardPicture::Hero(key.into());
    vec![
        card(
            "Full, the standard card, in the menus",
            DiscordCardDesign::standard().clone(),
            false,
            false,
        ),
        card(
            "Full, the standard card, in a match",
            DiscordCardDesign::standard().clone(),
            true,
            false,
        ),
        card(
            "Road to Champion, with this week's record",
            said(
                PhraseWords::RoadTo,
                PhraseBlank::Rank("champion".into()),
                vec![week],
                hero("juno"),
            ),
            false,
            false,
        ),
        card(
            "Juno enjoyer, with hours played",
            said(
                PhraseWords::Enjoyer,
                PhraseBlank::Hero("juno".into()),
                vec![hours],
                CardPicture::Art(CardArt::Juno),
            ),
            false,
            false,
        ),
        card(
            "Comfort pick, in a match",
            said(
                PhraseWords::HealBot,
                PhraseBlank::Auto,
                vec![more(MoreLine::ComfortPick)],
                hero("juno"),
            ),
            true,
            false,
        ),
        card(
            "Hardstuck, with the current rank",
            said(
                PhraseWords::Hardstuck,
                PhraseBlank::Auto,
                vec![CardPiece::Rank(RankLine::Current)],
                CardPicture::Art(CardArt::Winston),
            ),
            false,
            false,
        ),
        card(
            "Banned from Widowmaker, moving picture",
            said(
                PhraseWords::BannedFrom,
                PhraseBlank::Hero("widowmaker".into()),
                vec![more(MoreLine::Duo)],
                CardPicture::Art(CardArt::JetpackCat),
            ),
            false,
            false,
        ),
        card(
            "Best eliminations, in the menus",
            said(
                PhraseWords::FearMy,
                PhraseBlank::Hero("reinhardt".into()),
                vec![CardPiece::Best(BestLine::Eliminations)],
                hero("reinhardt"),
            ),
            false,
            false,
        ),
        card(
            "In group voice with friends, 3 of you",
            DiscordCardDesign::standard().clone(),
            false,
            true,
        ),
    ]
}

/// The invented player. `rank` is what an emblem was found for; none shows no rank.
fn player(heroes: Heroes, rank: Option<CareerRank>, now: Millis) -> (CareerCard, CareerHistory) {
    let times = |all: &[(&str, i64)]| -> BTreeMap<String, i64> {
        all.iter()
            .map(|(key, time)| (key.to_string(), *time))
            .collect()
    };
    let competitive = ModeStats {
        games: Tally::new(98, 52, 46),
        heroes: times(&[
            ("reinhardt", 25_560),
            ("widowmaker", 21_600),
            ("ana", 32_040),
        ]),
        bests: times(&[
            ("eliminations_most_in_game", 53),
            ("healing_done_most_in_game", 16_163),
        ]),
        ..ModeStats::default()
    };
    let quickplay = ModeStats {
        games: Tally::new(578, 297, 281),
        heroes: times(&[("juno", 55_800), ("ana", 9_000)]),
        hero_games: Some(BTreeMap::from([("juno".into(), Tally::new(40, 25, 15))])),
        ..ModeStats::default()
    };
    let session = LastSession {
        competitive: Tally::new(5, 3, 2),
        other: Some(1),
        hero: Some("juno".into()),
        role: Some(Role::Support),
        eliminations: 61,
        deaths: 19,
        damage: 21_300,
        healing: 48_900,
        ..LastSession::default()
    };
    let mut change = ProfileChange::new(
        now - DAY,
        None,
        session.clone(),
        &Modes::new(),
        &Modes::new(),
    );
    change.heroes = times(&[("juno", 7_200)]);
    let history = CareerHistory {
        changes: vec![change],
        looked: Some(now - 5 * MINUTE),
        ..CareerHistory::default()
    };
    let profile = CareerCard {
        identity: Some(CareerIdentity {
            name: "Tester".into(),
            title: None,
            endorsement: Some(5),
            avatar: heroes
                .get("juno")
                .and_then(|hero: &CareerHero| hero.portrait.clone()),
            namecard: None,
        }),
        ranks: rank.into_iter().collect(),
        season: None,
        last: Some(session),
        hero: heroes.get("juno").cloned(),
        page: None,
        totals: Modes::from([
            (COMPETITIVE.into(), competitive),
            (QUICKPLAY.into(), quickplay),
        ]),
        heroes,
        bests: BTreeMap::new(),
    };
    (profile, history)
}

/// The first rank with an emblem's address anywhere in the file.
fn emblem(json: &Value) -> Option<(String, i64, String)> {
    match json {
        Value::Object(fields) => {
            let text = |key: &str| fields.get(key)?.as_str();
            if let (Some(division), Some(icon)) = (text("division"), text("icon")) {
                let tier = fields.get("tier").and_then(Value::as_i64).unwrap_or(3);
                return Some((division.into(), tier, icon.into()));
            }
            fields.values().find_map(emblem)
        }
        Value::Array(all) => all.iter().find_map(emblem),
        _ => None,
    }
}

#[cfg(feature = "net")]
fn heroes() -> Heroes {
    use ow_presence::http::{Fetch, Https};
    let url = overfast::heroes_url(overfast::STANDARD);
    match Https::new().get(&url, Duration::from_secs(20)) {
        Ok(answer) if answer.status == 200 => overfast::heroes(&answer.body).unwrap_or_default(),
        Ok(answer) => {
            eprintln!("no hero pictures: OverFast answered {}", answer.status);
            Heroes::new()
        }
        Err(problem) => {
            eprintln!("no hero pictures: {problem}");
            Heroes::new()
        }
    }
}
#[cfg(not(feature = "net"))]
fn heroes() -> Heroes {
    Heroes::new()
}

fn main() {
    let (mut seconds, mut rounds, mut dry, mut kept) = (25_u64, 1_u32, false, None);
    let mut words = std::env::args().skip(1);
    while let Some(word) = words.next() {
        let mut next = || {
            words
                .next()
                .unwrap_or_else(|| panic!("{word} needs a value"))
        };
        match word.as_str() {
            "--seconds" => seconds = next().parse().expect("--seconds takes a number"),
            "--rounds" => rounds = next().parse().expect("--rounds takes a number"),
            "--history" => kept = Some(next()),
            "--dry-run" => dry = true,
            other => panic!("unknown option {other}"),
        }
    }
    let (stop, stopped) = mpsc::channel();
    ctrlc::set_handler(move || {
        let _ = stop.send(());
    })
    .expect("can't listen for Ctrl-C");

    let found = kept
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .and_then(|json: Value| emblem(&json));
    let rank =
        found.map(|(division, tier, icon)| CareerRank::new(Role::Support, &division, tier, &icon));
    let heroes = heroes();
    eprintln!("{} heroes; a rank emblem: {}", heroes.len(), rank.is_some());

    let ipc = (!dry).then(|| {
        let config = Config::new(STANDARD_APPLICATION_ID.into(), transport::default_paths());
        DiscordIpc::new(config, |note| eprintln!("  {note}")).expect("can't talk to Discord")
    });
    // On a Mac the cards read as Recall's own do, which is what they are compared with.
    let mac = cfg!(target_os = "macos");
    let played_with = mac.then_some(PlayedWith::RECALL);
    let texts = PresenceTexts::app(played_with.as_ref(), mac);
    let calendar = Calendar::system();
    let started = now_millis();
    let (profile, history) = player(heroes, rank, started);
    let group = GroupVoice {
        count: 3,
        channel: "test".into(),
        party: ow_presence::random_id(),
    };
    let cards = cards();
    'all: for _ in 0..rounds {
        for (at, card) in cards.iter().enumerate() {
            let now = now_millis();
            let mut inputs =
                CardInputs::new(&history, &texts, &calendar, started - 42 * MINUTE, now, mac);
            inputs.played_with = played_with;
            inputs.place = match card.in_match {
                true => PresenceState::Match {
                    since: now - 7 * MINUTE,
                },
                false => PresenceState::Menu,
            };
            inputs.profile = Some(&profile);
            inputs.tag_name = Some("Tester");
            inputs.matches = 4;
            inputs.voice = card.voice.then_some(&group);
            let shown = rules::clean(card.design.activity(&Known::new(inputs), Some(0)));
            println!("{}/{} {}\n  {shown}", at + 1, cards.len(), card.about);
            if let Some(ipc) = &ipc {
                ipc.set(Some(shown), false);
                if stopped.recv_timeout(Duration::from_secs(seconds)).is_ok() {
                    break 'all;
                }
                println!("  Discord took it: {}", ipc.accepted());
            }
        }
    }
    if let Some(ipc) = ipc {
        ipc.stop();
    }
}
