//! What this computer remembers of the profile and of the runs it saw (Swift: CareerHistory.swift): the game's runs
//! here (no BattleTag needed), the profile's changes, dated by the profile's own time, and each hero's hours
//! (HeroHours). One file (history_store.rs), kept a little over a year. A field added later must be optional.
//!
//! Swift: a moment there is a Date and a length of time a TimeInterval in seconds; here both are `Millis`.
//! Swift: its numbers trap when they overflow; here they stop at the largest (a kept file can say anything).

use super::model::{CareerRank, Heroes, LastSession, Modes, Role, Tally, COMPETITIVE};
use crate::time::{iso8601, iso8601_opt, millis, Calendar};
use crate::tracker::PlayedRun;
use crate::words::text;
use crate::Millis;
use jiff::civil::Date;
use jiff::Span;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

pub use super::history_store::CareerHistoryStore;
/// The times the card's records cover. All time is the profile's own totals (CareerCard), not the history's.
// Swift: defined in CareerHistory.swift. Here it is defined with the card's other choices, which a share code
// counts.
pub use crate::design::template::CareerPeriod;

const SECOND: Millis = 1_000;
const HOUR: Millis = 3_600 * SECOND;
const DAY: Millis = 24 * HOUR;

/// A hero that passed a milestone, and the hours it passed (Swift: ProfileChange.Milestone).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Milestone {
    pub hero: String,
    pub hours: i64,
}

/// One change of the profile: what the sessions between two looks did, and when they ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileChange {
    /// The profile's own time: the second the game closed after them.
    #[serde(with = "iso8601")]
    pub at: Millis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season: Option<i64>,
    pub session: LastSession,
    /// Seconds each hero was played, both modes together (OverFast's keys).
    pub heroes: BTreeMap<String, i64>,
    /// Divisions the last session's rank moved (LastSession.rank); none when it didn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank_steps: Option<i64>,
    /// The look before this one: a change covering more than one night (looks missed for days) is several
    /// sessions, never told as one.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "iso8601_opt")]
    pub since: Option<Millis>,
    /// Divisions each role moved; none in what an older version kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank_moves: Option<BTreeMap<String, i64>>,
    /// A rank above the role's best so far this season (set as the change is kept; a season's first ranks are
    /// none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season_high: Option<CareerRank>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<Milestone>,
    /// Each ranked role's rank before and after ("gold 3"), so moves are worked out again if the ladder changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ranked: Option<BTreeMap<String, Vec<String>>>,
}

impl ProfileChange {
    /// The change between two looks' totals.
    pub fn new(
        at: Millis,
        season: Option<i64>,
        session: LastSession,
        before: &Modes,
        after: &Modes,
    ) -> Self {
        let (old, new) = (time_by_hero(before), time_by_hero(after));
        let gains = new.into_iter().filter_map(|(hero, seconds)| {
            let was = old.get(hero).copied().unwrap_or(0);
            (seconds > was).then(|| (hero.to_string(), seconds.saturating_sub(was)))
        });
        Self {
            at,
            season,
            session,
            heroes: gains.collect(),
            rank_steps: None,
            since: None,
            rank_moves: None,
            season_high: None,
            milestone: None,
            ranked: None,
        }
    }

    /// Divisions each role moved: from the ranks kept, else as an older version counted them.
    pub fn moves(&self) -> Option<BTreeMap<String, i64>> {
        let Some(ranked) = &self.ranked else {
            return self.rank_moves.clone();
        };
        let moved = ranked.iter().filter_map(|(role, ranks)| {
            let [before, after] = ranks.as_slice() else {
                return None;
            };
            let (before, after) = (CareerRank::place_of(before)?, CareerRank::place_of(after)?);
            (after != before).then(|| (role.clone(), after - before))
        });
        Some(moved.collect())
    }

    /// Divisions the last session's rank moved, as `moves` reads them.
    pub fn steps(&self) -> Option<i64> {
        let told = self.session.rank.as_ref();
        let moved = told.and_then(|rank| self.moves()?.get(rank.role.raw()).copied());
        moved.or(self.rank_steps)
    }

    /// Hours on a hero worth telling: 10, 25 and 50, then every hundred.
    pub fn is_milestone(hours: i64) -> bool {
        [10, 25, 50].contains(&hours) || (hours >= 100 && hours % 100 == 0)
    }

    /// The highest milestone any hero passed between two of this program's counts (the first by name on a tie).
    pub fn milestone(
        old: &BTreeMap<String, i64>,
        new: &BTreeMap<String, i64>,
    ) -> Option<Milestone> {
        let mut highest: Option<Milestone> = None;
        for (hero, seconds) in new {
            let from = old.get(hero).copied().unwrap_or(0) / 3600;
            let passed = last_milestone(seconds / 3600).filter(|passed| *passed > from);
            let most = highest.as_ref().map_or(0, |highest| highest.hours);
            if let Some(hours) = passed.filter(|passed| *passed > most) {
                let hero = hero.clone();
                highest = Some(Milestone { hero, hours });
            }
        }
        highest
    }
}

/// The highest milestone at or under these hours.
// Swift: looks at each hour from the top down, which never ends for hours out of all reason.
fn last_milestone(hours: i64) -> Option<i64> {
    if hours >= 100 {
        return Some(hours - hours % 100);
    }
    [50, 25, 10].into_iter().find(|mark| *mark <= hours)
}

/// Each hero's seconds over every mode.
fn time_by_hero(modes: &Modes) -> BTreeMap<&str, i64> {
    let mut total = BTreeMap::new();
    for (hero, seconds) in modes.values().flat_map(|mode| &mode.heroes) {
        add(total.entry(hero.as_str()).or_insert(0), *seconds);
    }
    total
}

fn add(sum: &mut i64, more: i64) {
    *sum = sum.saturating_add(more);
}

/// Each hero's time as this program counts it: from the first look, adding each look's gains, never going down at
/// a new season.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeroHours {
    /// The look that started the count.
    #[serde(with = "iso8601")]
    pub since: Millis,
    /// Seconds per hero (OverFast's keys).
    pub heroes: BTreeMap<String, i64>,
    /// What the last look found in each mode (games, each hero's seconds), which the next look's gains count from.
    pub seen_games: BTreeMap<String, i64>,
    pub seen: BTreeMap<String, BTreeMap<String, i64>>,
    /// Seconds per role, each gain in the role its hero had then; none in what an older version kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roles: Option<BTreeMap<String, i64>>,
}

impl HeroHours {
    /// Nothing counted yet, from this look on.
    pub fn new(since: Millis) -> Self {
        Self {
            since,
            heroes: BTreeMap::new(),
            seen_games: BTreeMap::new(),
            seen: BTreeMap::new(),
            roles: None,
        }
    }

    /// A look found these totals. Competitive starts over only at a season's turn (`turned`). `baseline` takes
    /// them as the new start without counting.
    pub fn count(
        &mut self,
        modes: &Modes,
        turned: bool,
        baseline: bool,
        role: impl Fn(&str) -> Option<Role>,
    ) {
        for (mode, stats) in modes {
            if !baseline {
                let before = self.seen.get(mode);
                let over = turned && mode == COMPETITIVE;
                for (hero, seconds) in &stats.heroes {
                    let was = before.and_then(|before| before.get(hero)).copied();
                    let gained = seconds.saturating_sub(if over { 0 } else { was.unwrap_or(0) });
                    if gained <= 0 {
                        continue;
                    }
                    add(self.heroes.entry(hero.clone()).or_insert(0), gained);
                    if let Some(role) = role(hero) {
                        let roles = self.roles.get_or_insert_with(BTreeMap::new);
                        add(roles.entry(role.raw().to_string()).or_insert(0), gained);
                    }
                }
            }
            self.seen.insert(mode.clone(), stats.heroes.clone());
            self.seen_games.insert(mode.clone(), stats.games.played);
        }
    }
}

/// The season before this one, as it ended: kept at the turn so its story can still be told (no words use it yet).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeasonStory {
    pub season: i64,
    pub first: Vec<CareerRank>,
    pub peak: Vec<CareerRank>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "iso8601_opt")]
    pub from: Option<Millis>,
    #[serde(with = "iso8601")]
    pub to: Millis,
}

/// A week of the player's, from 4 am on its first day to 4 am on the next one's (Swift: DateInterval).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Week {
    pub start: Millis,
    pub end: Millis,
}

impl Week {
    /// Both ends are in, as in Swift's DateInterval.
    pub fn contains(&self, time: Millis) -> bool {
        self.start <= time && time <= self.end
    }
}

/// The runs before a game the same night: their matches, and when the first began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Earlier {
    pub matches: i64,
    pub first: Option<Millis>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CareerHistory {
    pub runs: Vec<PlayedRun>,
    pub changes: Vec<ProfileChange>,
    /// The season last seen, when it was first seen, and whether the one before had been seen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub season: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", with = "iso8601_opt")]
    pub season_seen: Option<Millis>,
    pub season_follows: bool,
    /// This season's first rank and best rank in each role.
    pub season_first: Vec<CareerRank>,
    pub season_peak: Vec<CareerRank>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_season: Option<SeasonStory>,
    /// The last look that found the profile.
    #[serde(skip_serializing_if = "Option::is_none", with = "iso8601_opt")]
    pub looked: Option<Millis>,
    /// Each hero's time as this program has counted it; none until a look has (and in what an older version kept).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hours: Option<HeroHours>,
    /// The player whose profile the changes and hours are from (OverFast's id); none in what an older version
    /// kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub player: Option<String>,
    /// Other players' parts (changes, season, hours; no runs), set aside until their BattleTag is found again: a
    /// few at most.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parked: Option<BTreeMap<String, CareerHistory>>,
    /// The file's format. A newer one is read but never written over. Fields added later must be optional or have
    /// a default.
    pub v: i64,
}

impl Default for CareerHistory {
    fn default() -> Self {
        Self {
            runs: Vec::new(),
            changes: Vec::new(),
            season: None,
            season_seen: None,
            season_follows: false,
            season_first: Vec::new(),
            season_peak: Vec::new(),
            last_season: None,
            looked: None,
            hours: None,
            player: None,
            parked: None,
            v: Self::FORMAT,
        }
    }
}

/// When each season began (Blizzard's patch day, its hour in UTC), by OverFast's numbering: updated with each
/// release, so a season over can be told before the profile catches up.
const SEASON_STARTS: [(i64, &str); 6] = [
    (21, "2026-02-10T19:00:00Z"),
    (22, "2026-04-14T18:00:00Z"),
    (23, "2026-06-16T18:00:00Z"),
    (24, "2026-08-11T18:00:00Z"),
    (25, "2026-10-06T18:00:00Z"),
    (26, "2026-12-08T19:00:00Z"),
];

impl CareerHistory {
    /// Runs and changes are kept this long.
    pub const KEPT: Millis = 400 * DAY;
    /// The rank hides once matches were played after a look older than this.
    pub const STALE: Millis = 2 * DAY;
    /// A game after this long without one is a comeback.
    pub const AWAY: Millis = 3 * DAY;
    /// A night runs until four in the morning: a game at one belongs to the evening before.
    pub const NIGHT_ENDS: Millis = 4 * HOUR;
    pub const FORMAT: i64 = 1;

    /// A run ended. One the program quit during and took up again from the game's start replaces what was kept of
    /// it.
    // Swift: asks the clock itself; here `now` comes in, as everywhere.
    pub fn ran(&mut self, run: PlayedRun, now: Millis) {
        self.runs.retain(|kept| !kept.same_start(&run));
        let newest = newest(run.end, now);
        self.runs.push(run);
        self.runs.sort_by_key(|run| run.start);
        self.runs.retain(|run| newest - run.end <= Self::KEPT);
    }

    /// A look found the profile: its season, ranks and change. `fresh` false: the ranks weren't taken with the
    /// totals, so their age isn't reset.
    // Swift: asks the clock itself for what to keep; here `now` comes in (`time` is the look's own).
    pub fn looked(
        &mut self,
        time: Millis,
        season: Option<i64>,
        ranks: &[CareerRank],
        change: Option<ProfileChange>,
        fresh: bool,
        now: Millis,
    ) {
        // A look with no season (no competitive ranks yet) keeps the one known.
        if let Some(season) = season.filter(|season| Some(*season) != self.season) {
            self.season_follows = self.season.is_some();
            let first = std::mem::take(&mut self.season_first);
            let peak = std::mem::take(&mut self.season_peak);
            if let Some(ended) = self.season.filter(|_| !peak.is_empty()) {
                self.last_season = Some(SeasonStory {
                    season: ended,
                    first,
                    peak,
                    from: self.season_seen,
                    to: time,
                });
            }
            self.season = Some(season);
            self.season_seen = Some(time);
        }
        if let Some(mut change) = change {
            change.season_high = self.season_high(ranks);
            self.changes.push(change);
            self.changes.sort_by_key(|change| change.at);
            let last = self.changes.last().map_or(now, |change| change.at);
            let newest = newest(last, now);
            self.changes
                .retain(|change| newest - change.at <= Self::KEPT);
        }
        for rank in ranks {
            let first = &mut self.season_first;
            if !first.iter().any(|first| first.role == rank.role) {
                first.push(rank.clone());
            }
            let peak = &mut self.season_peak;
            match peak.iter_mut().find(|peak| peak.role == rank.role) {
                Some(peak) if rank.standing() > peak.standing() => *peak = rank.clone(),
                Some(_) => {}
                None => peak.push(rank.clone()),
            }
        }
        if fresh {
            self.looked = Some(time);
        }
    }

    /// The best of these ranks above its role's best so far this season (the first of two alike); none in a season
    /// not seen from its start.
    fn season_high(&self, ranks: &[CareerRank]) -> Option<CareerRank> {
        if !self.season_follows {
            return None;
        }
        let peaks = &self.season_peak;
        let above = |new: &&CareerRank| {
            let beaten =
                |peak: &CareerRank| peak.role == new.role && new.standing() > peak.standing();
            peaks.iter().any(beaten)
        };
        let mut high: Option<&CareerRank> = None;
        for new in ranks.iter().filter(above) {
            if high.is_none_or(|high| high.standing() < new.standing()) {
                high = Some(new);
            }
        }
        high.cloned()
    }

    /// A look found the profile with these totals: their hours are counted (from these, at the first).
    pub fn count(
        &mut self,
        modes: &Modes,
        at: Millis,
        turned: bool,
        baseline: bool,
        role: impl Fn(&str) -> Option<Role>,
    ) {
        if modes.is_empty() {
            return;
        }
        let hours = self.hours.get_or_insert_with(|| HeroHours::new(at));
        hours.count(modes, turned, baseline, role);
    }

    /// The runs since the last change the profile told, whose records come with the next look that finds it
    /// changed.
    pub fn waiting(&self) -> impl Iterator<Item = &PlayedRun> {
        let last = self.changes.last().map_or(Millis::MIN, |change| change.at);
        self.runs.iter().filter(move |run| run.start > last)
    }

    /// The runs a change covers: those since the change before it (Blizzard can update before the game closes).
    pub fn runs_for(&self, change: &ProfileChange) -> impl Iterator<Item = &PlayedRun> {
        let at = change.at;
        let earlier = self.changes.iter().rev().find(|kept| kept.at < at);
        let before = earlier.map_or(Millis::MIN, |kept| kept.at);
        let covered = move |run: &&PlayedRun| run.start <= at && run.end > before;
        self.runs.iter().filter(covered)
    }

    /// Another player's profile was found: this one's part is set aside (by `old` in an older file) and that
    /// player's comes back if it was.
    pub fn switch_player(&mut self, old: Option<&str>, id: &str) {
        if self.player.as_deref() == Some(id) {
            return;
        }
        let mut aside = self.parked.take().unwrap_or_default();
        let owner = self.player.as_deref().or(old).filter(|owner| *owner != id);
        if let Some(owner) = owner.map(str::to_string) {
            let runs = std::mem::take(&mut self.runs);
            aside.insert(owner, self.clone());
            self.runs = runs;
        }
        let back = aside.remove(id);
        self.forget_profile();
        if let Some(back) = back {
            self.changes = back.changes;
            self.season = back.season;
            self.season_seen = back.season_seen;
            self.season_follows = back.season_follows;
            self.season_first = back.season_first;
            self.season_peak = back.season_peak;
            self.last_season = back.last_season;
            self.looked = back.looked;
            self.hours = back.hours;
        }
        self.player = Some(id.to_string());
        // Four at most: the one seen longest ago goes.
        while aside.len() > 4 {
            let mut oldest: Option<(&String, Millis)> = None;
            for (owner, part) in &aside {
                let looked = part.looked.unwrap_or(Millis::MIN);
                if oldest.is_none_or(|(_, least)| looked < least) {
                    oldest = Some((owner, looked));
                }
            }
            let Some(owner) = oldest.map(|(owner, _)| owner.clone()) else {
                break;
            };
            aside.remove(&owner);
        }
        self.parked = (!aside.is_empty()).then_some(aside);
    }

    pub fn forget_profile(&mut self) {
        self.player = None;
        self.changes = Vec::new();
        self.season = None;
        self.season_seen = None;
        self.season_follows = false;
        self.season_first = Vec::new();
        self.season_peak = Vec::new();
        self.last_season = None;
        self.looked = None;
        self.hours = None;
    }

    /// What a period's changes add up to; none when none falls in it, and for all time. Days run from 4 am; a
    /// change of several sessions counts in none.
    pub fn session(
        &self,
        period: CareerPeriod,
        now: Millis,
        calendar: &Calendar,
    ) -> Option<LastSession> {
        let picked = self.changes_in(period, now, calendar);
        let (first, later) = picked.split_first()?;
        let mut total = first.session.clone();
        for change in later {
            total.add(&change.session);
        }
        // The hero of the period: the one played longest over its changes (the first by name of two alike).
        if !later.is_empty() {
            let mut longest: Option<(String, i64)> = None;
            for (hero, seconds) in time_over(&picked) {
                if longest.as_ref().is_none_or(|(_, most)| *most < seconds) {
                    longest = Some((hero, seconds));
                }
            }
            total.hero = longest.map(|(hero, _)| hero);
        }
        Some(total)
    }

    /// The changes a period's records add up: days and weeks run from 4 am, and a change of several sessions
    /// counts in none (but a season's). All time has none: it is the profile's own.
    pub fn changes_in(
        &self,
        period: CareerPeriod,
        now: Millis,
        calendar: &Calendar,
    ) -> Vec<&ProfileChange> {
        let alone = |change: &&ProfileChange| !self.lumped(change, calendar);
        let changes = self.changes.iter();
        match period {
            CareerPeriod::Last => self.changes.last().into_iter().filter(alone).collect(),
            CareerPeriod::Today => {
                let tonight = Self::night(now, calendar);
                let today = changes.filter(|change| Self::night(change.at, calendar) == tonight);
                today.filter(alone).collect()
            }
            CareerPeriod::Week => {
                let Some(week) = Self::week(now, calendar) else {
                    return Vec::new();
                };
                let inside = changes.filter(|change| week.contains(change.at));
                inside.filter(alone).collect()
            }
            CareerPeriod::Season if self.season.is_some() => changes
                .filter(|change| change.season == self.season)
                .collect(),
            CareerPeriod::Season | CareerPeriod::All => Vec::new(),
        }
    }

    /// Seconds each hero was played over a period's changes (This week's hero, Tonight's pick).
    pub fn hero_time(
        &self,
        period: CareerPeriod,
        now: Millis,
        calendar: &Calendar,
    ) -> BTreeMap<String, i64> {
        time_over(&self.changes_in(period, now, calendar))
    }

    /// The week a moment is in, from the first day of the week the calendar uses at 4 am (a game at 1 am on the
    /// last night is the old week's), for the records and the hours alike. None only for a date no calendar has.
    pub fn week(time: Millis, calendar: &Calendar) -> Option<Week> {
        let day = Self::night(time, calendar);
        let into = calendar.first_weekday.until(day.weekday());
        let first = day.checked_sub(Span::new().days(into)).ok()?;
        let next = first.checked_add(Span::new().days(7)).ok()?;
        // Four hours after each midnight, whatever the clocks did in between.
        let dawn = |day: Date| {
            let midnight = day.to_zoned_datetime(calendar.zone.clone()).ok()?;
            Some(millis(&midnight) + Self::NIGHT_ENDS)
        };
        Some(Week {
            start: dawn(first)?,
            end: dawn(next)?,
        })
    }

    /// The night a moment belongs to (a game at 1 am is the evening before), by date, so a clock change can't skip
    /// one.
    pub fn night(time: Millis, calendar: &Calendar) -> Date {
        calendar.at(time.saturating_sub(Self::NIGHT_ENDS)).date()
    }

    /// A change that covers more than one night of this computer's play: several sessions told together.
    pub fn lumped(&self, change: &ProfileChange, calendar: &Calendar) -> bool {
        let Some(since) = change.since else {
            return false;
        };
        let covered = |run: &&PlayedRun| run.end > since && run.start <= change.at;
        let mut nights = self.runs.iter().filter(covered);
        let Some(first) = nights.next().map(|run| Self::night(run.start, calendar)) else {
            return false;
        };
        nights.any(|run| Self::night(run.start, calendar) != first)
    }

    /// The nights with a game (sessions the profile told count too), and tonight: the night a game going on opened
    /// (`since`).
    fn nights(
        &self,
        now: Millis,
        playing: bool,
        since: Option<Millis>,
        calendar: &Calendar,
    ) -> (HashSet<Date>, Date) {
        let runs = self.runs.iter().map(|run| run.start);
        let told = self.changes.iter().map(|change| change.at);
        let played = runs.chain(told).map(|time| Self::night(time, calendar));
        let mut nights: HashSet<Date> = played.collect();
        let tonight = Self::night(since.filter(|_| playing).unwrap_or(now), calendar);
        if playing {
            nights.insert(tonight);
        }
        (nights, tonight)
    }

    /// Nights in a row with a game, tonight's included; sessions the profile told count too. A game going on
    /// counts from the night it opened (`since`).
    // Swift: steps back from each night's noon, so no clock change lands between two; a date has none to land on.
    pub fn nights_in_a_row(
        &self,
        now: Millis,
        playing: bool,
        since: Option<Millis>,
        calendar: &Calendar,
    ) -> i64 {
        let (nights, tonight) = self.nights(now, playing, since, calendar);
        let (mut count, mut day) = (0, Some(tonight));
        while let Some(night) = day.filter(|night| nights.contains(night)) {
            count += 1;
            day = night.yesterday().ok();
        }
        count
    }

    /// How many of the last `nights` nights, tonight's included, had a game (the same sources as
    /// nights_in_a_row).
    pub fn nights_played(
        &self,
        nights: i64,
        now: Millis,
        playing: bool,
        since: Option<Millis>,
        calendar: &Calendar,
    ) -> i64 {
        let (played, tonight) = self.nights(now, playing, since, calendar);
        let (mut count, mut day) = (0, Some(tonight));
        for _ in 0..nights {
            let Some(night) = day else {
                break;
            };
            count += i64::from(played.contains(&night));
            day = night.yesterday().ok();
        }
        count
    }

    /// Matches in the runs just before `start` the same night, each under ten minutes after the last (a crash, a
    /// relaunch).
    pub fn joined(&self, start: Millis, calendar: &Calendar) -> i64 {
        let tonight = Self::night(start, calendar);
        let (mut total, mut next) = (0i64, start);
        for run in self.runs.iter().rev().filter(|run| before(run, start)) {
            if next - run.end >= 600 * SECOND || Self::night(run.start, calendar) != tonight {
                break;
            }
            total = total.saturating_add(run.matches.unwrap_or(0));
            next = run.start;
        }
        total
    }

    /// The runs before `start` the same night (from 4 am): their matches, and when the first began. Earlier
    /// sessions count too, not only a crash's relaunch: "3 matches today" is the whole day's.
    pub fn earlier_tonight(&self, start: Millis, calendar: &Calendar) -> Earlier {
        let tonight = Self::night(start, calendar);
        let same = |run: &PlayedRun| Self::night(run.start, calendar) == tonight;
        let (mut matches, mut first) = (0i64, None::<Millis>);
        let runs = self.runs.iter().filter(|run| before(run, start));
        for run in runs.filter(|run| same(run)) {
            add(&mut matches, run.matches.unwrap_or(0));
            first = Some(first.map_or(run.start, |first| first.min(run.start)));
        }
        Earlier { matches, first }
    }

    /// Time played this week (from 4 am on the first day of the week the calendar uses), the run going on
    /// (`current`, when it opened) included.
    pub fn played_this_week(
        &self,
        now: Millis,
        current: Option<Millis>,
        sleeping: Millis,
        calendar: &Calendar,
    ) -> Millis {
        let Some(week) = Self::week(now, calendar) else {
            return 0;
        };
        // A run kept when the program quit during this game is part of `current`'s time already. The computer
        // asleep isn't play.
        let other =
            |run: &&PlayedRun| current.is_none_or(|start| (run.start - start).abs() >= SECOND);
        let mut total = 0i64;
        for run in self.runs.iter().filter(other) {
            let inside = run.end.min(week.end) - run.start.max(week.start);
            let slept = run.slept.filter(|_| run.start >= week.start).unwrap_or(0);
            add(&mut total, inside.saturating_sub(slept).max(0));
        }
        if let Some(start) = current {
            let inside = now - start.max(week.start);
            add(&mut total, inside.saturating_sub(sleeping).max(0));
        }
        total
    }

    /// The time since the last game before `start`, when it's three days or more (a session the profile told
    /// counts too).
    pub fn away(&self, start: Millis) -> Option<Millis> {
        let runs = self.runs.iter().map(|run| run.end);
        let told = self.changes.iter().map(|change| change.at);
        let last = runs.chain(told).filter(|time| *time <= start).max()?;
        Some(start - last).filter(|gap| *gap >= Self::AWAY)
    }

    /// The latest change while it's news: no game opened since on an earlier night than `start`'s (it lasts the
    /// night, through a crash or relaunch).
    pub fn news(&self, start: Millis, calendar: &Calendar) -> Option<&ProfileChange> {
        let change = self.changes.last()?;
        if self.lumped(change, calendar) {
            return None;
        }
        let tonight = Self::night(start, calendar);
        let since = |run: &PlayedRun| run.start > change.at && run.start < start;
        let old = |run: &PlayedRun| since(run) && Self::night(run.start, calendar) != tonight;
        (!self.runs.iter().any(old)).then_some(change)
    }

    /// A new season, while it is news: the season before it was seen, and no game has opened since.
    pub fn new_season(&self, start: Millis) -> Option<i64> {
        let seen = self.season_seen.filter(|_| self.season_follows)?;
        let played = |run: &PlayedRun| run.end > seen && run.start < start;
        self.season.filter(|_| !self.runs.iter().any(played))
    }

    /// Matches were played since a look that's old: the rank may be wrong.
    pub fn rank_stale(&self, now: Millis) -> bool {
        let Some(looked) = self.looked.filter(|looked| now - looked > Self::STALE) else {
            return false;
        };
        let played = |run: &PlayedRun| run.end > looked && run.matches.unwrap_or(1) > 0;
        self.runs.iter().any(played)
    }

    /// When a season began (Swift: seasonStarts[season]). A season not listed is told by the profile alone.
    pub fn season_start(season: i64) -> Option<Millis> {
        let listed = SEASON_STARTS.iter().find(|(number, _)| *number == season);
        listed.and_then(|(_, day)| iso8601::read(day))
    }

    /// This season's first rank and best rank in a role, for the season's climb and peak.
    pub fn first(&self, role: Role) -> Option<&CareerRank> {
        self.season_first.iter().find(|rank| rank.role == role)
    }

    pub fn peak(&self, role: Role) -> Option<&CareerRank> {
        self.season_peak.iter().find(|rank| rank.role == role)
    }

    /// Export: each run and profile change, oldest first, as CSV (UTF-8 with its mark for Numbers and Excel), in
    /// the calendar's time.
    pub fn csv(&self, heroes: &Heroes, calendar: &Calendar) -> String {
        self.csv_on(heroes, calendar, true)
    }

    /// The export on this kind of computer: a run is "Played on this Mac" on a Mac.
    // Swift: a Mac always. Elsewhere a run is "Played on this computer".
    pub fn csv_on(&self, heroes: &Heroes, calendar: &Calendar, mac: bool) -> String {
        let time = |at: Millis| calendar.at(at).strftime("%Y-%m-%d %H:%M").to_string();
        let played = if mac {
            text("Played on this Mac", &[])
        } else {
            text("Played on this computer", &[])
        };
        let run = |run: &PlayedRun| (run.end, run_row(run, &played, &time));
        let runs = self.runs.iter().map(run);
        let told = |change: &ProfileChange| (change.at, change_row(change, heroes, &time));
        let mut rows: Vec<(Millis, Row)> = runs.chain(self.changes.iter().map(told)).collect();
        rows.sort_by_key(|(at, _)| *at);
        let head = HEAD.map(|word| text(word, &[]));
        let mut csv = String::from("\u{FEFF}");
        for fields in std::iter::once(&head).chain(rows.iter().map(|(_, fields)| fields)) {
            let line: Vec<String> = fields.iter().map(|field| quoted(field)).collect();
            csv.push_str(&line.join(","));
            csv.push_str("\r\n");
        }
        csv
    }
}

/// The export's columns, and one line of it.
const HEAD: [&str; 9] = [
    "Started",
    "Ended",
    "What",
    "Matches",
    "Competitive",
    "Quick Play",
    "Hero",
    "Rank",
    "Divisions",
];
type Row = [String; 9];

fn run_row(run: &PlayedRun, played: &str, time: &impl Fn(Millis) -> String) -> Row {
    let matches = run.matches.map(|matches| matches.to_string());
    let mut row = Row::default();
    row[0] = time(run.start);
    row[1] = time(run.end);
    row[2] = played.to_string();
    row[3] = matches.unwrap_or_default();
    row
}

fn change_row(change: &ProfileChange, heroes: &Heroes, time: &impl Fn(Millis) -> String) -> Row {
    let session = &change.session;
    let tally = |games: Tally| {
        let (won, lost) = (games.won.to_string(), games.lost.to_string());
        (games.played > 0).then(|| text("{0}–{1}", &[&won, &lost]))
    };
    let name = |key: &String| as_text(heroes.get(key).map_or(key, |hero| &hero.name));
    let rank = session.rank.as_ref().map(CareerRank::label);
    let steps = change.steps().map(|steps| match steps {
        1.. => format!("+{steps}"),
        _ => steps.to_string(),
    });
    [
        String::new(),
        time(change.at),
        text("Profile change", &[]),
        session.played().to_string(),
        tally(session.competitive).unwrap_or_default(),
        tally(session.quickplay).unwrap_or_default(),
        session.hero.as_ref().map(name).unwrap_or_default(),
        rank.unwrap_or_default(),
        steps.unwrap_or_default(),
    ]
}

/// What the keeping counts back from: a date past tomorrow (the computer's clock was wrong) never clears the rest.
fn newest(time: Millis, now: Millis) -> Millis {
    time.min(now.saturating_add(DAY))
}

/// A run that began before `start`, and isn't the one that began then (within a second).
fn before(run: &PlayedRun, start: Millis) -> bool {
    run.start < start && (run.start - start).abs() >= SECOND
}

/// Seconds each hero was played over these changes.
fn time_over(changes: &[&ProfileChange]) -> BTreeMap<String, i64> {
    let mut total = BTreeMap::new();
    for (hero, seconds) in changes.iter().flat_map(|change| &change.heroes) {
        add(total.entry(hero.clone()).or_insert(0), *seconds);
    }
    total
}

/// A hero's name comes from OverFast: one that starts as a formula would (=, +, -, @) stays text in a spreadsheet.
// Swift: compares whole characters, so a mark joined to the sign hides it there (and a comma, below); not here.
fn as_text(name: &str) -> String {
    if name.starts_with(['=', '+', '-', '@']) {
        format!("'{name}")
    } else {
        name.to_string()
    }
}

/// A field with a comma, a quote or a line break is quoted, its quotes doubled.
fn quoted(field: &str) -> String {
    // Swift: Character.isNewline.
    let breaks = [
        '\n', '\r', '\u{0B}', '\u{0C}', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    if field.contains([',', '"']) || field.contains(breaks) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

// Swift: the extensions CareerHistory.swift makes on the profile's types.

impl std::ops::Add for Tally {
    type Output = Tally;
    fn add(self, other: Tally) -> Tally {
        Tally::new(
            self.played.saturating_add(other.played),
            self.won.saturating_add(other.won),
            self.lost.saturating_add(other.lost),
        )
    }
}

impl LastSession {
    /// Another change added to these. Other modes count only when every change told them; best, rank and hero are
    /// the latest's.
    pub fn add(&mut self, later: &LastSession) {
        self.competitive = self.competitive + later.competitive;
        self.quickplay = self.quickplay + later.quickplay;
        self.other = self
            .other
            .and_then(|count| later.other.map(|more| count.saturating_add(more)));
        add(&mut self.eliminations, later.eliminations);
        add(&mut self.deaths, later.deaths);
        add(&mut self.damage, later.damage);
        add(&mut self.healing, later.healing);
        if later.best.is_some() {
            self.best = later.best.clone();
        }
        if later.hero.is_some() {
            self.hero = later.hero.clone();
        }
        self.role = later.role.or(self.role);
        if later.rank.is_some() {
            self.rank = later.rank.clone();
            self.promoted = later.promoted;
        }
    }
}

impl CareerRank {
    /// Divisions between two ranks (Gold 1 to Platinum 5 is one, Gold 3 to Gold 1 is two); positive is up.
    pub fn steps_from(&self, old: &CareerRank) -> i64 {
        self.place().saturating_sub(old.place())
    }

    /// The divisions each role moved between two looks' ranks, for the roles ranked in both that moved.
    pub fn moves(before: &[CareerRank], after: &[CareerRank]) -> BTreeMap<String, i64> {
        let moved = after.iter().filter_map(|new| {
            let old = before.iter().find(|old| old.role == new.role)?;
            let steps = new.steps_from(old);
            (steps != 0).then(|| (new.role.raw().to_string(), steps))
        });
        moved.collect()
    }

    /// The rank's place on the ladder, a division's lowest tier first.
    fn place(&self) -> i64 {
        let known = Self::DIVISIONS
            .iter()
            .position(|name| *name == self.division);
        let division = known.map_or(-1, |index| index as i64);
        (division * 5).saturating_add(5i64.saturating_sub(self.tier))
    }

    /// A rank kept as text ("gold 3"), as a place on the ladder; none for a division this version doesn't know.
    pub fn place_of(kept: &str) -> Option<i64> {
        let mut parts = kept.split(' ').filter(|part| !part.is_empty());
        let (division, tier) = (parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        let index = Self::DIVISIONS.iter().position(|name| *name == division)?;
        let tier = tier
            .parse::<i64>()
            .ok()
            .filter(|tier| (1..=5).contains(tier))?;
        Some(index as i64 * 5 + (5 - tier))
    }

    /// The rank as `ranked` keeps it.
    pub fn kept(&self) -> String {
        format!("{} {}", self.division, self.tier)
    }
}

#[cfg(test)]
mod tests;
