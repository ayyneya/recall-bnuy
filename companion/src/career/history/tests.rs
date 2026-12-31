//! The history's tests (Swift: CareerProfileTests.history and heroHours, and what DiscordCardTests asks of the
//! history alone).

use super::*;
use crate::career::model::{CareerHero, ModeStats, QUICKPLAY};
use crate::career::overfast;
use jiff::civil::Weekday;
use serde_json::json;
use Role::{Damage, Open, Support, Tank};

/// UTC, weeks from Monday (Swift's tests: a Gregorian calendar in UTC with firstWeekday 2).
fn utc() -> Calendar {
    Calendar::utc()
}
/// October 2026, in UTC: the 26th is a Monday.
fn day(date: i64, hour: f64) -> Millis {
    let first = iso8601::read("2026-10-01T00:00:00Z").unwrap();
    first + (date - 1) * DAY + (hour * HOUR as f64).round() as Millis
}
/// The clock the tests keep by, after all they tell of (Swift's tests go by the real one, later still).
fn clock() -> Millis {
    day(31, 23.0)
}
fn rank(role: Role, division: &str, tier: i64) -> CareerRank {
    CareerRank::new(role, division, tier, "https://x/r.png")
}
fn run(start: Millis, end: Millis, matches: Option<i64>) -> PlayedRun {
    PlayedRun {
        start,
        end,
        matches,
        slept: None,
    }
}
fn ran(history: &mut CareerHistory, start: Millis, end: Millis, matches: i64) {
    history.ran(run(start, end, Some(matches)), clock());
}
fn times(entries: &[(&str, i64)]) -> BTreeMap<String, i64> {
    let named = entries.iter().map(|(key, value)| (key.to_string(), *value));
    named.collect()
}
/// A change of season 25 with no totals behind it: Competitive games, and no other mode's.
fn change(at: Millis, competitive: Tally) -> ProfileChange {
    let session = LastSession {
        competitive,
        other: Some(0),
        ..LastSession::default()
    };
    ProfileChange::new(at, Some(25), session, &Modes::new(), &Modes::new())
}
/// A look with its ranks taken, by the tests' clock.
fn look(
    history: &mut CareerHistory,
    time: Millis,
    season: Option<i64>,
    ranks: &[CareerRank],
    change: Option<ProfileChange>,
) {
    history.looked(time, season, ranks, change, true, clock());
}
fn matches<'a>(runs: impl Iterator<Item = &'a PlayedRun>) -> Vec<Option<i64>> {
    runs.map(|run| run.matches).collect()
}
/// Wednesday the 28th, 20:00.
fn now() -> Millis {
    day(28, 20.0)
}

/// A season seen from the 20th: Tank from Gold 2 up to Platinum 5 and back to Gold 1, three sessions told
/// (the 24th, Monday the 26th, and Wednesday the 28th in the afternoon, seen that evening).
fn season() -> CareerHistory {
    let mut history = CareerHistory::default();
    look(
        &mut history,
        day(20, 18.0),
        Some(25),
        &[rank(Tank, "gold", 2)],
        None,
    );
    history.season_follows = true;
    let ranks = [rank(Tank, "platinum", 5), rank(Support, "gold", 4)];
    let friday = change(day(24, 21.0), Tally::new(3, 3, 0));
    look(&mut history, day(24, 23.0), Some(25), &ranks, Some(friday));
    let ranks = [rank(Tank, "gold", 1), rank(Support, "gold", 4)];
    let mut monday = change(day(26, 22.0), Tally::new(3, 2, 1));
    monday.heroes = times(&[("juno", 3000), ("ana", 600)]);
    look(&mut history, day(26, 23.0), Some(25), &ranks, Some(monday));
    // Back to the season first seen, for what follows.
    history.season_follows = false;
    // A Monday night session first seen on Wednesday is Monday's: the profile's time dates it, not the look.
    let mut wednesday = change(day(28, 13.0), Tally::new(1, 1, 0));
    wednesday.session.quickplay = Tally::new(2, 1, 1);
    wednesday.session.other = None;
    wednesday.heroes = times(&[("ana", 2000)]);
    let ranks = [rank(Tank, "gold", 1)];
    look(
        &mut history,
        day(28, 19.0),
        Some(25),
        &ranks,
        Some(wednesday),
    );
    history
}
/// Four evenings: the 19th, Monday the 26th, Tuesday from 23:30, and Thursday the 29th from 00:30.
fn evenings() -> CareerHistory {
    let mut runs = CareerHistory::default();
    for (start, end) in [
        (day(19, 20.0), day(19, 23.0)),
        (day(26, 21.0), day(26, 23.0)),
        (day(27, 23.5), day(28, 1.0)),
        (day(29, 0.5), day(29, 2.0)),
    ] {
        ran(&mut runs, start, end, 2);
    }
    runs
}

// Swift: CareerProfileTests.history.

#[test]
fn divisions_moved() {
    // Gold 1 to Platinum 5 is one, Gold 3 to Gold 1 two, and down is negative.
    let (gold1, gold3) = (rank(Tank, "gold", 1), rank(Tank, "gold", 3));
    let platinum5 = rank(Tank, "platinum", 5);
    assert_eq!(platinum5.steps_from(&gold1), 1);
    assert_eq!(gold1.steps_from(&gold3), 2);
    assert_eq!(gold1.steps_from(&platinum5), -1);
    // Swift: DiscordCardTests. Gold 2 to Emerald 1 is eleven divisions; a role that didn't move, or isn't in
    // both looks, has none.
    let before = [
        rank(Tank, "gold", 2),
        rank(Open, "emerald", 1),
        rank(Support, "gold", 1),
    ];
    let after = [
        rank(Tank, "emerald", 1),
        rank(Open, "emerald", 1),
        rank(Damage, "gold", 1),
    ];
    assert_eq!(CareerRank::moves(&before, &after), times(&[("tank", 11)]));
    // A division this version doesn't know is below them all, as on the card.
    assert_eq!(
        rank(Tank, "bronze", 5).steps_from(&rank(Tank, "novel", 5)),
        5
    );
    // Numbers out of all reason stop at the largest.
    let odd = rank(Tank, "gold", i64::MIN);
    assert_eq!(odd.steps_from(&rank(Tank, "gold", i64::MAX)), i64::MAX);
}

#[test]
fn a_rank_kept_as_text() {
    assert_eq!(rank(Support, "gold", 3).kept(), "gold 3");
    assert_eq!(CareerRank::place_of("gold 3"), Some(12));
    assert_eq!(CareerRank::place_of("bronze 5"), Some(0));
    assert_eq!(CareerRank::place_of("champion 1"), Some(44));
    assert_eq!(
        CareerRank::place_of(" gold  3 "),
        Some(12),
        "as Swift splits it"
    );
    for unknown in [
        "mythic 3",
        "ultimate 3",
        "Gold 3",
        "gold",
        "gold 0",
        "gold 6",
        "gold 3 2",
        "gold three",
        "",
    ] {
        assert_eq!(CareerRank::place_of(unknown), None, "{unknown}");
    }
    for (index, division) in CareerRank::DIVISIONS.iter().enumerate() {
        for tier in 1..=5 {
            let kept = rank(Open, division, tier);
            let place = CareerRank::place_of(&kept.kept());
            assert_eq!(place, Some(index as i64 * 5 + 5 - tier));
            assert_eq!(kept.steps_from(&rank(Open, "bronze", 5)), place.unwrap());
        }
    }
}

#[test]
fn a_change_between_two_looks_totals() {
    // Each hero's time, and the highest milestone passed (10, 25, 50, then every hundred).
    let modes = |competitive: &[(&str, i64)], quickplay: &[(&str, i64)]| {
        let mode = |heroes| ModeStats {
            heroes: times(heroes),
            ..ModeStats::default()
        };
        Modes::from([
            (COMPETITIVE.to_string(), mode(competitive)),
            (QUICKPLAY.to_string(), mode(quickplay)),
        ])
    };
    let before = modes(
        &[("juno", 34200), ("ana", 342_000)],
        &[("reinhardt", 3600 * 24)],
    );
    let after = modes(
        &[("juno", 36720), ("ana", 363_600)],
        &[("reinhardt", 3600 * 51)],
    );
    let made = ProfileChange::new(
        day(26, 22.0),
        Some(25),
        LastSession::default(),
        &before,
        &after,
    );
    let gained = times(&[("juno", 2520), ("ana", 21600), ("reinhardt", 97200)]);
    assert_eq!(made.heroes, gained);
    assert_eq!((made.at, made.season), (day(26, 22.0), Some(25)));
    // A hero played in both modes counts once, and one with nothing more isn't in it.
    let both = modes(
        &[("juno", 36720), ("ana", 363_600)],
        &[("reinhardt", 3600 * 51), ("juno", 80)],
    );
    let more = ProfileChange::new(0, None, LastSession::default(), &after, &both);
    assert_eq!(more.heroes, times(&[("juno", 80)]));
    // The milestone comes from this program's own count of hours, which a new season never takes back.
    let old = times(&[("juno", 34200), ("ana", 342_000), ("reinhardt", 3600 * 24)]);
    let new = times(&[("juno", 36720), ("ana", 363_600), ("reinhardt", 3600 * 51)]);
    let passed = |hero: &str, hours| {
        let hero = hero.to_string();
        Some(Milestone { hero, hours })
    };
    assert_eq!(ProfileChange::milestone(&old, &new), passed("ana", 100));
    let (old, new) = (
        times(&[("reinhardt", 3600 * 24)]),
        times(&[("reinhardt", 3600 * 51)]),
    );
    assert_eq!(
        ProfileChange::milestone(&old, &new),
        passed("reinhardt", 50)
    );
    let same = times(&[("ana", 3600 * 60)]);
    assert_eq!(ProfileChange::milestone(&same, &same), None);
    assert!([10, 25, 50, 100, 300]
        .into_iter()
        .all(ProfileChange::is_milestone));
    assert!(!ProfileChange::is_milestone(150));
}

#[test]
fn the_highest_milestone_passed() {
    let hours = |hero: &str, hours: i64| times(&[(hero, hours * 3600)]);
    let passed = |from: i64, to: i64| {
        let milestone = ProfileChange::milestone(&hours("ana", from), &hours("ana", to));
        milestone.map(|milestone| milestone.hours)
    };
    // As Swift finds it: the first milestone from the top down, above the hours before.
    for from in 0..230 {
        for to in 0..230 {
            let slow = (from + 1..=to)
                .rev()
                .find(|hours| ProfileChange::is_milestone(*hours));
            assert_eq!(passed(from, to), slow, "{from} to {to}");
        }
    }
    assert_eq!(
        (passed(9, 10), passed(10, 24), passed(99, 250)),
        (Some(10), None, Some(200))
    );
    // Just under an hour more is none; a hero new to the count starts from nothing.
    let (old, new) = (
        times(&[("ana", 35_999)]),
        times(&[("ana", 36_000), ("juno", 90_000)]),
    );
    let ana = ProfileChange::milestone(&old, &new);
    assert_eq!(
        ana.map(|passed| (passed.hero, passed.hours)),
        Some(("juno".into(), 25))
    );
    // Two heroes past the same one: the first by name.
    let (old, new) = (
        times(&[]),
        times(&[("juno", 36_000), ("ana", 36_000), ("zarya", 3600)]),
    );
    let first = ProfileChange::milestone(&old, &new);
    assert_eq!(first.map(|passed| passed.hero), Some("ana".into()));
    // Numbers out of all reason end, and tell nothing odd.
    let (old, new) = (times(&[("ana", i64::MIN)]), times(&[("ana", i64::MAX)]));
    let wild = ProfileChange::milestone(&old, &new).unwrap();
    assert!(ProfileChange::is_milestone(wild.hours) && wild.hours <= i64::MAX / 3600);
    assert_eq!(ProfileChange::milestone(&new, &old), None);
    assert_eq!(
        ProfileChange::milestone(&old, &times(&[("ana", 5 * 3600)])),
        None
    );
}

#[test]
fn the_runs_a_change_covers() {
    // Those overlapping the time since the change before, so a run the profile changed during (after a match,
    // before the game closed) counts for it, and only runs that started after the last change wait for the
    // next look.
    let mut history = CareerHistory::default();
    ran(&mut history, day(25, 12.0), day(25, 13.2), 2);
    ran(&mut history, day(25, 18.0), day(25, 19.0), 3);
    ran(&mut history, day(25, 20.0), day(25, 20.5), 0);
    assert_eq!(
        history.waiting().count(),
        3,
        "no change told yet: every run waits"
    );
    let first = change(day(25, 13.0), Tally::default());
    look(&mut history, day(25, 21.0), Some(25), &[], Some(first));
    let covered = matches(history.runs_for(&history.changes[0]));
    assert_eq!(
        covered,
        [Some(2)],
        "the run the profile changed during is its"
    );
    assert_eq!(
        matches(history.waiting()),
        [Some(3), Some(0)],
        "the runs after it wait"
    );
    let second = change(day(25, 19.5), Tally::default());
    look(&mut history, day(25, 22.0), Some(25), &[], Some(second));
    // The first run went on after the first change: it counts for both.
    assert_eq!(
        matches(history.runs_for(&history.changes[1])),
        [Some(2), Some(3)]
    );
    assert_eq!(matches(history.waiting()), [Some(0)]);
}

#[test]
fn the_seasons_first_and_best_ranks() {
    // And a change that set a new best of the season.
    let mut history = CareerHistory::default();
    look(
        &mut history,
        day(20, 18.0),
        Some(25),
        &[rank(Tank, "gold", 2)],
        None,
    );
    assert_eq!(history.first(Tank).map(|rank| rank.tier), Some(2));
    assert_eq!(history.peak(Tank).map(|rank| rank.tier), Some(2));
    assert!(!history.season_follows);
    assert_eq!(history.season_seen, Some(day(20, 18.0)));
    // Joined partway through the season: a rank above what was seen may not be the season's high.
    let mut joined = history.clone();
    let won = || Some(change(day(24, 21.0), Tally::new(3, 3, 0)));
    look(
        &mut joined,
        day(24, 23.0),
        Some(25),
        &[rank(Tank, "platinum", 5)],
        won(),
    );
    let high = joined
        .changes
        .last()
        .map(|change| change.season_high.clone());
    assert_eq!(
        high,
        Some(None),
        "no season high in a season not seen from its start"
    );
    // From here, a season seen from its start (the one before was known).
    history.season_follows = true;
    let ranks = [rank(Tank, "platinum", 5), rank(Support, "gold", 4)];
    look(&mut history, day(24, 23.0), Some(25), &ranks, won());
    let high = history
        .changes
        .last()
        .and_then(|change| change.season_high.clone());
    assert_eq!(high, Some(rank(Tank, "platinum", 5)));
    assert_eq!(
        history.peak(Tank).map(|rank| &*rank.division),
        Some("platinum")
    );
    assert_eq!(history.first(Support).map(|rank| rank.tier), Some(4));
    let ranks = [rank(Tank, "gold", 1), rank(Support, "gold", 4)];
    let mut monday = change(day(26, 22.0), Tally::new(3, 2, 1));
    monday.heroes = times(&[("juno", 3000), ("ana", 600)]);
    look(&mut history, day(26, 23.0), Some(25), &ranks, Some(monday));
    let high = history
        .changes
        .last()
        .map(|change| change.season_high.clone());
    assert_eq!(high, Some(None));
    assert_eq!(
        history.peak(Tank).map(|rank| &*rank.division),
        Some("platinum")
    );
    assert_eq!(
        history.first(Tank).map(|rank| &*rank.division),
        Some("gold")
    );
    assert_eq!((history.first(Open), history.peak(Damage)), (None, None));
    assert_eq!(history.looked, Some(day(26, 23.0)));
    // The season the other tests tell of goes the same way.
    assert_eq!(season().changes[..2], history.changes);
    assert_eq!(season().season_peak, history.season_peak);
}

#[test]
fn two_new_highs_tell_the_better_and_the_first_of_two_alike() {
    let mut history = CareerHistory::default();
    let low = [
        rank(Tank, "gold", 2),
        rank(Support, "gold", 2),
        rank(Open, "gold", 2),
    ];
    look(&mut history, day(20, 18.0), Some(25), &low, None);
    history.season_follows = true;
    let up = [
        rank(Tank, "gold", 1),
        rank(Support, "platinum", 5),
        rank(Open, "platinum", 5),
    ];
    let won = Some(change(day(24, 21.0), Tally::new(3, 3, 0)));
    look(&mut history, day(24, 23.0), Some(25), &up, won);
    let high = history.changes[0]
        .season_high
        .as_ref()
        .map(|rank| rank.role);
    assert_eq!(high, Some(Support));
    // A role's first rank of the season is no high.
    let new = [rank(Damage, "champion", 1)];
    let won = Some(change(day(25, 21.0), Tally::new(1, 1, 0)));
    look(&mut history, day(25, 23.0), Some(25), &new, won);
    assert_eq!(history.changes[1].season_high, None);
    assert_eq!(history.peak(Damage), Some(&new[0]));
}

#[test]
fn the_periods() {
    // Now: Wednesday the 28th, 20:00; the week starts on Monday. The last, today, this week, this season.
    let (history, calendar) = (season(), utc());
    let session = |period, now| history.session(period, now, &calendar);
    let last = session(CareerPeriod::Last, now()).unwrap();
    assert_eq!(last.competitive, Tally::new(1, 1, 0));
    let today = session(CareerPeriod::Today, now()).unwrap();
    assert_eq!(today.quickplay, Tally::new(2, 1, 1));
    let monday = session(CareerPeriod::Today, day(26, 12.0)).unwrap();
    assert_eq!(
        monday.competitive,
        Tally::new(3, 2, 1),
        "Monday's, seen on Wednesday"
    );
    let week = session(CareerPeriod::Week, now()).unwrap();
    assert_eq!(week.competitive, Tally::new(4, 3, 1));
    assert_eq!((week.quickplay, week.other), (Tally::new(2, 1, 1), None));
    let longest = "the hero played longest over the week's changes";
    assert_eq!(week.hero.as_deref(), Some("juno"), "{longest}");
    let season = session(CareerPeriod::Season, now()).unwrap();
    assert_eq!(season.competitive, Tally::new(7, 6, 1));
    assert_eq!(session(CareerPeriod::Today, day(29, 12.0)), None);
    assert_eq!(session(CareerPeriod::All, now()), None);
    // Each hero's time over them.
    let time = |period| history.hero_time(period, now(), &calendar);
    assert_eq!(
        time(CareerPeriod::Week),
        times(&[("juno", 3000), ("ana", 2600)])
    );
    assert_eq!(time(CareerPeriod::Today), times(&[("ana", 2000)]));
    assert_eq!(time(CareerPeriod::All), times(&[]));
    let changes = |period| history.changes_in(period, now(), &calendar).len();
    let counts = CareerPeriod::ALL.iter().map(|period| changes(*period));
    assert_eq!(counts.collect::<Vec<_>>(), [1, 1, 2, 3, 0]);
    // With no season known, the season has none.
    let mut unknown = history.clone();
    unknown.season = None;
    assert_eq!(
        unknown.session(CareerPeriod::Season, now(), &calendar),
        None
    );
    // A week's changes with no hero's time have no hero, whatever the sessions said.
    let mut bare = history.clone();
    for change in &mut bare.changes {
        change.heroes.clear();
        change.session.hero = Some("ana".into());
    }
    let week = bare.session(CareerPeriod::Week, now(), &calendar).unwrap();
    assert_eq!(week.hero, None);
    let last = bare.session(CareerPeriod::Last, now(), &calendar).unwrap();
    assert_eq!(last.hero.as_deref(), Some("ana"));
    // The same type the card's pieces hold.
    let piece: crate::design::template::CareerPeriod = CareerPeriod::Week;
    assert_eq!(piece.index(), 2);
}

#[test]
fn a_new_season() {
    // The climb starts over, and its first look is news.
    let (history, calendar) = (season(), utc());
    let mut next = history.clone();
    let mut first = change(day(30, 17.0), Tally::new(1, 1, 0));
    first.season = Some(26);
    look(
        &mut next,
        day(30, 18.0),
        Some(26),
        &[rank(Tank, "silver", 3)],
        Some(first),
    );
    assert!(next.season_follows);
    assert_eq!(next.first(Tank).map(|rank| &*rank.division), Some("silver"));
    assert_eq!(next.changes.last().unwrap().season_high, None);
    // The season that ended is kept as it was: its first and best ranks, from when it was seen to the turn.
    let ended = next.last_season.clone().unwrap();
    assert_eq!(ended.season, 25);
    assert_eq!(ended.first[0].division, "gold");
    assert!(ended.peak.iter().any(|rank| rank.division == "platinum"));
    assert_eq!((ended.from, ended.to), (Some(day(20, 18.0)), day(30, 18.0)));
    let reread: CareerHistory =
        serde_json::from_slice(&serde_json::to_vec(&next).unwrap()).unwrap();
    assert_eq!(reread.last_season, Some(ended));
    assert_eq!(reread, next);
    assert_eq!(history.last_season, None);
    let session = next
        .session(CareerPeriod::Season, day(30, 20.0), &calendar)
        .unwrap();
    assert_eq!(session.competitive, Tally::new(1, 1, 0));
    assert_eq!(next.new_season(day(30, 20.0)), Some(26));
    assert_eq!(
        history.new_season(now()),
        None,
        "the first season seen is no news"
    );
    ran(&mut next, day(30, 19.0), day(30, 21.0), 2);
    assert_eq!(
        next.new_season(day(31, 20.0)),
        None,
        "once a game has been played in it"
    );
    let mut during = history.clone();
    look(&mut during, day(30, 18.0), Some(26), &[], None);
    ran(&mut during, day(30, 17.9), day(30, 21.0), 2);
    let opened = "the run the look was made in, as the game opened, is a game in it";
    assert_eq!(during.new_season(day(31, 20.0)), None, "{opened}");
    // A season with no rank seen leaves no story.
    assert_eq!(
        during.last_season.as_ref().map(|story| story.season),
        Some(25)
    );
    look(&mut during, day(31, 12.0), Some(27), &[], None);
    assert_eq!(
        during.last_season.as_ref().map(|story| story.season),
        Some(25)
    );
    assert_eq!(
        (during.season, during.season_seen),
        (Some(27), Some(day(31, 12.0)))
    );
    // A look with no season (no competitive ranks yet) keeps the season and its climb.
    let mut unplaced = next.clone();
    look(&mut unplaced, day(31, 12.0), None, &[], None);
    assert_eq!(unplaced.season, Some(26));
    assert_eq!(
        unplaced.first(Tank).map(|rank| &*rank.division),
        Some("silver")
    );
    assert!(unplaced.season_follows);
    // Ranks not taken with the totals: their age isn't reset.
    unplaced.looked(day(31, 13.0), Some(26), &[], None, false, clock());
    assert_eq!(unplaced.looked, Some(day(31, 12.0)));
}

#[test]
fn nights_in_a_row_and_time_this_week() {
    // Tonight: nights in a row (a game at half past midnight is the night before's), time this week.
    let (runs, calendar) = (evenings(), utc());
    let in_a_row = |now, playing| runs.nights_in_a_row(now, playing, None, &calendar);
    let four = "Monday, Tuesday, Wednesday (at 00:30) and tonight";
    assert_eq!(in_a_row(day(29, 21.0), true), 4, "{four}");
    assert_eq!(in_a_row(day(29, 21.0), false), 0);
    assert_eq!(in_a_row(day(29, 1.0), true), 3);
    // A game going on counts from the night it opened: at five in the morning it is still last night's.
    assert_eq!(
        runs.nights_in_a_row(day(30, 5.0), true, Some(day(29, 22.0)), &calendar),
        4
    );
    assert_eq!(runs.nights_in_a_row(day(30, 5.0), true, None, &calendar), 1);
    assert_eq!(
        runs.nights_in_a_row(day(30, 5.0), false, Some(day(29, 22.0)), &calendar),
        0
    );
    // Sessions the profile told count too.
    let mut told = runs.clone();
    told.changes = vec![change(day(25, 22.0), Tally::new(1, 1, 0))];
    assert_eq!(
        told.nights_in_a_row(day(29, 21.0), true, None, &calendar),
        5
    );
    let week = runs.played_this_week(day(29, 21.0), Some(day(29, 20.0)), 0, &calendar);
    assert_eq!(
        week,
        6 * HOUR,
        "2h + 1.5h + 1.5h this week, and the hour going on"
    );
    // The part kept when the program quit during this game counts once.
    let mut cut = runs.clone();
    ran(&mut cut, day(29, 20.0), day(29, 20.5), 1);
    let week = cut.played_this_week(day(29, 21.0), Some(day(29, 20.0)), 0, &calendar);
    assert_eq!(week, 6 * HOUR);
    // A comeback: the time since the last game, from three days.
    assert_eq!(runs.away(day(23, 20.0)), Some(4 * DAY - 3 * HOUR));
    assert_eq!(runs.away(day(27, 20.0)), None);
    assert_eq!(CareerHistory::default().away(now()), None);
    assert_eq!(
        runs.away(day(22, 23.0)),
        Some(CareerHistory::AWAY),
        "three days to the minute"
    );
    assert_eq!(runs.away(day(19, 22.0)), None, "nothing before it");
    assert_eq!(told.away(day(28, 22.0)), None);
    told.runs.clear();
    assert_eq!(
        told.away(day(28, 22.0)),
        Some(3 * DAY),
        "a session the profile told counts too"
    );
}

#[test]
fn a_clock_change_at_midnight_breaks_no_nights() {
    // Santiago, 6 September 2026: midnight is 01:00.
    let santiago = Calendar::named("America/Santiago", Weekday::Sunday).unwrap();
    let there = |month: i8, date: i8, hour: i8| {
        let local = jiff::civil::date(2026, month, date).at(hour, 0, 0, 0);
        millis(&local.to_zoned_datetime(santiago.zone.clone()).unwrap())
    };
    let chile = |date: i8, hour: i8| there(9, date, hour);
    assert_eq!(chile(6, 1) - chile(5, 23), HOUR, "the hour that isn't");
    let mut dst = CareerHistory::default();
    for date in 3..=6 {
        ran(&mut dst, chile(date, 21), chile(date, 23), 1);
    }
    assert_eq!(dst.nights_in_a_row(chile(7, 21), true, None, &santiago), 5);
    assert_eq!(dst.nights_played(7, chile(7, 21), true, None, &santiago), 5);
    // The week there (from Sunday): four hours after its midnights, which that Sunday is 01:00.
    let week = CareerHistory::week(chile(7, 21), &santiago).unwrap();
    assert_eq!((week.start, week.end), (chile(6, 5), chile(13, 4)));
    let before = CareerHistory::week(chile(6, 4), &santiago).unwrap();
    assert_eq!((before.start, before.end), (there(8, 30, 4), chile(6, 5)));
    // A night by its date: the 6th from 05:00 there, as four hours after its first minute.
    let night = |date, hour| CareerHistory::night(chile(date, hour), &santiago);
    assert_eq!(night(6, 4), jiff::civil::date(2026, 9, 5));
    assert_eq!(night(6, 5), jiff::civil::date(2026, 9, 6));
    assert_eq!(night(7, 3), jiff::civil::date(2026, 9, 6));
}

#[test]
fn asleep_is_not_play() {
    // A run's sleep, and this run's so far, come off the week.
    let calendar = utc();
    let mut dozed = CareerHistory::default();
    let slept = PlayedRun {
        slept: Some(10 * HOUR),
        ..run(day(26, 20.0), day(27, 8.0), Some(2))
    };
    dozed.ran(slept, clock());
    let week = dozed.played_this_week(day(27, 21.0), Some(day(27, 20.0)), 600 * SECOND, &calendar);
    assert_eq!(week, 2 * HOUR + 3000 * SECOND);
    // More sleep than time is none, never less; a run from before the week keeps its part inside whole.
    let over = dozed.played_this_week(day(27, 20.5), Some(day(27, 20.0)), HOUR, &calendar);
    assert_eq!(over, 2 * HOUR);
    let mut sunday = CareerHistory::default();
    let slept = PlayedRun {
        slept: Some(HOUR),
        ..run(day(25, 23.0), day(26, 6.0), Some(1))
    };
    sunday.ran(slept, clock());
    assert_eq!(
        sunday.played_this_week(day(26, 12.0), None, 0, &calendar),
        2 * HOUR
    );
    // A sleep out of all reason (a kept file can say anything) stops at the most.
    let mut wild = CareerHistory::default();
    for (start, slept) in [(20.0, i64::MIN), (22.0, i64::MIN), (23.0, i64::MAX)] {
        let odd = PlayedRun {
            slept: Some(slept),
            ..run(day(26, start), day(26, start + 0.5), None)
        };
        wild.ran(odd, clock());
    }
    assert_eq!(
        wild.played_this_week(day(27, 21.0), None, 0, &calendar),
        i64::MAX
    );
}

#[test]
fn a_change_of_several_sessions() {
    // A change covering two nights of this computer's play (looks missed meanwhile) is several sessions: never
    // the last one, today's, the week's or news.
    let calendar = utc();
    let mut lump = CareerHistory::default();
    ran(&mut lump, day(26, 20.0), day(26, 22.0), 3);
    ran(&mut lump, day(27, 20.0), day(27, 22.0), 3);
    let mut both = change(day(27, 22.0), Tally::new(6, 3, 3));
    both.session.other = None;
    both.since = Some(day(25, 12.0));
    lump.changes = vec![both.clone()];
    assert!(lump.lumped(&both, &calendar));
    assert_eq!(lump.session(CareerPeriod::Last, now(), &calendar), None);
    assert_eq!(
        lump.session(CareerPeriod::Today, day(27, 23.0), &calendar),
        None
    );
    assert_eq!(lump.session(CareerPeriod::Week, now(), &calendar), None);
    assert_eq!(lump.news(day(28, 19.0), &calendar), None);
    // But a season's.
    let season = lump.session(CareerPeriod::Season, now(), &calendar);
    assert_eq!(season, None, "no season known");
    lump.season = Some(25);
    let season = lump
        .session(CareerPeriod::Season, now(), &calendar)
        .unwrap();
    assert_eq!(season.competitive.played, 6);
    both.since = Some(day(27, 12.0));
    lump.changes = vec![both.clone()];
    assert!(!lump.lumped(&both, &calendar));
    let last = lump.session(CareerPeriod::Last, now(), &calendar).unwrap();
    assert_eq!(last.competitive.played, 6);
    // One night's two runs are one session; with no look before it, a change is never several.
    both.since = Some(day(25, 12.0));
    lump.runs.remove(0);
    ran(&mut lump, day(27, 23.0), day(28, 1.0), 1);
    assert!(!lump.lumped(&both, &calendar));
    both.since = None;
    ran(&mut lump, day(26, 20.0), day(26, 22.0), 3);
    assert!(!lump.lumped(&both, &calendar));
}

#[test]
fn runs_of_one_night() {
    // Runs of the same night less than ten minutes apart are one night's play.
    let calendar = utc();
    let mut night = CareerHistory::default();
    ran(&mut night, day(28, 18.0), day(28, 19.0), 2);
    ran(&mut night, day(28, 19.1), day(28, 19.5), 1);
    assert_eq!(night.joined(day(28, 19.6), &calendar), 3);
    assert_eq!(night.joined(day(28, 20.0), &calendar), 0);
    // The run that began then (kept when the program quit during this game) isn't before it.
    assert_eq!(night.joined(day(28, 19.1), &calendar), 2);
    assert_eq!(night.joined(day(28, 19.1) + 999, &calendar), 2);
    // Ten minutes to the second are no longer the same play.
    let ten = day(28, 19.5) + 600 * SECOND;
    assert_eq!(night.joined(ten - 1, &calendar), 3);
    assert_eq!(night.joined(ten, &calendar), 0);
    // Earlier tonight: every run of the night (from 4 am), however long ago, and when the first began.
    ran(&mut night, day(28, 3.0), day(28, 3.5), 7);
    ran(&mut night, day(28, 5.0), day(28, 6.0), 4);
    night.ran(run(day(28, 12.0), day(28, 12.5), None), clock());
    let earlier = night.earlier_tonight(day(28, 20.0), &calendar);
    let first = Some(day(28, 5.0));
    assert_eq!(earlier, Earlier { matches: 7, first });
    let earlier = night.earlier_tonight(day(28, 19.1), &calendar);
    assert_eq!(earlier, Earlier { matches: 6, first });
    let none = Earlier {
        matches: 0,
        first: None,
    };
    assert_eq!(night.earlier_tonight(day(28, 5.0), &calendar), none);
    assert_eq!(night.earlier_tonight(day(29, 20.0), &calendar), none);
    let late = night.earlier_tonight(day(28, 3.9), &calendar);
    assert_eq!(
        (late.matches, late.first),
        (7, Some(day(28, 3.0))),
        "the night before's"
    );
    // Before 4 am, the night before's runs join too.
    let mut late = CareerHistory::default();
    ran(&mut late, day(27, 23.0), day(27, 23.95), 2);
    assert_eq!(late.joined(day(28, 0.1), &calendar), 2);
    ran(&mut late, day(28, 3.9), day(28, 3.95), 1);
    assert_eq!(late.joined(day(28, 4.0), &calendar), 0, "a new night");
}

#[test]
fn the_week_starts_at_four_on_its_first_day() {
    // As its records do: a Sunday night's game is last week's.
    let calendar = utc();
    let mut span = CareerHistory::default();
    ran(&mut span, day(26, 3.0), day(26, 5.0), 1);
    let inside = span.played_this_week(day(26, 12.0), None, 0, &calendar);
    assert_eq!(inside, HOUR, "only the part inside this week");
    let mut span = CareerHistory::default();
    ran(&mut span, day(25, 23.0), day(26, 1.0), 1);
    let sunday = span.played_this_week(day(26, 12.0), None, 0, &calendar);
    assert_eq!(sunday, 0, "1 am on Sunday night: last week's");
    // Swift: DiscordCardTests. For the hours as for the records.
    let week = CareerHistory {
        runs: vec![
            run(day(26, 1.0), day(26, 2.0), Some(1)),
            run(day(26, 5.0), day(26, 6.0), Some(1)),
        ],
        ..CareerHistory::default()
    };
    assert_eq!(
        week.played_this_week(day(26, 20.0), None, 0, &calendar),
        HOUR
    );
    let start = |time| CareerHistory::week(time, &calendar).map(|week| week.start);
    assert_eq!(start(day(26, 3.0)), Some(day(19, 4.0)));
    assert_eq!(start(day(26, 5.0)), Some(day(26, 4.0)));
    // Both of its ends are in it, as in Swift.
    let this = CareerHistory::week(now(), &calendar).unwrap();
    assert_eq!(
        this,
        Week {
            start: day(26, 4.0),
            end: day(33, 4.0)
        }
    );
    assert!(this.contains(this.start) && this.contains(this.end) && this.contains(now()));
    assert!(!this.contains(this.start - 1) && !this.contains(this.end + 1));
    // From Sunday, where the player's weeks do.
    let sunday = Calendar::new(calendar.zone.clone(), Weekday::Sunday);
    let from = |time| CareerHistory::week(time, &sunday).map(|week| week.start);
    assert_eq!(from(day(26, 5.0)), Some(day(25, 4.0)));
    assert_eq!(from(day(25, 3.0)), Some(day(18, 4.0)));
    // A date no calendar has is in no week, and nothing is played in it.
    assert_eq!(CareerHistory::week(i64::MAX, &calendar), None);
    assert_eq!(CareerHistory::week(i64::MIN, &calendar), None);
    assert_eq!(week.played_this_week(i64::MAX, None, 0, &calendar), 0);
    let _ = CareerHistory::night(i64::MIN, &calendar);
}

#[test]
fn a_change_is_news_for_the_night() {
    // Until a game opens after the one it came from on a later night: a crash or a relaunch the same night
    // keeps it.
    let calendar = utc();
    let mut news = season();
    let at = |news: &CareerHistory, start| news.news(start, &calendar).map(|change| change.at);
    assert_eq!(at(&news, day(28, 21.0)), Some(day(28, 13.0)));
    ran(&mut news, day(28, 14.0), day(28, 16.0), 1);
    assert!(at(&news, day(28, 21.0)).is_some() && at(&news, day(28, 14.0)).is_some());
    ran(&mut news, day(29, 20.0), day(29, 21.0), 1);
    assert_eq!(
        at(&news, day(29, 22.0)),
        None,
        "a game on a later night ends it"
    );
    assert_eq!(CareerHistory::default().news(now(), &calendar), None);
}

#[test]
fn the_nights_played_of_the_last_seven() {
    // No streak.
    let calendar = utc();
    let mut spread = CareerHistory::default();
    for date in [22, 24, 26] {
        ran(&mut spread, day(date, 20.0), day(date, 21.0), 1);
    }
    let played = |nights, playing| spread.nights_played(nights, now(), playing, None, &calendar);
    assert_eq!((played(7, true), played(7, false)), (4, 3));
    assert_eq!(
        (
            played(6, true),
            played(3, false),
            played(0, true),
            played(-1, true)
        ),
        (3, 1, 0, 0)
    );
}

#[test]
fn the_rank_grows_stale() {
    // It is not shown once matches were played after a look more than two days old; a break with none keeps
    // it.
    let mut stale = CareerHistory::default();
    look(
        &mut stale,
        day(20, 12.0),
        Some(25),
        &[rank(Tank, "gold", 1)],
        None,
    );
    assert!(!stale.rank_stale(day(23, 12.0)));
    ran(&mut stale, day(21, 20.0), day(21, 21.0), 0);
    assert!(
        !stale.rank_stale(day(23, 12.0)),
        "a run with no match changes nothing"
    );
    ran(&mut stale, day(22, 20.0), day(22, 21.0), 3);
    assert!(stale.rank_stale(day(23, 12.0)) && !stale.rank_stale(day(22, 11.0)));
    assert!(!stale.rank_stale(day(22, 12.0)), "two days to the minute");
    let mut opened = CareerHistory::default();
    look(
        &mut opened,
        day(20, 12.0),
        Some(25),
        &[rank(Tank, "gold", 1)],
        None,
    );
    ran(&mut opened, day(20, 11.9), day(20, 14.0), 3);
    let after = "the matches of the run the look was made in came after it";
    assert!(opened.rank_stale(day(23, 12.0)), "{after}");
    // A run whose matches weren't counted may have had some.
    let mut unfollowed = CareerHistory::default();
    look(&mut unfollowed, day(20, 12.0), None, &[], None);
    unfollowed.ran(run(day(21, 20.0), day(21, 21.0), None), clock());
    assert!(unfollowed.rank_stale(day(23, 12.0)));
    assert!(!CareerHistory::default().rank_stale(now()));
}

#[test]
fn what_is_kept_and_for_how_long() {
    // Another BattleTag: the profile's history goes, this computer's runs stay.
    let mut other = season();
    ran(&mut other, day(1, 20.0), day(1, 21.0), 1);
    other.forget_profile();
    assert!(other.changes.is_empty() && other.season_peak.is_empty());
    assert_eq!((other.looked, other.runs.len()), (None, 1));
    // Old runs and changes leave after about a year.
    let mut year = CareerHistory::default();
    let long_ago = CareerHistory::KEPT + HOUR;
    ran(
        &mut year,
        day(1, 20.0) - long_ago,
        day(1, 21.0) - long_ago,
        1,
    );
    ran(&mut year, day(1, 20.0), day(1, 21.0), 1);
    assert_eq!(year.runs.len(), 1);
    // A date far ahead (the computer's clock was wrong) clears nothing.
    let ahead = clock() + 800 * DAY;
    ran(&mut year, ahead, ahead + HOUR, 1);
    assert_eq!(year.runs.len(), 2);
    // Kept to the minute: 400 days back from the newest stays, a second more goes.
    let mut edge = CareerHistory::default();
    ran(
        &mut edge,
        day(1, 19.0) - CareerHistory::KEPT,
        day(1, 21.0) - CareerHistory::KEPT - SECOND,
        1,
    );
    ran(
        &mut edge,
        day(1, 20.0) - CareerHistory::KEPT,
        day(1, 21.0) - CareerHistory::KEPT,
        2,
    );
    ran(&mut edge, day(1, 20.0), day(1, 21.0), 3);
    assert_eq!(matches(edge.runs.iter()), [Some(2), Some(3)]);
    // The changes the same, by the newest of them.
    let mut told = CareerHistory::default();
    let old = change(day(1, 21.0) - long_ago, Tally::new(1, 1, 0));
    look(&mut told, day(1, 22.0) - long_ago, Some(25), &[], Some(old));
    assert_eq!(told.changes.len(), 1);
    look(
        &mut told,
        day(1, 22.0),
        Some(25),
        &[],
        Some(change(day(1, 21.0), Tally::new(2, 1, 1))),
    );
    assert_eq!(told.changes.len(), 1);
    assert_eq!(told.changes[0].session.competitive.played, 2);
    let mut wrong = change(ahead, Tally::new(3, 0, 3));
    wrong.season = None;
    look(&mut told, day(2, 22.0), Some(25), &[], Some(wrong));
    assert_eq!(
        told.changes.len(),
        2,
        "a change dated far ahead clears nothing"
    );
    // A change told late goes in its place.
    let late = change(day(1, 12.0), Tally::new(4, 4, 0));
    look(&mut told, day(3, 22.0), Some(25), &[], Some(late));
    let played: Vec<i64> = told
        .changes
        .iter()
        .map(|change| change.session.competitive.played)
        .collect();
    assert_eq!(played, [4, 2, 3]);
}

#[test]
fn a_run_taken_up_again_replaces_what_was_kept_of_it() {
    let mut history = CareerHistory::default();
    ran(&mut history, day(28, 20.0), day(28, 20.5), 1);
    ran(&mut history, day(27, 20.0), day(27, 21.0), 2);
    ran(&mut history, day(28, 20.0) + 999, day(28, 22.0), 3);
    assert_eq!(matches(history.runs.iter()), [Some(2), Some(3)]);
    assert_eq!(history.runs[1].end, day(28, 22.0));
    ran(&mut history, day(28, 20.0) - 1, day(28, 23.0), 4);
    let apart = "a second apart: another run, in the order they began";
    assert_eq!(
        matches(history.runs.iter()),
        [Some(2), Some(4), Some(3)],
        "{apart}"
    );
}

#[test]
fn the_export() {
    // Everything kept, oldest first: a run's times and matches, a change's games, hero, rank and divisions.
    let calendar = utc();
    let mut export = CareerHistory::default();
    let mut moved = change(day(27, 22.0), Tally::new(3, 2, 1));
    moved.session.quickplay = Tally::new(2, 1, 1);
    moved.session.other = Some(1);
    moved.session.hero = Some("ana".into());
    moved.session.rank = Some(rank(Support, "gold", 1));
    moved.rank_steps = Some(2);
    export.changes = vec![moved];
    ran(&mut export, day(27, 20.0), day(27, 21.5), 5);
    export.ran(run(day(28, 20.0), day(28, 21.0), None), clock());
    let hero = |name: &str| {
        let ana = CareerHero {
            name: name.to_string(),
            portrait: None,
            role: Some(Support),
        };
        Heroes::from([("ana".to_string(), ana)])
    };
    let csv = export.csv(&hero("Ana, \"the\" sniper"), &calendar);
    assert!(csv.starts_with('\u{FEFF}') && csv.ends_with("\r\n"));
    let rows: Vec<&str> = csv['\u{FEFF}'.len_utf8()..]
        .split_terminator("\r\n")
        .collect();
    assert_eq!(
        rows,
        [
            "Started,Ended,What,Matches,Competitive,Quick Play,Hero,Rank,Divisions",
            "2026-10-27 20:00,2026-10-27 21:30,Played on this Mac,5,,,,,",
            ",2026-10-27 22:00,Profile change,6,2–1,1–1,\"Ana, \"\"the\"\" sniper\",Support: Gold 1,+2",
            "2026-10-28 20:00,2026-10-28 21:00,Played on this Mac,,,,,,",
        ]
    );
    // A name that a spreadsheet would work out as a formula is kept as text.
    let formula = export.csv(&hero("=HYPERLINK(\"x\")"), &calendar);
    assert!(
        formula.contains(",\"'=HYPERLINK(\"\"x\"\")\",Support: Gold 1,"),
        "{formula}"
    );
    for (name, kept) in [
        ("+1", "'+1"),
        ("-1", "'-1"),
        ("@a", "'@a"),
        ("a=b", "a=b"),
        ("", ""),
    ] {
        assert_eq!(as_text(name), kept);
    }
    // A hero the list doesn't have goes by its key; a rank that fell, by its sign; one that didn't move, 0.
    let mut fell = export.clone();
    fell.changes[0].rank_steps = Some(-1);
    assert!(fell
        .csv(&Heroes::new(), &calendar)
        .contains(",1–1,ana,Support: Gold 1,-1\r\n"));
    fell.changes[0].rank_steps = Some(0);
    fell.changes[0].session.competitive = Tally::default();
    assert!(fell
        .csv(&Heroes::new(), &calendar)
        .contains(",Profile change,3,,1–1,ana,Support: Gold 1,0\r\n"));
    // In the player's own time, and nothing kept is the heading alone.
    let santiago = Calendar::named("America/Santiago", Weekday::Monday).unwrap();
    assert!(export
        .csv(&Heroes::new(), &santiago)
        .contains("\r\n2026-10-27 17:00,2026-10-27 18:30,"));
    let heading =
        "\u{FEFF}Started,Ended,What,Matches,Competitive,Quick Play,Hero,Rank,Divisions\r\n";
    assert_eq!(
        CareerHistory::default().csv(&Heroes::new(), &calendar),
        heading
    );
    // A line break in a field is quoted too.
    assert_eq!(quoted("a\nb"), "\"a\nb\"");
    assert_eq!(quoted("a\u{2028}b"), "\"a\u{2028}b\"");
    assert_eq!(
        (quoted("a b"), quoted("")),
        ("a b".to_string(), String::new())
    );
    // A run and a change that end together: the run first.
    let mut together = CareerHistory {
        changes: vec![change(day(27, 21.5), Tally::new(1, 1, 0))],
        ..CareerHistory::default()
    };
    ran(&mut together, day(27, 20.0), day(27, 21.5), 5);
    let csv = together.csv(&Heroes::new(), &calendar);
    let whats: Vec<&str> = csv
        .split("\r\n")
        .filter_map(|row| row.split(',').nth(2))
        .collect();
    assert_eq!(whats, ["What", "Played on this Mac", "Profile change"]);
    // Off a Mac the run doesn't say Mac.
    let elsewhere = together.csv_on(&Heroes::new(), &calendar, false);
    assert!(elsewhere.contains(",Played on this computer,5,"));
    assert!(!elsewhere.contains("Mac"));
}

// Swift: CareerProfileTests.heroHours (what the file keeps of them is in history_store.rs).

fn totals(competitive: (i64, &[(&str, i64)]), quickplay: (i64, &[(&str, i64)])) -> Modes {
    let mode = |(played, heroes): (i64, &[(&str, i64)])| ModeStats {
        games: Tally::new(played, 0, 0),
        heroes: times(heroes),
        ..ModeStats::default()
    };
    Modes::from([
        (COMPETITIVE.to_string(), mode(competitive)),
        (QUICKPLAY.to_string(), mode(quickplay)),
    ])
}
const T0: Millis = 1_800_000_000_000;
fn no_role(_: &str) -> Option<Role> {
    None
}

#[test]
fn the_hours_counted() {
    // From the first look's totals, each look's gains mode by mode, and a mode that started over (Competitive
    // at a new season) all new.
    let mut history = CareerHistory::default();
    let heroes = |history: &CareerHistory| history.hours.as_ref().map(|hours| hours.heroes.clone());
    history.count(&Modes::new(), T0, false, false, no_role);
    assert_eq!(history.hours, None, "no totals, nothing counted");
    let first = totals(
        (40, &[("ana", 36000), ("juno", 7200)]),
        (10, &[("juno", 3600)]),
    );
    history.count(&first, T0, false, false, no_role);
    assert_eq!(
        heroes(&history),
        Some(times(&[("ana", 36000), ("juno", 10800)]))
    );
    assert_eq!(history.hours.as_ref().map(|hours| hours.since), Some(T0));
    // The same totals again add nothing; more of them add the difference.
    history.count(&first, T0 + 60 * SECOND, false, false, no_role);
    let more = totals(
        (42, &[("ana", 37800), ("juno", 7200)]),
        (12, &[("juno", 4200), ("kiriko", 900)]),
    );
    history.count(&more, T0 + 120 * SECOND, false, false, no_role);
    assert_eq!(
        heroes(&history),
        Some(times(&[("ana", 37800), ("juno", 11400), ("kiriko", 900)]))
    );
    assert_eq!(history.hours.as_ref().map(|hours| hours.since), Some(T0));
    // A new season: Competitive starts over, and what it has is all new; last season's hours stay.
    let quick: &[(&str, i64)] = &[("juno", 4200), ("kiriko", 900)];
    history.count(
        &totals((2, &[("juno", 1200)]), (12, quick)),
        T0 + 180 * SECOND,
        true,
        false,
        no_role,
    );
    assert_eq!(
        heroes(&history),
        Some(times(&[("ana", 37800), ("juno", 12600), ("kiriko", 900)]))
    );
    let back = totals((5, &[("juno", 1500), ("ana", 600)]), (12, quick));
    history.count(&back, T0 + 240 * SECOND, false, false, no_role);
    let counted = Some(times(&[("ana", 38400), ("juno", 12900), ("kiriko", 900)]));
    assert_eq!(
        heroes(&history),
        counted,
        "a hero back in the new season counts from nothing"
    );
    // A read taken as the new starting point (it looked wrong twice) counts nothing; the next counts from it.
    let wrong = totals((3, &[("juno", 900)]), (9, &[("juno", 3000)]));
    history.count(&wrong, T0 + 300 * SECOND, false, true, no_role);
    assert_eq!(heroes(&history), counted);
    let next = totals((4, &[("juno", 1200)]), (9, &[("juno", 3000)]));
    history.count(&next, T0 + 360 * SECOND, false, false, no_role);
    assert_eq!(
        heroes(&history),
        Some(times(&[("ana", 38400), ("juno", 13200), ("kiriko", 900)]))
    );
    // What the last look found is what the next counts from.
    let hours = history.hours.clone().unwrap();
    assert_eq!(hours.seen_games, times(&[(COMPETITIVE, 4), (QUICKPLAY, 9)]));
    assert_eq!(hours.seen[COMPETITIVE], times(&[("juno", 1200)]));
    assert_eq!(hours.seen[QUICKPLAY], times(&[("juno", 3000)]));
    assert_eq!(hours.roles, None, "no role told, none kept");
    // Forgetting the profile forgets its hours.
    history.forget_profile();
    assert_eq!(history.hours, None);
}

#[test]
fn each_gain_in_the_role_its_hero_has_then() {
    // A hero moved to another role later keeps its hours.
    let mut roles = CareerHistory::default();
    let sombra = |played, seconds| totals((played, &[("sombra", seconds)]), (0, &[]));
    roles.count(&sombra(1, 3600), T0, false, false, |_| Some(Damage));
    roles.count(&sombra(2, 7200), T0, false, false, |_| Some(Support));
    let counted = roles.hours.as_ref().and_then(|hours| hours.roles.clone());
    assert_eq!(counted, Some(times(&[("damage", 3600), ("support", 3600)])));
    // A hero the list doesn't have counts in none.
    roles.count(&sombra(3, 9000), T0, false, false, |hero| {
        (hero != "sombra").then_some(Open)
    });
    let hours = roles.hours.unwrap();
    assert_eq!(
        hours.roles,
        Some(times(&[("damage", 3600), ("support", 3600)]))
    );
    assert_eq!(hours.heroes, times(&[("sombra", 9000)]));
}

#[test]
fn stats_out_of_all_reason_never_overflow_the_count() {
    // Swift: CareerProfileTests.answers. OverFast's answers are held to a most.
    let category =
        |key: &str| json!([{"category": "game", "stats": [{"key": key, "value": i64::MAX}]}]);
    let mode = |hero: &str| {
        let stats = json!({"all-heroes": category("games_played"), hero: category("time_played")});
        json!({ "career_stats": stats })
    };
    let answer = json!({"stats": {"pc": {"competitive": mode("ana"), "quickplay": mode("juno")}}});
    let wild = overfast::profile(answer.to_string().as_bytes()).unwrap();
    assert_eq!(wild[COMPETITIVE].heroes["ana"], overfast::MOST);
    let mut counted = CareerHistory::default();
    for _ in 0..3 {
        counted.count(&wild, clock(), false, false, no_role);
    }
    let most = times(&[("ana", overfast::MOST), ("juno", overfast::MOST)]);
    assert_eq!(counted.hours.map(|hours| hours.heroes), Some(most));
    // What a kept file can say beyond that stops at the largest.
    let mut hours = HeroHours::new(T0);
    for seconds in [i64::MAX, i64::MAX - 1, i64::MAX] {
        let both = totals((0, &[("ana", seconds)]), (0, &[("ana", i64::MAX)]));
        hours.count(&both, true, false, |_| Some(Support));
    }
    assert_eq!(hours.heroes, times(&[("ana", i64::MAX)]));
    assert_eq!(hours.roles, Some(times(&[("support", i64::MAX)])));
    let fell = totals((0, &[("ana", i64::MIN)]), (0, &[("ana", i64::MIN)]));
    hours.count(&fell, false, false, no_role);
    assert_eq!(hours.heroes, times(&[("ana", i64::MAX)]));
}

// The rest of CareerHistory.swift.

#[test]
fn a_changes_moves() {
    // From the ranks kept, else as an older version counted them.
    let mut moved = change(day(28, 13.0), Tally::new(1, 1, 0));
    assert_eq!((moved.moves(), moved.steps()), (None, None));
    moved.rank_steps = Some(1);
    assert_eq!(moved.steps(), Some(1), "what an older version kept");
    moved.session.rank = Some(rank(Open, "emerald", 1));
    moved.rank_moves = Some(times(&[("tank", 1), ("open", -2)]));
    assert_eq!(moved.moves(), moved.rank_moves);
    assert_eq!(moved.steps(), Some(-2), "the told rank's own");
    moved.rank_moves = Some(times(&[("tank", 1)]));
    assert_eq!(
        moved.steps(),
        Some(1),
        "none kept for its role: the count kept"
    );
    // The ranks kept come first: worked out again, for the roles that moved on a ladder this version knows.
    let kept = |before: &str, after: &str| vec![before.to_string(), after.to_string()];
    moved.ranked = Some(BTreeMap::from([
        ("tank".to_string(), kept("gold 1", "platinum 5")),
        ("open".to_string(), kept("emerald 1", "platinum 2")),
        ("support".to_string(), kept("gold 3", "gold 3")),
        ("damage".to_string(), kept("mythic 3", "gold 3")),
    ]));
    assert_eq!(moved.moves(), Some(times(&[("tank", 1), ("open", -6)])));
    assert_eq!(moved.steps(), Some(-6));
    moved.session.rank = Some(rank(Support, "gold", 3));
    assert_eq!(
        moved.steps(),
        Some(1),
        "its role didn't move: the count kept"
    );
    moved.ranked = Some(BTreeMap::from([
        ("tank".to_string(), vec!["gold 1".to_string()]),
        ("open".to_string(), vec![]),
        (
            "support".to_string(),
            vec!["gold 3".into(), "gold 2".into(), "gold 1".into()],
        ),
    ]));
    assert_eq!(moved.moves(), Some(times(&[])), "kept, and none read");
    moved.rank_steps = None;
    assert_eq!(moved.steps(), None);
}

#[test]
fn sessions_added_up() {
    let best = |value| {
        Some(crate::career::model::CareerBest {
            key: "kill_streak_best".into(),
            value,
        })
    };
    let mut total = LastSession {
        competitive: Tally::new(3, 2, 1),
        quickplay: Tally::new(1, 0, 1),
        other: Some(2),
        hero: Some("ana".into()),
        role: Some(Support),
        eliminations: 10,
        deaths: 5,
        damage: 1000,
        healing: 2000,
        best: best(9),
        rank: Some(rank(Support, "gold", 2)),
        promoted: true,
    };
    // Best, rank and hero are the latest's, when it has them.
    let quiet = LastSession {
        quickplay: Tally::new(2, 1, 1),
        other: Some(1),
        eliminations: 1,
        deaths: 2,
        damage: 3,
        healing: 4,
        ..LastSession::default()
    };
    total.add(&quiet);
    assert_eq!(
        (total.competitive, total.quickplay),
        (Tally::new(3, 2, 1), Tally::new(3, 1, 2))
    );
    assert_eq!((total.other, total.played()), (Some(3), 9));
    assert_eq!(
        (
            total.eliminations,
            total.deaths,
            total.damage,
            total.healing
        ),
        (11, 7, 1003, 2004)
    );
    assert_eq!(
        (total.hero.as_deref(), total.role, total.best.clone()),
        (Some("ana"), Some(Support), best(9))
    );
    assert_eq!(
        (total.rank.clone(), total.promoted),
        (Some(rank(Support, "gold", 2)), true)
    );
    let later = LastSession {
        competitive: Tally::new(1, 0, 1),
        hero: Some("reinhardt".into()),
        role: Some(Tank),
        best: best(12),
        rank: Some(rank(Tank, "gold", 4)),
        promoted: false,
        ..LastSession::default()
    };
    total.add(&later);
    assert_eq!(total.competitive, Tally::new(4, 2, 2));
    assert_eq!(
        (total.hero.as_deref(), total.role, total.best.clone()),
        (Some("reinhardt"), Some(Tank), best(12))
    );
    assert_eq!(
        (total.rank.clone(), total.promoted),
        (Some(rank(Tank, "gold", 4)), false)
    );
    // Other modes count only when every change told them.
    assert_eq!(total.other, None);
    total.add(&quiet);
    assert_eq!(total.other, None);
    assert_eq!(
        Tally::new(1, 2, 3) + Tally::new(10, 20, 30),
        Tally::new(11, 22, 33)
    );
    // Numbers out of all reason stop at the largest.
    let most = LastSession {
        competitive: Tally::new(i64::MAX, i64::MAX, 0),
        other: Some(i64::MAX),
        eliminations: i64::MAX,
        ..LastSession::default()
    };
    let mut wild = most.clone();
    wild.add(&most);
    assert_eq!(
        (wild.competitive.played, wild.other, wild.eliminations),
        (i64::MAX, Some(i64::MAX), i64::MAX)
    );
}

#[test]
fn another_players_part_is_set_aside() {
    let mut history = season();
    ran(&mut history, day(28, 18.0), day(28, 19.0), 2);
    history.count(
        &totals((1, &[("ana", 600)]), (0, &[])),
        day(28, 19.0),
        false,
        false,
        no_role,
    );
    history.player = Some("Main-1234".into());
    let mains = history.clone();
    // The same player: nothing moves.
    history.switch_player(None, "Main-1234");
    assert_eq!(history, mains);
    // Another one: this one's part waits apart, without this computer's runs, and a new part begins.
    history.switch_player(Some("Ignored-1"), "Alt-5678");
    assert_eq!(history.player.as_deref(), Some("Alt-5678"));
    assert!(history.changes.is_empty() && history.hours.is_none() && history.season.is_none());
    assert_eq!((history.looked, history.season_follows), (None, false));
    assert_eq!(history.runs, mains.runs, "this computer's runs stay");
    let parked = history.parked.clone().unwrap();
    assert_eq!(parked.keys().collect::<Vec<_>>(), ["Main-1234"]);
    let part = &parked["Main-1234"];
    assert!(part.runs.is_empty() && part.parked.is_none());
    assert_eq!(
        (&part.changes, &part.hours, &part.player),
        (&mains.changes, &mains.hours, &mains.player)
    );
    // Back: its part returns whole, and the other's waits.
    look(
        &mut history,
        day(29, 12.0),
        Some(26),
        &[rank(Open, "gold", 3)],
        None,
    );
    history.switch_player(None, "Main-1234");
    let alts = history.parked.take().unwrap();
    assert_eq!(history, mains);
    assert_eq!(alts.keys().collect::<Vec<_>>(), ["Alt-5678"]);
    assert_eq!(
        (alts["Alt-5678"].season, alts["Alt-5678"].looked),
        (Some(26), Some(day(29, 12.0)))
    );
    // An older file doesn't say whose part it holds: the player the settings kept names it.
    let mut older = season();
    older.switch_player(Some("Main-1234"), "Alt-5678");
    let part = &older.parked.as_ref().unwrap()["Main-1234"];
    assert_eq!((part.player.as_deref(), part.changes.len()), (None, 3));
    // No one's (nothing kept said whose), or the same player's by the settings: forgotten, not set aside.
    let mut no_ones = season();
    no_ones.switch_player(None, "Alt-5678");
    assert_eq!((no_ones.parked, no_ones.changes.len()), (None, 0));
    let mut same = season();
    same.switch_player(Some("Alt-5678"), "Alt-5678");
    assert_eq!(
        (same.parked, same.changes.len(), same.player.as_deref()),
        (None, 0, Some("Alt-5678"))
    );
}

#[test]
fn four_parts_at_most_wait_apart() {
    // The one seen longest ago goes (one never seen first, and the first by name of two alike).
    let mut history = CareerHistory::default();
    for (player, seen) in [
        ("A-1", Some(5.0)),
        ("B-2", Some(3.0)),
        ("C-3", None),
        ("D-4", Some(4.0)),
        ("E-5", Some(3.0)),
    ] {
        history.switch_player(None, player);
        history.looked = seen.map(|hour| day(20, hour));
    }
    let waiting = |history: &CareerHistory| {
        let parked = history.parked.as_ref();
        parked.map(|parked| parked.keys().cloned().collect::<Vec<_>>().join(" "))
    };
    assert_eq!(waiting(&history).as_deref(), Some("A-1 B-2 C-3 D-4"));
    history.switch_player(None, "F-6");
    assert_eq!(
        waiting(&history).as_deref(),
        Some("A-1 B-2 D-4 E-5"),
        "never seen: the first to go"
    );
    history.looked = Some(day(20, 1.0));
    history.switch_player(None, "G-7");
    assert_eq!(
        waiting(&history).as_deref(),
        Some("A-1 B-2 D-4 E-5"),
        "seen longest ago: itself"
    );
    history.looked = Some(day(20, 9.0));
    history.switch_player(None, "H-8");
    assert_eq!(
        waiting(&history).as_deref(),
        Some("A-1 D-4 E-5 G-7"),
        "two alike: the first by name"
    );
    // One that comes back makes room.
    history.switch_player(None, "D-4");
    assert_eq!(waiting(&history).as_deref(), Some("A-1 E-5 G-7 H-8"));
    assert_eq!(history.looked, Some(day(20, 4.0)));
}

#[test]
fn when_each_season_began() {
    let began = |season| CareerHistory::season_start(season).map(iso8601::text);
    assert_eq!(began(26).as_deref(), Some("2026-12-08T19:00:00Z"));
    assert_eq!(began(21).as_deref(), Some("2026-02-10T19:00:00Z"));
    assert_eq!(
        (began(20), began(27), began(0), began(-1)),
        (None, None, None, None)
    );
    // Every one listed reads, each after the one before.
    let starts: Vec<Millis> = SEASON_STARTS
        .iter()
        .map(|(season, _)| CareerHistory::season_start(*season).unwrap())
        .collect();
    assert!(starts.is_sorted() && starts.len() == 6);
    assert_eq!(
        SEASON_STARTS.map(|(season, _)| season),
        [21, 22, 23, 24, 25, 26]
    );
    assert_eq!(
        (CareerHistory::KEPT, CareerHistory::STALE),
        (400 * 86_400_000, 2 * 86_400_000)
    );
    assert_eq!(
        (CareerHistory::AWAY, CareerHistory::NIGHT_ENDS),
        (3 * 86_400_000, 4 * 3_600_000)
    );
}
