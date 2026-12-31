//! What each part of the card can say, from the profile, the history and the log (Swift: DiscordCardCatalog.swift).
//! A piece with nothing true to say gives none and takes no turn. The words are the app's own: nothing typed goes on
//! the card.
//!
//! Swift: CardInputs there holds its data and works everything out from it, again each time it's asked. Here
//! `CardInputs` is the data alone, borrowed, and `Known` works out the same answers from it, each one once: a card
//! is made about once a second, and its parts ask the same things many times.
//! Swift: its numbers trap when they overflow; here they stop at the largest (a kept file can say anything).

use super::assets;
use super::template::{
    BestLine, BlankKind, CardMoment, CardPicture, CardPiece, CareerPeriod, HeroLine, LineOne,
    LinePhrase, MoreLine, PhraseBlank, PhraseWords, RankChoice, RankLine, RecordMode, SecondButton,
    TitleLine, TonightLine,
};
use crate::card::{PlayedWith, PresenceTexts};
use crate::career::history::{CareerHistory, Earlier, ProfileChange};
use crate::career::model::{
    grouped, CareerBest, CareerCard, CareerHero, CareerRank, LastSession, ModeStats, Role, Tally,
    COMPETITIVE, QUICKPLAY,
};
use crate::time::Calendar;
use crate::tracker::{GroupVoice, PresenceState};
use crate::words::text;
use crate::Millis;
use jiff::civil::Weekday;
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use unicode_segmentation::UnicodeSegmentation;

/// Seconds, as the profile counts a hero's time.
const HOUR: i64 = 3_600;
const DAY: Millis = 86_400_000;

/// What a card is made from, at one moment. All of it is borrowed: nothing is copied to make a card.
#[derive(Clone, Copy, Debug)]
pub struct CardInputs<'a> {
    pub place: PresenceState,
    pub voice: Option<&'a GroupVoice>,
    /// Whether the match is a competitive one, when a source can tell (none can yet: PresenceFacts).
    pub competitive: Option<bool>,
    /// The profile; none without a BattleTag, while it's private or not found, or before the first look.
    pub profile: Option<&'a CareerCard>,
    pub history: &'a CareerHistory,
    /// The BattleTag's name, for line 1 while the profile has none.
    pub tag_name: Option<&'a str>,
    pub launched: Millis,
    /// The matches the log saw tonight in this run, the one going on included.
    pub matches: i64,
    /// How long this run spent with the computer asleep.
    pub slept: Millis,
    pub now: Millis,
    pub texts: &'a PresenceTexts,
    pub calendar: &'a Calendar,
    /// This computer is a Mac.
    // Swift: always one there. Off a Mac the Mac badge shows nothing and takes no turn, and the first button
    // doesn't say "for Mac".
    pub mac: bool,
    /// The launcher the game is played with, for the card's first button; none when there is none to name.
    // Swift: always Recall there. With none, the card has no first button.
    pub played_with: Option<PlayedWith<'a>>,
}

impl<'a> CardInputs<'a> {
    /// The inputs with nothing known yet: no place, no profile, no match.
    pub fn new(
        history: &'a CareerHistory,
        texts: &'a PresenceTexts,
        calendar: &'a Calendar,
        launched: Millis,
        now: Millis,
        mac: bool,
    ) -> Self {
        Self {
            place: PresenceState::Unknown,
            voice: None,
            competitive: None,
            profile: None,
            history,
            tag_name: None,
            launched,
            matches: 0,
            slept: 0,
            now,
            texts,
            calendar,
            mac,
            played_with: None,
        }
    }
}

/// A picture for the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardImage {
    pub url: String,
    pub hover: Option<String>,
    /// The hero it shows, for the hero's page.
    pub hero: Option<String>,
}

/// A hero with ten games or more, and its win rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeroRate<'a> {
    pub hero: &'a str,
    pub rate: f64,
    pub games: Tally,
}

/// An earned line: how far along (1 is earned), what earned it or what it still takes.
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub done: f64,
    pub earned: Option<String>,
    pub needed: Option<String>,
}

/// Each hero's time, by name and by time played.
#[derive(Debug)]
struct Played<'a> {
    time: Vec<(&'a str, i64)>,
    top: Vec<&'a str>,
    total: i64,
}

/// What the inputs tell, each answer worked out once and kept while one card is made (Swift: CardInputs's own
/// properties). Made for one moment: a new one for each card.
#[derive(Debug)]
pub struct Known<'a> {
    inputs: CardInputs<'a>,
    stale: OnceCell<bool>,
    next_season: OnceCell<Option<Millis>>,
    news: OnceCell<Option<&'a ProfileChange>>,
    moves: OnceCell<Option<BTreeMap<String, i64>>>,
    last: OnceCell<Option<&'a LastSession>>,
    played: OnceCell<Played<'a>>,
    shares: OnceCell<[f64; 4]>,
    earlier: OnceCell<Earlier>,
    highlight: OnceCell<Option<(CardPiece, String)>>,
}

impl<'a> std::ops::Deref for Known<'a> {
    type Target = CardInputs<'a>;
    fn deref(&self) -> &CardInputs<'a> {
        &self.inputs
    }
}

impl<'a> From<CardInputs<'a>> for Known<'a> {
    fn from(inputs: CardInputs<'a>) -> Self {
        Self::new(inputs)
    }
}

impl<'a> Known<'a> {
    pub fn new(inputs: CardInputs<'a>) -> Self {
        Self {
            inputs,
            stale: OnceCell::new(),
            next_season: OnceCell::new(),
            news: OnceCell::new(),
            moves: OnceCell::new(),
            last: OnceCell::new(),
            played: OnceCell::new(),
            shares: OnceCell::new(),
            earlier: OnceCell::new(),
            highlight: OnceCell::new(),
        }
    }

    pub fn in_match(&self) -> bool {
        matches!(self.place, PresenceState::Match { .. })
    }

    pub fn menus(&self) -> bool {
        self.place == PresenceState::Menu
    }

    /// The log can't tell menus from a match (voice chat off, a group's voice).
    pub fn unsure(&self) -> bool {
        self.place == PresenceState::Unknown
    }

    pub fn name(&self) -> Option<&'a str> {
        let identity = self.profile.and_then(|profile| profile.identity.as_ref());
        identity
            .map(|identity| identity.name.as_str())
            .or(self.tag_name)
    }

    /// The latest change while it is news (until a game opens after the one it came from).
    pub fn news(&self) -> Option<&'a ProfileChange> {
        *self.news.get_or_init(|| {
            self.profile?;
            self.history.news(self.launched, self.calendar)
        })
    }

    /// Each role's move in the news, as the change kept them.
    fn moves(&self) -> Option<&BTreeMap<String, i64>> {
        let moves = self.moves.get_or_init(|| self.news()?.moves());
        moves.as_ref()
    }

    fn rank_stale(&self) -> bool {
        *self.stale.get_or_init(|| self.history.rank_stale(self.now))
    }

    /// The ranks the card may show: none once the last look is too old for the matches played since, or once the
    /// next season began and the profile still has the last one's.
    pub fn ranks(&self) -> &'a [CareerRank] {
        match self.profile {
            Some(profile) if !self.rank_stale() && !self.season_turned() => &profile.ranks,
            _ => &[],
        }
    }

    /// The season the profile (or else the history) is in.
    pub fn season(&self) -> Option<i64> {
        let told = self.profile.and_then(|profile| profile.season);
        told.or(self.history.season)
    }

    /// When the season after this one begins, by the dates the app ships with.
    fn next_season(&self) -> Option<Millis> {
        *self.next_season.get_or_init(|| {
            let next = self.season()?.checked_add(1)?;
            CareerHistory::season_start(next)
        })
    }

    /// The next season began and the profile hasn't caught up: its ranks and Competitive totals are last
    /// season's.
    pub fn season_turned(&self) -> bool {
        self.next_season().is_some_and(|start| self.now >= start)
    }

    /// When this season ends (the next one's start), while that's ahead.
    pub fn season_ends(&self) -> Option<Millis> {
        self.next_season().filter(|start| *start > self.now)
    }

    /// The profile's Competitive is all 6v6 (its only rank is 6v6's): its records say so, as the rank does. With
    /// 5v5 ranks too it is one record of both, "Comp".
    pub fn sixes(&self) -> bool {
        let ranks = self.profile.map_or(&[][..], |profile| &profile.ranks);
        !ranks.is_empty() && ranks.iter().all(|rank| rank.role == Role::Open)
    }

    /// A Competitive record's words: "Comp 12–9", or "6v6 12–9".
    pub fn comp(&self, games: Tally) -> String {
        if self.sixes() {
            games.sixes()
        } else {
            games.comp()
        }
    }

    /// The last session, gone with the ranks: matches played since the last look make it old news.
    pub fn last(&self) -> Option<&'a LastSession> {
        *self.last.get_or_init(|| {
            let (history, calendar) = (self.history, self.calendar);
            let latest = history.changes.last();
            let lumped = latest.is_some_and(|change| history.lumped(change, calendar));
            if self.rank_stale() || lumped {
                return None;
            }
            self.profile?.last.as_ref()
        })
    }

    /// The last session's hero, gone with it.
    pub fn last_hero(&self) -> Option<&'a CareerHero> {
        self.last()?;
        self.profile?.hero.as_ref()
    }

    pub fn rank(&self, choice: RankChoice) -> Option<&'a CareerRank> {
        let ranks = self.ranks();
        match choice {
            RankChoice::Role(role) => ranks.iter().find(|rank| rank.role == role),
            RankChoice::Highest => highest(ranks),
            // Swift: makes a profile of these ranks and this session and asks it. With ranks to show they are the
            // profile's own, and so is a session that shows; with the session gone, the profile's choice is the
            // highest.
            RankChoice::LastPlayed if ranks.is_empty() => None,
            RankChoice::LastPlayed => match self.last() {
                Some(_) => self.profile?.rank(),
                None => highest(ranks),
            },
        }
    }

    /// Every rank, in the roles' order, with how the last session moved it ("Tank ↑ Emerald 1").
    pub fn all_ranks(&self) -> Vec<(&'a CareerRank, String)> {
        let mut ranks: Vec<&CareerRank> = self.ranks().iter().collect();
        ranks.sort_by_key(|rank| rank.role);
        let told = ranks.into_iter().map(|rank| (rank, self.rank_text(rank)));
        told.collect()
    }

    /// ↑ up a division, ↟ two or more, ↓ and ↡ down: what the last session did to this role, while it's news. No
    /// mark when it didn't move, has no earlier rank, or the news is old.
    pub fn arrow(&self, rank: &CareerRank) -> Option<&'static str> {
        let change = self.news()?;
        let steps = match self.moves() {
            Some(moves) => moves.get(rank.role.raw()).copied().unwrap_or(0),
            None => {
                let moved = change.session.rank.as_ref()?;
                if moved.role != rank.role {
                    return None;
                }
                let by_promotion = if change.session.promoted { 1 } else { -1 };
                change.steps().unwrap_or(by_promotion)
            }
        };
        match steps {
            2.. => Some("↟"),
            1 => Some("↑"),
            -1 => Some("↓"),
            ..=-2 => Some("↡"),
            _ => None,
        }
    }

    pub fn rank_text(&self, rank: &CareerRank) -> String {
        // One phrase per role, so it never shares a key with the same words elsewhere.
        // No mark: the role's own word and the rank ("Tank Emerald 1").
        let name = rank.name();
        let Some(arrow) = self.arrow(rank) else {
            return text("{0} {1}", &[rank.role.label(), &name]);
        };
        let words = match rank.role {
            Role::Tank => "Tank {0} {1}",
            Role::Damage => "Damage {0} {1}",
            Role::Support => "Support {0} {1}",
            Role::Open => "6v6 {0} {1}",
        };
        text(words, &[arrow, &name])
    }

    fn played(&self) -> &Played<'a> {
        self.played.get_or_init(|| {
            let hours = self.profile.and(self.history.hours.as_ref());
            let counted = hours.filter(|hours| !hours.heroes.is_empty());
            let time: Vec<(&str, i64)> = match counted {
                Some(hours) => pairs(&hours.heroes).collect(),
                None => {
                    let each = self.modes().flat_map(|mode| pairs(&mode.heroes));
                    let mut all: Vec<(&str, i64)> = each.collect();
                    all.sort_by_key(|(hero, _)| *hero);
                    all.dedup_by(|later, kept| {
                        let same = later.0 == kept.0;
                        if same {
                            kept.1 = kept.1.saturating_add(later.1);
                        }
                        same
                    });
                    all
                }
            };
            let total = sum(time.iter().map(|(_, seconds)| *seconds));
            let mut by_time = time.clone();
            by_time.sort_by(|one, other| other.1.cmp(&one.1).then(one.0.cmp(other.0)));
            let top = by_time.into_iter().map(|(hero, _)| hero).collect();
            Played { time, top, total }
        })
    }

    /// Each hero's time, all modes, all time, in the order of their names: the app's own count (HeroHours), or the
    /// profile's totals before it has one.
    // Swift: a dictionary (heroTime); `time_on` looks one hero up.
    pub fn hero_time(&self) -> &[(&'a str, i64)] {
        &self.played().time
    }

    pub fn time_on(&self, hero: &str) -> Option<i64> {
        let time = self.hero_time();
        let found = time.binary_search_by(|(key, _)| (*key).cmp(hero));
        found.ok().map(|at| time[at].1)
    }

    /// Every hero's time together.
    fn total_time(&self) -> i64 {
        self.played().total
    }

    /// The profile's totals, Competitive and Quick Play.
    pub fn modes(&self) -> impl Iterator<Item = &'a ModeStats> {
        let totals = self.profile.map(|profile| profile.totals.values());
        totals.into_iter().flatten()
    }

    /// The heroes by time played, most first (by name when two are alike).
    pub fn top_heroes(&self) -> &[&'a str] {
        &self.played().top
    }

    pub fn hero_name(&self, key: &str) -> Cow<'a, str> {
        let listed = self.profile.and_then(|profile| profile.heroes.get(key));
        match listed {
            Some(hero) => Cow::Borrowed(hero.name.as_str()),
            None => Cow::Owned(CareerHero::name(key)),
        }
    }

    /// Daytime (four in the morning to five in the afternoon): "today", else "tonight".
    pub fn daytime(&self) -> bool {
        self.is_daytime(self.now)
    }

    pub fn is_daytime(&self, time: Millis) -> bool {
        (4..17).contains(&self.calendar.at(time).hour())
    }

    fn earlier(&self) -> Earlier {
        let earlier = || self.history.earlier_tonight(self.launched, self.calendar);
        *self.earlier.get_or_init(earlier)
    }

    /// Tonight's play began in the daytime (an afternoon session, or the game opened then): its matches are
    /// "today's".
    pub fn play_daytime(&self) -> bool {
        self.daytime() || self.is_daytime(self.earlier().first.unwrap_or(self.launched))
    }

    /// When something was, as friends read it: earlier today or tonight, last night, or a weekday; none after a
    /// week.
    pub fn when(&self, time: Millis) -> Option<String> {
        let that = CareerHistory::night(time, self.calendar);
        let tonight = CareerHistory::night(self.now, self.calendar);
        match (tonight - that).get_days() {
            // By when it was: an afternoon session read in the evening is "today", not "tonight".
            0 if self.is_daytime(time) => Some(text("Earlier today", &[])),
            0 => Some(text("Earlier tonight", &[])),
            1 => Some(text("Last night", &[])),
            // Swift: writes the weekday in the computer's own zone, which is the calendar's there.
            2..=6 => Some(weekday(that.weekday()).to_string()),
            _ => None,
        }
    }

    /// The last session's words ("Last night · Comp 3–1"); none after a week. A profile older than the history
    /// says "Last ·".
    pub fn last_session(&self, body: &str) -> Option<String> {
        let Some(latest) = self.history.changes.last() else {
            return Some(text("Last · {0}", &[body]));
        };
        let when = self.when(latest.at)?;
        Some(text("{0} · {1}", &[&when, body]))
    }

    /// Matches tonight: this run's and every run before it the same night (from 4 am).
    pub fn tonight(&self) -> i64 {
        self.matches.saturating_add(self.earlier().matches)
    }

    fn ranked(&self) -> bool {
        self.profile
            .is_some_and(|profile| !profile.ranks.is_empty())
    }

    /// The profile's Competitive totals are this season's: it has a rank now, and the season isn't one the app has
    /// known for over ten weeks (seasons are shorter: the player stopped, and the totals are an older season's).
    pub fn comp_this_season(&self) -> bool {
        self.ranked() && !self.season_over() && !self.season_turned()
    }

    /// Ranks to show, but they're last season's: the new season's aren't placed yet.
    pub fn new_season_unplaced(&self) -> bool {
        self.season_turned() && self.ranked() && !self.rank_stale()
    }

    /// The day the app first saw this season ("Nov 3"), for a climb and peak in a season it didn't see begin.
    pub fn seen_since(&self) -> Option<String> {
        let seen = self.calendar.at(self.history.season_seen?);
        let month = MONTHS.get(usize::try_from(seen.month() - 1).ok()?)?;
        Some(format!("{month} {}", seen.day()))
    }

    pub fn season_over(&self) -> bool {
        let seen = self.history.season_seen;
        seen.is_some_and(|seen| self.now.saturating_sub(seen) > 70 * DAY)
    }

    /// The hours are the app's own count (HeroHours), not the profile's totals.
    pub fn hours_counted(&self) -> bool {
        let hours = self.profile.and(self.history.hours.as_ref());
        hours.is_some_and(|hours| !hours.heroes.is_empty())
    }

    /// A hero's games over both modes, for its win rate.
    pub fn hero_games(&self, hero: &str) -> Tally {
        let games = self.modes().filter_map(|mode| mode.hero_games.as_ref());
        let played = games.filter_map(|games| games.get(hero));
        played.fold(Tally::default(), |total, games| total + *games)
    }

    /// The heroes with ten games or more (Competitive and Quick Play together), and their win rates, best first.
    pub fn hero_rates(&self) -> Vec<HeroRate<'a>> {
        let games = self.modes().filter_map(|mode| mode.hero_games.as_ref());
        let all: BTreeSet<&str> = games
            .flat_map(|games| games.keys().map(String::as_str))
            .collect();
        let rated = all.into_iter().filter_map(|hero| {
            let games = self.hero_games(hero);
            let rate = games.won as f64 / games.played as f64;
            (games.played >= 10).then_some(HeroRate { hero, rate, games })
        });
        let mut rates: Vec<HeroRate> = rated.collect();
        rates.sort_by(|one, other| {
            let by_rate = other.rate.total_cmp(&one.rate);
            by_rate.then(one.hero.cmp(other.hero))
        });
        rates
    }

    /// The most-played hero over a period's changes, and its time (one minute at least).
    pub fn period_hero(&self, period: CareerPeriod) -> Option<(String, i64)> {
        self.profile?;
        let time = self.history.hero_time(period, self.now, self.calendar);
        let mut top: Option<(String, i64)> = None;
        for (hero, seconds) in time {
            if top.as_ref().is_none_or(|(_, most)| *most < seconds) {
                top = Some((hero, seconds));
            }
        }
        top.filter(|(_, seconds)| *seconds >= 60)
    }

    /// Each role's share of the time played, in the roles' order.
    fn shares(&self) -> &[f64; 4] {
        self.shares.get_or_init(|| {
            let mut seconds = [0i64; 4];
            let hours = self.profile.and(self.history.hours.as_ref());
            let counted = hours.and_then(|hours| hours.roles.as_ref());
            let total = match counted.filter(|roles| !roles.is_empty()) {
                Some(roles) => {
                    for role in Role::ALL {
                        seconds[role as usize] = roles.get(role.raw()).copied().unwrap_or(0);
                    }
                    sum(roles.values().copied())
                }
                None => {
                    for (hero, time) in self.hero_time() {
                        let listed = self.profile.and_then(|profile| profile.heroes.get(*hero));
                        if let Some(role) = listed.and_then(|hero| hero.role) {
                            let role = &mut seconds[role as usize];
                            *role = role.saturating_add(*time);
                        }
                    }
                    self.total_time()
                }
            };
            if total > 0 {
                seconds.map(|role| role as f64 / total as f64)
            } else {
                [0.0; 4]
            }
        })
    }

    /// A role's share of the time played: the app's count by role, or the heroes' current roles.
    pub fn share(&self, role: Role) -> f64 {
        self.shares()[role as usize]
    }

    /// The role played most of these, and least (the first of two alike); none of none.
    fn most_played(&self, roles: &[Role]) -> Option<Role> {
        let mut most: Option<Role> = None;
        for role in roles {
            if most.is_none_or(|most| self.share(most) < self.share(*role)) {
                most = Some(*role);
            }
        }
        most
    }

    fn least_played(&self, roles: &[Role]) -> Option<Role> {
        let mut least: Option<Role> = None;
        for role in roles {
            if least.is_none_or(|least| self.share(*role) < self.share(least)) {
                least = Some(*role);
            }
        }
        least
    }

    /// Line 1's words before where the player is; none leaves just the place.
    pub fn line_one(&self, item: LineOne, rank: RankChoice) -> Option<Cow<'a, str>> {
        let name = self.name().map(Cow::Borrowed);
        match item {
            LineOne::Name | LineOne::Phrase => name,
            // The title goes first when line 1 would pass about 30 characters (Discord cuts it there, place and
            // all).
            LineOne::NameAndTitle => {
                let identity = self.profile.and_then(|profile| profile.identity.as_ref());
                let title = identity.and_then(|identity| identity.title.as_deref());
                let parts = [self.name(), title];
                let both = parts.into_iter().flatten().collect::<Vec<_>>().join(" ");
                let texts = self.texts;
                let place = characters(&texts.menu).max(characters(&texts.r#match));
                if characters(&both) + 3 + place > 30 {
                    name
                } else {
                    (!both.is_empty()).then_some(Cow::Owned(both))
                }
            }
            LineOne::Main => match self.top_heroes().first() {
                Some(top) => Some(text("{0} main", &[&self.hero_name(top)]).into()),
                None => name,
            },
            // The rank on line 1 in the menus only: in a match it would read as this match's.
            LineOne::Rank => {
                let shown = self.rank(rank).filter(|_| self.menus());
                shown.map(|rank| self.rank_text(rank).into()).or(name)
            }
            LineOne::PlaceOnly => None,
        }
    }

    /// What fills a phrase's blank; none when an Auto blank has nothing to fill it.
    fn filling(&self, phrase: &LinePhrase, rank: RankChoice) -> Option<Cow<'a, str>> {
        let roles = [Role::Tank, Role::Damage, Role::Support];
        Some(match (phrase.words.kind(), &phrase.blank) {
            (BlankKind::None, _) => Cow::Borrowed(""),
            (BlankKind::Hero, PhraseBlank::Hero(key)) => self.hero_name(key),
            (BlankKind::Hero, _) => self.hero_name(self.top_heroes().first()?),
            (BlankKind::Rank, PhraseBlank::Rank(division)) => {
                CareerRank::division_name(division).into()
            }
            // Auto: the next division above the rank, in the menus only (in a match it would read as this
            // match's).
            (BlankKind::Rank, _) => {
                let now = self.rank(rank).filter(|_| self.menus())?;
                let divisions = CareerRank::DIVISIONS;
                let at = divisions.iter().position(|name| *name == now.division)?;
                CareerRank::division_name(divisions.get(at + 1)?).into()
            }
            (BlankKind::Role, PhraseBlank::Role(role)) => role.label().into(),
            (BlankKind::Role, _) => {
                let played: Vec<Role> = roles
                    .into_iter()
                    .filter(|role| self.share(*role) > 0.0)
                    .collect();
                // Off-role is the least played of the roles played, never the main (nor the only one).
                let role = if phrase.words == PhraseWords::OffRole {
                    self.least_played(&played).filter(|_| played.len() > 1)
                } else {
                    self.most_played(&played)
                };
                role?.label().into()
            }
        })
    }

    /// A phrase's words, its blank filled; none when an Auto blank has nothing to fill it (no profile, no rank
    /// above).
    pub fn phrase(&self, phrase: &LinePhrase, rank: RankChoice) -> Option<String> {
        use PhraseWords::*;
        let filled = self.filling(phrase, rank)?;
        let words = match phrase.words {
            RoadTo => "Road to {0}",
            GrindingTo => "Grinding to {0}",
            // Practicing is Learning now (merged): an older card's says Learning.
            Learning | Practicing => "Learning {0}",
            Maining => "Maining {0}",
            RolePlayer => "{0} player",
            ClimbingIn => "Climbing in {0}",
            OffRole => "Off-role {0}",
            Flexing => "Flexing",
            ChillNight => "Chill night",
            Tryhard => "Tryhard mode",
            WarmingUp => "Warming up",
            // Retired: an older card's shows the name in their place.
            OneMore | LastGame => return None,
            WithFriends => "With friends",
            SoloQueue => "Solo queue",
            HealBot => "Heal bot",
            PocketMercy => "Pocket Mercy",
            EloHell => "Elo hell resident",
            Hardstuck => "Hardstuck",
            Feeder => "Feeder",
            Enjoyer => "{0} enjoyer",
            Apologist => "{0} apologist",
            OrNothing => "{0} or nothing",
            FearMy => "Fear my {0}",
            BannedFrom => "Banned from {0}",
        };
        Some(text(words, &[&filled]))
    }

    /// The button after the app's own, when there is somewhere for it to go: its label and its address.
    pub fn button(
        &self,
        button: SecondButton,
        picture: Option<&CardImage>,
    ) -> Option<(String, String)> {
        match button {
            SecondButton::CareerProfile => {
                let page = self.profile?.page.as_ref()?;
                Some((text("Career Profile", &[]), page.clone()))
            }
            SecondButton::HeroPage => {
                let shown = picture.and_then(|picture| picture.hero.as_deref());
                let hero = shown.or(self.top_heroes().first().copied())?;
                let page = format!("https://overwatch.blizzard.com/en-us/heroes/{hero}/");
                Some((self.hero_name(hero).into_owned(), page))
            }
            SecondButton::PatchNotes => Some((
                text("Patch notes", &[]),
                "https://overwatch.blizzard.com/en-us/news/patch-notes/".to_string(),
            )),
        }
    }
}

/// "Jan" to "Dec", as en_US abbreviates them.
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn weekday(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "Monday",
        Weekday::Tuesday => "Tuesday",
        Weekday::Wednesday => "Wednesday",
        Weekday::Thursday => "Thursday",
        Weekday::Friday => "Friday",
        Weekday::Saturday => "Saturday",
        Weekday::Sunday => "Sunday",
    }
}

/// A text's length as Swift counts it: in whole characters.
pub(crate) fn characters(text: &str) -> usize {
    text.graphemes(true).count()
}

fn pairs(times: &BTreeMap<String, i64>) -> impl Iterator<Item = (&str, i64)> {
    times
        .iter()
        .map(|(hero, seconds)| (hero.as_str(), *seconds))
}

fn sum(numbers: impl Iterator<Item = i64>) -> i64 {
    numbers.fold(0, i64::saturating_add)
}

/// The best of these ranks (the first of two alike).
fn highest(ranks: &[CareerRank]) -> Option<&CareerRank> {
    let mut best: Option<&CareerRank> = None;
    for rank in ranks {
        if best.is_none_or(|best| best.standing() < rank.standing()) {
            best = Some(rank);
        }
    }
    best
}

/// A time played, as the card writes it: "15h", or "50m" under an hour (one minute at least).
pub fn hours(seconds: i64) -> String {
    if seconds >= HOUR {
        text("{0}h", &[&count(seconds / HOUR)])
    } else {
        text("{0}m", &[&(seconds / 60).max(1).to_string()])
    }
}

/// A count as the card writes numbers ("1,204").
pub fn count(number: i64) -> String {
    grouped(number)
}

/// A win rate that never contradicts its record: no "100%" with a loss, no "0%" with a win.
pub fn rate(games: Tally) -> String {
    if games.played <= 0 {
        return "0".to_string();
    }
    let rate = (games.won as f64 * 100.0 / games.played as f64).round() as i64;
    let least = i64::from(games.won > 0);
    let most = if games.lost > 0 { 99 } else { 100 };
    rate.max(least).min(most).to_string()
}

/// A share of the hours, in whole percent.
fn percent(share: f64) -> String {
    ((share * 100.0).round() as i64).to_string()
}

/// The games a record tells.
#[derive(Clone, Copy)]
struct Games {
    competitive: Tally,
    quickplay: Tally,
    other: Option<i64>,
}

impl Games {
    fn of(session: &LastSession) -> Self {
        Self {
            competitive: session.competitive,
            quickplay: session.quickplay,
            other: session.other,
        }
    }

    /// A period's games. The last session and all time are the profile's own; the other periods add up what the
    /// app remembers.
    fn over(i: &Known<'_>, period: CareerPeriod) -> Option<Games> {
        let total =
            |profile: &CareerCard, mode: &str| profile.totals.get(mode).map(|mode| mode.games);
        match period {
            CareerPeriod::Last => i.last().map(Games::of),
            // The profile's Competitive is the latest season played: only this season's while it has a rank.
            CareerPeriod::All => {
                let profile = i.profile?;
                let ranked = total(profile, COMPETITIVE).filter(|_| i.comp_this_season());
                Some(Games {
                    competitive: ranked.unwrap_or_default(),
                    quickplay: total(profile, QUICKPLAY).unwrap_or_default(),
                    other: None,
                })
            }
            // This season: Competitive is the profile's own (it's the season's while there's a rank). Quick Play's
            // profile is all time, so its season is what the app added up: only when it saw the season begin, and
            // not for a season known over ten weeks (one the player stopped playing).
            CareerPeriod::Season => {
                let profile = i.profile.filter(|_| i.comp_this_season());
                let comp = profile.and_then(|profile| total(profile, COMPETITIVE));
                let history = i.history;
                let whole = history.season_follows
                    && history.season_seen.is_some()
                    && !i.season_over()
                    && !i.season_turned();
                let added = i.profile.filter(|_| whole);
                let added = added.and_then(|_| history.session(period, i.now, i.calendar));
                let quick = added.map(|season| season.quickplay);
                (comp.is_some() || quick.is_some()).then(|| Games {
                    competitive: comp.unwrap_or_default(),
                    quickplay: quick.unwrap_or_default(),
                    other: None,
                })
            }
            CareerPeriod::Today | CareerPeriod::Week => {
                i.profile?;
                let added = i.history.session(period, i.now, i.calendar)?;
                Some(Games::of(&added))
            }
        }
    }
}

/// OverFast's keys for a best line, the one the card prefers first. Damage is damage to heroes, the number players
/// compare; all damage (barriers too) only on a profile without it.
fn best_keys(line: BestLine) -> &'static [&'static str] {
    match line {
        BestLine::Eliminations => &["eliminations_most_in_game"],
        BestLine::Damage => &[
            "hero_damage_done_most_in_game",
            "all_damage_done_most_in_game",
        ],
        BestLine::Healing => &["healing_done_most_in_game"],
        BestLine::KillStreak => &["kill_streak_best"],
        BestLine::Multikill => &["multikill_best"],
        BestLine::New => &[],
    }
}

impl BestLine {
    /// The profile's best for this line, over every mode.
    pub fn value(self, i: &Known<'_>) -> Option<i64> {
        // The highest ever read: a new season's Competitive starts its own bests over.
        let ever = |key: &str| {
            i.profile
                .and_then(|profile| profile.bests.get(key))
                .copied()
        };
        let told = |key: &&&str| {
            let in_a_mode = |mode: &ModeStats| mode.bests.get(**key).is_some_and(|best| *best > 0);
            ever(key).unwrap_or(0) > 0 || i.modes().any(in_a_mode)
        };
        let key = best_keys(self).iter().find(told)?;
        let modes = i.modes().filter_map(|mode| mode.bests.get(*key).copied());
        modes.chain(ever(key)).max()
    }
}

/// Cardboard Support, and how near: Support is the main role, and the support heroes' damage and healing.
struct Cardboard {
    earned: bool,
    main: bool,
    damage: i64,
    healing: i64,
}

impl CardPiece {
    /// The key an unlocked line is kept by ("title.flex"): its cases' raw names, never the code's own spelling of
    /// them.
    pub fn key(&self) -> String {
        match self {
            CardPiece::Highlights => "highlights".to_string(),
            CardPiece::Moment(moment) => format!("moment.{}", moment.raw()),
            CardPiece::Rank(line) => format!("rank.{}", line.raw()),
            CardPiece::Record {
                period,
                mode,
                win_rate,
            } => {
                let rate = if *win_rate { ".winRate" } else { "" };
                format!("record.{}.{}{rate}", period.raw(), mode.raw())
            }
            CardPiece::Hero(hero, line) => {
                format!("hero.{}.{}", hero.as_deref().unwrap_or("top"), line.raw())
            }
            CardPiece::Best(line) => format!("best.{}", line.raw()),
            CardPiece::Tonight(line) => format!("tonight.{}", line.raw()),
            CardPiece::Title(line) => format!("title.{}", line.raw()),
            CardPiece::More(line) => format!("more.{}", line.raw()),
        }
    }

    /// A key kept by an earlier build ("title(Recall.TitleLine.flex)") in today's form; only titles were unlocked
    /// then.
    pub fn stable_key(kept: &str) -> String {
        let (Some(open), Some(last)) = (kept.find('('), kept.rfind('.')) else {
            return kept.to_string();
        };
        let case = kept[last + 1..].chars().filter(|c| *c != ')');
        let mut key = format!("{}.", &kept[..open]);
        key.extend(case);
        key
    }

    /// Lines that may show when menus and a match can't be told apart: what's safe in a match, and past results.
    pub fn safe_when_unsure(&self) -> bool {
        use CardPiece::*;
        matches!(self, Highlights | Record { .. } | Best(_)) || self.safe_in_match()
    }

    pub fn safe_in_match(&self) -> bool {
        use CardPiece::*;
        matches!(
            self,
            Highlights | Hero(..) | Tonight(_) | Title(_) | More(_)
        )
    }

    /// The words on Line 2, or none when there's nothing true to say right now.
    pub fn text(&self, i: &Known<'_>, rank: RankChoice) -> Option<String> {
        match self {
            CardPiece::Highlights => Self::highlight(i).map(|(_, text)| text.clone()),
            CardPiece::Moment(moment) => moment_text(i, *moment),
            CardPiece::Rank(line) => rank_line(i, *line, rank),
            CardPiece::Record {
                period,
                mode,
                win_rate,
            } => record(i, *period, *mode, *win_rate),
            CardPiece::Hero(key, line) => hero_line(i, key.as_deref(), *line),
            CardPiece::Best(line) => best_line(i, *line),
            CardPiece::Tonight(line) => tonight_line(i, *line),
            CardPiece::Title(line) => title_line(i, *line),
            CardPiece::More(line) => Self::more(*line, i).map(|(text, _)| text),
        }
    }

    /// The newer lines' words and the hero each is about (whose picture it brings); none with nothing true to
    /// say.
    pub fn more(line: MoreLine, i: &Known<'_>) -> Option<(String, Option<String>)> {
        i.profile?;
        match line {
            MoreLine::WeekHero => {
                let (hero, time) = i.period_hero(CareerPeriod::Week)?;
                let words = text("{0} this week · {1}", &[&i.hero_name(&hero), &hours(time)]);
                Some((words, Some(hero)))
            }
            // Ten games or more on each, both modes: the best rate, and the worst while it's under 45%.
            MoreLine::ComfortPick => {
                let rates = i.hero_rates();
                let best = rates.first().filter(|best| best.rate >= 0.5)?;
                let name = i.hero_name(best.hero);
                let words = text("Comfort pick: {0} · {1}%", &[&name, &rate(best.games)]);
                Some((words, Some(best.hero.to_string())))
            }
            MoreLine::CursedOn => {
                let rates = i.hero_rates();
                let worst = rates.last().filter(|worst| worst.rate < 0.45)?;
                let name = i.hero_name(worst.hero);
                let words = text("Cursed on {0} · {1}%", &[&name, &rate(worst.games)]);
                Some((words, Some(worst.hero.to_string())))
            }
            MoreLine::NextMilestone => next_milestone(i),
            MoreLine::TonightPick => {
                let (hero, _) = i.period_hero(CareerPeriod::Today)?;
                let words = text("Tonight’s pick: {0}", &[&i.hero_name(&hero)]);
                Some((words, Some(hero)))
            }
            // This week's most-played hero isn't the main, an hour or more each.
            MoreLine::Cheating => {
                let (hero, time) = i.period_hero(CareerPeriod::Week)?;
                let main = *i.top_heroes().first()?;
                if time < HOUR || main == hero || i.time_on(main).unwrap_or(0) < HOUR {
                    return None;
                }
                let names = [&*i.hero_name(main), &*i.hero_name(&hero)];
                Some((text("Cheating on {0} with {1}", &names), Some(hero)))
            }
            MoreLine::Duo => {
                let [first, second] = *i.top_heroes().get(..2)? else {
                    return None;
                };
                if [first, second]
                    .iter()
                    .any(|hero| i.time_on(hero).unwrap_or(0) < HOUR)
                {
                    return None;
                }
                let names = [&*i.hero_name(first), &*i.hero_name(second)];
                Some((text("{0} & {1} enjoyer", &names), Some(first.to_string())))
            }
            // The season's last seven days, from the start dates the app ships with.
            MoreLine::SeasonEnds => {
                let left = i.season_ends()?.saturating_sub(i.now);
                if i.season_turned() || left > 7 * DAY {
                    return None;
                }
                // Rounded up: a day begun is a day left.
                let days = left.saturating_add(DAY - 1) / DAY;
                let words = if days <= 1 {
                    text("Season ends in 1 day", &[])
                } else {
                    text("Season ends in {0} days", &[&days.to_string()])
                };
                Some((words, None))
            }
        }
    }

    /// What Highlights says now and the piece that says it (whose picture it takes): news, the last session, the
    /// Record, tonight's matches, the nights. Outside the menus, past results only.
    // Swift: takes the rank chosen too, which none of these words use.
    pub fn highlight<'k>(i: &'k Known<'_>) -> Option<&'k (CardPiece, String)> {
        let found = i.highlight.get_or_init(|| {
            let rank = RankChoice::LastPlayed;
            let said = |piece: CardPiece| piece.text(i, rank).map(|text| (piece, text));
            if i.menus() {
                let moments = CardMoment::ALL.iter().copied();
                if let Some(news) = moments.map(CardPiece::Moment).find_map(said) {
                    return Some(news);
                }
            }
            let last = i.last().map(|last| last.summary_as(i.sixes()));
            if let Some(text) = last.and_then(|summary| i.last_session(&summary)) {
                return Some((all_time(CareerPeriod::Last, RecordMode::Both), text));
            }
            let records = [RecordMode::Competitive, RecordMode::QuickPlay];
            let records = records.map(|mode| all_time(CareerPeriod::All, mode));
            let tonight = [TonightLine::Matches, TonightLine::Nights].map(CardPiece::Tonight);
            let told = records.into_iter().filter(|_| i.profile.is_some());
            told.chain(tonight).find_map(said)
        });
        found.as_ref()
    }

    /// An earned line (titles, a hero's "main"): how far along (1 is earned), what earned it or what it still
    /// takes; none otherwise.
    pub fn progress(&self, i: &Known<'_>) -> Option<Progress> {
        i.profile?;
        let earned = |words: String| Progress {
            done: 1.0,
            earned: Some(words),
            needed: None,
        };
        let needs = |done: f64, words: String| Progress {
            done,
            earned: None,
            needed: Some(words),
        };
        let roles = [Role::Tank, Role::Damage, Role::Support];
        Some(match self {
            CardPiece::Title(TitleLine::RoleMain) => {
                let role = i.most_played(&roles)?;
                let share = i.share(role);
                let (done, share) = ((share / 0.45).min(1.0), percent(share));
                let (won, short) = match role {
                    Role::Tank => (
                        "Earned: Tank is {0}% of your hours",
                        "Tank is {0}% of your hours; a main needs 45%.",
                    ),
                    Role::Damage => (
                        "Earned: Damage is {0}% of your hours",
                        "Damage is {0}% of your hours; a main needs 45%.",
                    ),
                    _ => (
                        "Earned: Support is {0}% of your hours",
                        "Support is {0}% of your hours; a main needs 45%.",
                    ),
                };
                if done >= 1.0 {
                    earned(text(won, &[&share]))
                } else {
                    needs(done, text(short, &[&share]))
                }
            }
            CardPiece::Title(TitleLine::Flex) => {
                let least = roles
                    .map(|role| i.share(role))
                    .into_iter()
                    .fold(f64::MAX, f64::min);
                if least >= 0.2 {
                    earned(text("Earned: every role is 20% or more of your hours", &[]))
                } else {
                    let words =
                        "Your least-played role is {0}% of your hours; flex needs 20% of each.";
                    needs(least / 0.2, text(words, &[&percent(least)]))
                }
            }
            CardPiece::Title(TitleLine::OneTrick) => {
                let top = *i.top_heroes().first()?;
                let share = i.time_on(top)? as f64 / i.total_time().max(1) as f64;
                let values = [&*i.hero_name(top), &*percent(share)];
                if share > 0.5 {
                    earned(text("Earned: {0} is {1}% of your hours", &values))
                } else {
                    let words = "{0} is {1}% of your hours; needs over half.";
                    needs(share / 0.5, text(words, &values))
                }
            }
            CardPiece::Title(TitleLine::CardboardSupport) => {
                let (cardboard, share) = (cardboard(i), i.share(Role::Support));
                if cardboard.earned {
                    return Some(earned(text(
                        "Earned: Support main, more damage than healing",
                        &[],
                    )));
                }
                if !cardboard.main {
                    let words =
                        "Support is {0}% of your hours; needs 45%, and more damage than healing.";
                    let done = (share / 0.45 / 2.0).min(0.5);
                    return Some(needs(done, text(words, &[&percent(share)])));
                }
                let near = cardboard.damage as f64 / cardboard.healing.max(1) as f64;
                let words = "Support main. Damage {0}, healing {1}: damage has to be more.";
                let values = [&*grouped(cardboard.damage), &*grouped(cardboard.healing)];
                needs(0.5 + 0.5 * near.min(0.97), text(words, &values))
            }
            CardPiece::Title(TitleLine::Century) => {
                let played = i.total_time() / HOUR;
                if played >= 100 {
                    earned(text("Earned at 100 hours", &[]))
                } else {
                    let words = text("{0} of 100 hours played.", &[&played.to_string()]);
                    needs(played as f64 / 100.0, words)
                }
            }
            CardPiece::Hero(key, HeroLine::Main) => {
                let top = *i.top_heroes().first()?;
                let top_time = i.time_on(top)?;
                let hero = key.as_deref().unwrap_or(top);
                let time = i.time_on(hero).unwrap_or(0);
                if hero == top {
                    // One ladder: main, then one-trick past half the hours.
                    let share = time as f64 / i.total_time().max(1) as f64;
                    return Some(earned(if share > 0.5 {
                        text("Earned: one-trick, {0}% of your hours", &[&percent(share)])
                    } else {
                        let words = "Earned: main, {0}. One-trick past half your hours ({1}% now)";
                        text(words, &[&hours(time), &percent(share)])
                    }));
                }
                let words = "{0} {1}. Your most-played, {2}, has {3}.";
                let (name, top_name) = (i.hero_name(hero), i.hero_name(top));
                let values = [&*name, &*hours(time), &*top_name, &*hours(top_time)];
                let near = time as f64 / top_time as f64;
                needs(near.min(0.97), text(words, &values))
            }
            _ => return None,
        })
    }

    /// A record beaten, in a few words ("53 elims").
    pub fn best(best: &CareerBest) -> Option<String> {
        let words = match best.key.as_str() {
            "eliminations_most_in_game" => "{0} elims",
            "all_damage_done_most_in_game" | "hero_damage_done_most_in_game" => "{0} damage",
            "healing_done_most_in_game" => "{0} healing",
            "final_blows_most_in_game" => "{0} final blows",
            "solo_kills_most_in_game" => "{0} solo kills",
            "kill_streak_best" => "{0} kill streak",
            "multikill_best" => "{0}-kill multikill",
            _ => return None,
        };
        Some(text(words, &[&grouped(best.value)]))
    }

    /// The picture a line brings when the picture follows Line 2.
    // Swift: takes the rank choice too. No line's picture depends on it yet; it stays for the callers.
    #[allow(clippy::only_used_in_recursion)]
    pub fn picture(&self, i: &Known<'_>, rank: RankChoice) -> CardPicture {
        let last_hero = || match i.last_hero() {
            Some(_) => CardPicture::LastHero,
            None => CardPicture::PlayerIcon,
        };
        let of = |hero: Option<String>| hero.map_or(CardPicture::PlayerIcon, CardPicture::Hero);
        match self {
            // Good news brings its own picture (the rank that moved, the hero of the milestone).
            CardPiece::Highlights => match Self::highlight(i) {
                Some((news @ CardPiece::Moment(_), _)) => news.picture(i, rank),
                _ => last_hero(),
            },
            CardPiece::Moment(moment) => match moment {
                CardMoment::RankChange | CardMoment::SeasonHigh => CardPicture::RankEmblem,
                CardMoment::NewBest => last_hero(),
                CardMoment::Milestone => {
                    let passed = i.news().and_then(|news| news.milestone.as_ref());
                    of(passed.map(|passed| passed.hero.clone()))
                }
                CardMoment::Comeback => CardPicture::PlayerIcon,
                CardMoment::NewSeason => CardPicture::Overwatch,
            },
            CardPiece::Rank(_) => CardPicture::RoleMain,
            CardPiece::Record {
                period: CareerPeriod::Last,
                ..
            } => match i.last_hero() {
                Some(_) => CardPicture::LastHero,
                None => CardPicture::TopHeroes,
            },
            // The hero played most in the period.
            CardPiece::Record { period, .. } => {
                if i.profile.is_none() {
                    return CardPicture::PlayerIcon;
                }
                let added = i.history.session(*period, i.now, i.calendar);
                let hero = added.and_then(|added| added.hero);
                hero.map_or(CardPicture::TopHeroes, CardPicture::Hero)
            }
            // The hero the words name: the most-played one for "top", never the top five's turn.
            CardPiece::Hero(key, _) => {
                let top = || i.top_heroes().first().map(|top| top.to_string());
                of(key.clone().or_else(top))
            }
            CardPiece::More(line) => of(Self::more(*line, i).and_then(|(_, hero)| hero)),
            CardPiece::Best(_) | CardPiece::Tonight(_) | CardPiece::Title(_) => {
                CardPicture::PlayerIcon
            }
        }
    }

    /// The picture a line brings: a rank's news shows the emblem of the rank that moved, not the one chosen.
    pub fn image(&self, i: &Known<'_>, rank: RankChoice, turn: i64) -> Option<CardImage> {
        let emblem = |rank: &CareerRank| CardImage {
            url: rank.icon.clone(),
            hover: Some(rank.label()),
            hero: None,
        };
        let own = match self {
            CardPiece::Moment(CardMoment::RankChange) | CardPiece::Rank(RankLine::Change) => {
                let moved = i.news().and_then(|news| news.session.rank.as_ref());
                moved.map(emblem)
            }
            CardPiece::Moment(CardMoment::SeasonHigh) => {
                let high = i.news().and_then(|news| news.season_high.as_ref());
                high.map(emblem)
            }
            CardPiece::Highlights => {
                if let Some((news @ CardPiece::Moment(_), _)) = Self::highlight(i) {
                    return news.image(i, rank, turn);
                }
                None
            }
            _ => None,
        };
        own.or_else(|| self.picture(i, rank).image(i, rank, turn))
    }
}

/// A record over all its modes' games, with no win rate.
fn all_time(period: CareerPeriod, mode: RecordMode) -> CardPiece {
    CardPiece::Record {
        period,
        mode,
        win_rate: false,
    }
}

fn moment_text(i: &Known<'_>, moment: CardMoment) -> Option<String> {
    if !i.menus() {
        return None;
    }
    match moment {
        CardMoment::RankChange => {
            let moved = i.news()?.session.rank.as_ref()?;
            Some(i.rank_text(moved))
        }
        CardMoment::NewBest => {
            let best = CardPiece::best(i.news()?.session.best.as_ref()?)?;
            Some(text("★ New best: {0}", &[&best]))
        }
        CardMoment::SeasonHigh => {
            let high = i.news()?.season_high.as_ref()?;
            Some(text("★ Season high: {0}", &[&high.name()]))
        }
        CardMoment::Milestone => {
            let passed = i.news()?.milestone.as_ref()?;
            let values = [&*passed.hours.to_string(), &*i.hero_name(&passed.hero)];
            Some(text("★ {0} hours on {1}", &values))
        }
        CardMoment::Comeback => {
            let days = i.history.away(i.launched)? / DAY;
            Some(text("First game in {0} days", &[&days.to_string()]))
        }
        // Retired (D8e): kept so codes that have it still read.
        CardMoment::NewSeason => None,
    }
}

fn rank_line(i: &Known<'_>, line: RankLine, choice: RankChoice) -> Option<String> {
    // The next season began and the profile still has the last one's ranks: not placed yet.
    let unplaced = || text("New season · not placed yet", &[]);
    match line {
        RankLine::Current if i.new_season_unplaced() => Some(unplaced()),
        RankLine::Current => i.rank(choice).map(|rank| i.rank_text(rank)),
        // Only a climb: below the season's first rank it skips its turn. The season's first rank when the app saw
        // the season begin; else the first it saw, with its date.
        RankLine::Climb => {
            let now = i.rank(choice)?;
            let first = i.history.first(now.role)?;
            if now.standing() <= first.standing() {
                return None;
            }
            let (first, now) = (first.name(), now.name());
            if i.history.season_follows {
                return Some(text("{0} → {1} this season", &[&first, &now]));
            }
            let since = i.seen_since()?;
            Some(text("{0} → {1} since {2}", &[&first, &now, &since]))
        }
        // Likewise the peak (a season joined partway may have had a higher one before); none when it is the rank
        // now.
        RankLine::Peak => {
            let now = i.rank(choice)?;
            let peak = i.history.peak(now.role)?;
            if peak.standing() == now.standing() {
                return None;
            }
            if i.history.season_follows {
                return Some(text("Season peak: {0}", &[&peak.name()]));
            }
            let since = i.seen_since()?;
            Some(text("Peak since {0}: {1}", &[&since, &peak.name()]))
        }
        RankLine::All if i.new_season_unplaced() => Some(unplaced()),
        RankLine::All => {
            let all: Vec<String> = i.all_ranks().into_iter().map(|(_, text)| text).collect();
            (!all.is_empty()).then(|| all.join(" · "))
        }
        RankLine::Change => moment_text(i, CardMoment::RankChange),
    }
}

fn record(i: &Known<'_>, period: CareerPeriod, mode: RecordMode, win_rate: bool) -> Option<String> {
    let games = Games::over(i, period)?;
    let tally = |games: Tally, short: String| {
        let rated = win_rate && mode != RecordMode::Both;
        if rated {
            format!("{short} · {}", text("{0}%", &[&rate(games)]))
        } else {
            short
        }
    };
    let (comp, quick) = (games.competitive, games.quickplay);
    let comp = (comp.played > 0).then(|| tally(comp, i.comp(comp)));
    let quick = (quick.played > 0).then(|| tally(quick, quick.quick()));
    // The profile's Competitive is this season's and its Quick Play all time: both modes say which is which.
    if period == CareerPeriod::All && mode == RecordMode::Both {
        let comp = comp.map(|comp| text("This season · {0}", &[&comp]));
        let quick = quick.map(|quick| text("All time · {0}", &[&quick]));
        return both(comp, quick);
    }
    let mut body = match mode {
        RecordMode::Competitive => comp,
        RecordMode::QuickPlay => quick,
        RecordMode::Both => both(comp, quick),
    }?;
    // The last session's other modes (Arcade, custom games) after its Competitive record.
    let other = games.other.filter(|other| *other > 0 && !win_rate);
    if let (CareerPeriod::Last, RecordMode::Competitive, Some(other)) = (period, mode, other) {
        body = format!("{body} · {}", text("{0} other", &[&other.to_string()]));
    }
    // Today's never has the game going on (the profile tells it after the game closes): "earlier".
    match period {
        CareerPeriod::Last => i.last_session(&body),
        // Named by when today's first session was (an afternoon's is "today" in the evening too).
        CareerPeriod::Today => {
            let tonight = CareerHistory::night(i.now, i.calendar);
            let today = |at: &Millis| CareerHistory::night(*at, i.calendar) == tonight;
            let told = i.history.changes.iter().map(|change| change.at);
            let first = told.into_iter().find(today).unwrap_or(i.now);
            let when = if i.is_daytime(first) {
                text("Earlier today", &[])
            } else {
                text("Earlier tonight", &[])
            };
            Some(text("{0} · {1}", &[&when, &body]))
        }
        CareerPeriod::Week => Some(text("This week · {0}", &[&body])),
        CareerPeriod::Season => Some(text("This season · {0}", &[&body])),
        CareerPeriod::All if mode == RecordMode::Competitive => {
            Some(text("This season · {0}", &[&body]))
        }
        CareerPeriod::All => Some(text("All time · {0}", &[&body])),
    }
}

/// Two records side by side; none of none.
fn both(comp: Option<String>, quick: Option<String>) -> Option<String> {
    match (comp, quick) {
        (Some(comp), Some(quick)) => Some(format!("{comp} · {quick}")),
        (one, other) => one.or(other),
    }
}

fn hero_line(i: &Known<'_>, key: Option<&str>, line: HeroLine) -> Option<String> {
    let top = i.top_heroes().first().copied();
    let hero = key.or(top)?;
    let time = i.time_on(hero).filter(|time| *time >= 60)?;
    let name = i.hero_name(hero);
    match line {
        // "Main" is earned: only the most-played hero has it; past half the hours, it's one-trick.
        HeroLine::Main => {
            if Some(hero) != top {
                return None;
            }
            let most = time as f64 > i.total_time() as f64 * 0.5;
            let words = if most { "{0} one-trick" } else { "{0} main" };
            Some(text(words, &[&name]))
        }
        // The app's own count says so ("tracked"): the profile has only part of the play.
        HeroLine::Hours => {
            let counted = i.hours_counted();
            let words = if counted {
                "{0} · {1} tracked"
            } else {
                "{0} · {1}"
            };
            Some(text(words, &[&name, &hours(time)]))
        }
        HeroLine::Role => {
            let rest = format!("{name} {}", hours(time));
            let words = match i.profile?.heroes.get(hero)?.role? {
                Role::Tank => "Tank · {0}",
                Role::Damage => "Damage · {0}",
                Role::Support => "Support · {0}",
                Role::Open => return None,
            };
            Some(text(words, &[&rest]))
        }
        HeroLine::WinRate => {
            // Under ten games a rate says little: the record itself; past that, the rate and how many games.
            let games = i.hero_games(hero);
            if games.played <= 0 {
                return None;
            }
            // With its draws, so the record adds up to the games played.
            let (won, lost, drawn) = (games.won.to_string(), games.lost.to_string(), games.drawn());
            if games.played >= 10 {
                let values = [&*name, &*rate(games), &*count(games.played)];
                Some(text("{0} · {1}% wins in {2} games", &values))
            } else if drawn > 0 {
                let values = [&*name, &*won, &*lost, &*drawn.to_string()];
                Some(text("{0} · {1}–{2}–{3}", &values))
            } else {
                Some(text("{0} · {1}–{2}", &[&name, &won, &lost]))
            }
        }
    }
}

fn best_line(i: &Known<'_>, line: BestLine) -> Option<String> {
    let words = match line {
        BestLine::New => return moment_text(i, CardMoment::NewBest),
        BestLine::Eliminations => "Best: {0} elims",
        BestLine::Damage => "Best: {0} damage",
        BestLine::Healing => "Best: {0} healing",
        BestLine::KillStreak => "Best: {0} kill streak",
        BestLine::Multikill => "Best: {0}-kill multikill",
    };
    Some(text(words, &[&grouped(line.value(i)?)]))
}

fn tonight_line(i: &Known<'_>, line: TonightLine) -> Option<String> {
    let (history, calendar) = (i.history, i.calendar);
    match line {
        // In a match, which match it is; in the menus, how many there were. "Today" in the daytime.
        TonightLine::Matches => {
            let count = i.tonight();
            let words = match (i.in_match(), i.play_daytime(), count) {
                (_, _, ..=0) => return None,
                (true, true, _) => "Match {0} today",
                (true, false, _) => "Match {0} tonight",
                (false, true, 1) => "1 match today",
                (false, true, _) => "{0} matches today",
                (false, false, 1) => "1 match tonight",
                (false, false, _) => "{0} matches tonight",
            };
            Some(text(words, &[&count.to_string()]))
        }
        TonightLine::Nights => {
            let since = Some(i.launched);
            let nights = history.nights_in_a_row(i.now, true, since, calendar);
            // No streak: how many of the last seven nights had a game, from three.
            if nights < 2 {
                let played = history.nights_played(7, i.now, true, since, calendar);
                let words = text("{0} of the last 7 days", &[&played.to_string()]);
                return (played >= 3).then_some(words);
            }
            // Days, not nights: an afternoon's play counts too.
            Some(text("{0} days in a row", &[&nights.to_string()]))
        }
        TonightLine::Week => {
            let time = history.played_this_week(i.now, Some(i.launched), i.slept, calendar);
            let seconds = time / 1_000;
            (seconds >= HOUR).then(|| text("This week · {0} played", &[&hours(seconds)]))
        }
    }
}

fn title_line(i: &Known<'_>, line: TitleLine) -> Option<String> {
    let profile = i.profile?;
    let total = i.total_time() / HOUR;
    match line {
        TitleLine::Endorsement => {
            let level = profile.identity.as_ref()?.endorsement?;
            Some(text("Endorsement {0}", &[&level.to_string()]))
        }
        // The app's own count says so; the short form when the long one would pass about 30 characters.
        TitleLine::Hours => {
            if total < 1 {
                return None;
            }
            let total = count(total);
            if !i.hours_counted() {
                return Some(text("{0}h in Overwatch", &[&total]));
            }
            // Swift: Brand.forkName, the fork's own name beside Recall's; this app has the one name.
            let long = text("{0}h tracked by {1}", &[&total, crate::APP_NAME]);
            if characters(&long) > 30 {
                return Some(text("{0}h tracked", &[&total]));
            }
            Some(long)
        }
        TitleLine::RoleMain => role_main(i),
        TitleLine::Flex => {
            let roles = [Role::Tank, Role::Damage, Role::Support];
            let flex = roles.into_iter().all(|role| i.share(role) >= 0.2);
            flex.then(|| text("Flex player", &[]))
        }
        TitleLine::OneTrick => {
            let top = *i.top_heroes().first()?;
            let most = i.time_on(top)? as f64 > i.total_time() as f64 * 0.5;
            most.then(|| text("{0} one-trick", &[&i.hero_name(top)]))
        }
        TitleLine::Century => {
            (total >= 100).then(|| text("{0} hours in", &[&count(total / 100 * 100)]))
        }
        TitleLine::CardboardSupport => cardboard(i).earned.then(|| text("Cardboard Support", &[])),
    }
}

/// The nearest milestone (10, 25, 50, 100, then every hundred hours) any hero is within 15 hours of.
fn next_milestone(i: &Known<'_>) -> Option<(String, Option<String>)> {
    let mut next: Option<(i64, &str, i64)> = None;
    for (hero, seconds) in i.hero_time() {
        let at = seconds / HOUR;
        let Some(mark) = (1..=16)
            .filter_map(|ahead| at.checked_add(ahead))
            .find(|hours| ProfileChange::is_milestone(*hours))
        else {
            continue;
        };
        let left = mark.saturating_mul(HOUR).saturating_sub(*seconds);
        // The least left, the first by name of two alike: the heroes come in the order of their names.
        if left <= 15 * HOUR && next.is_none_or(|(least, ..)| left < least) {
            next = Some((left, hero, mark));
        }
    }
    let (left, hero, mark) = next?;
    // Rounded up: "12h to 200" is never less than what's left.
    let left = if left >= HOUR {
        hours((left + HOUR - 1) / HOUR * HOUR)
    } else {
        hours(left)
    };
    let values = [&*left, &*mark.to_string(), &*i.hero_name(hero)];
    Some((text("{0} to {1} on {2}", &values), Some(hero.to_string())))
}

/// Cardboard Support (the player's own joke): Support is the main role (45%+), yet damage beats healing.
fn cardboard(i: &Known<'_>) -> Cardboard {
    let support = i.share(Role::Support);
    let others = [Role::Tank, Role::Damage];
    let main = support >= 0.45 && others.into_iter().all(|role| i.share(role) < support);
    // The support heroes' own damage and healing; a profile kept before the app read them per hero never earns it.
    let supports = |hero: &str| {
        let listed = i.profile.and_then(|profile| profile.heroes.get(hero));
        listed.and_then(|hero| hero.role) == Some(Role::Support)
    };
    let done = |each: fn(&ModeStats) -> Option<&BTreeMap<String, i64>>| {
        let heroes = i.modes().filter_map(each).flatten();
        let own = heroes.filter(|(hero, _)| supports(hero));
        sum(own.map(|(_, done)| *done))
    };
    let damage = done(|mode| mode.hero_damage.as_ref());
    let healing = done(|mode| mode.hero_healing.as_ref());
    Cardboard {
        earned: main && damage > healing && healing > 0,
        main,
        damage,
        healing,
    }
}

/// The title for a role that has at least 45% of the time played.
fn role_main(i: &Known<'_>) -> Option<String> {
    let role = i.most_played(&[Role::Tank, Role::Damage, Role::Support])?;
    if i.share(role) < 0.45 {
        return None;
    }
    let words = match role {
        Role::Tank => "Tank main",
        Role::Damage => "Damage main",
        Role::Support => "Support main",
        Role::Open => return None,
    };
    Some(text(words, &[]))
}

impl CardPicture {
    /// The image and its hover text, or none when there is none (the card then shows Overwatch's own icon).
    pub fn image(&self, i: &Known<'_>, rank: RankChoice, turn: i64) -> Option<CardImage> {
        let hero = |key: &str| {
            let portrait = i.profile?.heroes.get(key)?.portrait.as_ref()?;
            let played = |time: i64| text("{0} · {1} played", &[&i.hero_name(key), &hours(time)]);
            Some(CardImage {
                url: portrait.clone(),
                hover: i.time_on(key).map(played),
                hero: Some(key.to_string()),
            })
        };
        match self {
            CardPicture::PlayerIcon => {
                let identity = i.profile?.identity.as_ref()?;
                let parts = [Some(identity.name.as_str()), identity.title.as_deref()];
                let hover = parts.into_iter().flatten().collect::<Vec<_>>().join(" · ");
                Some(CardImage {
                    url: identity.avatar.clone()?,
                    hover: Some(hover),
                    hero: None,
                })
            }
            // The last session's hero, with what was done on all heroes (the totals don't say which hero did
            // what).
            CardPicture::LastHero => {
                let (hero, last) = (i.last_hero()?, i.last()?);
                let played = text("Most played last session: {0}", &[&hero.name]);
                let hover = match last.stats() {
                    Some(stats) => format!("{played} · {}", text("All heroes: {0}", &[&stats])),
                    None => played,
                };
                Some(CardImage {
                    url: hero.portrait.clone()?,
                    hover: Some(hover),
                    hero: last.hero.clone(),
                })
            }
            CardPicture::Overwatch => None,
            CardPicture::RankEmblem => i.rank(rank).map(|rank| CardImage {
                url: rank.icon.clone(),
                hover: Some(rank.label()),
                hero: None,
            }),
            CardPicture::Recall => Some(CardImage {
                url: assets::BADGE.to_string(),
                hover: Some(i.texts.badge.clone()),
                hero: None,
            }),
            CardPicture::Art(art) => Some(CardImage {
                url: assets::art(art.file()),
                hover: Some(art.name().to_string()),
                hero: None,
            }),
            CardPicture::Hero(key) => hero(key),
            // The most-played hero of the rank's role, or of any role without a rank.
            CardPicture::RoleMain => {
                let role = i.rank(rank).map(|rank| rank.role);
                let listed = |key: &str| i.profile.and_then(|profile| profile.heroes.get(key));
                let fits = |key: &&&str| match role {
                    None | Some(Role::Open) => true,
                    role => listed(key).and_then(|hero| hero.role) == role,
                };
                hero(i.top_heroes().iter().find(fits)?)
            }
            CardPicture::TopHeroes => {
                let top = i.top_heroes();
                let top = &top[..top.len().min(5)];
                // Swift: a turn below zero (only a preview could hold one) is out of the list there.
                let at = usize::try_from(turn.rem_euclid(top.len().max(1) as i64)).ok()?;
                hero(top.get(at)?)
            }
        }
    }
}

/// Swift: tests/DiscordCardTests.swift, the parts about what each piece says. A made-up player on a fixed calendar
/// (October 2026 in UTC; the 26th is a Monday). design/activity.rs has the card's own tests, with these fixtures.
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::career::history::{HeroHours, Milestone};
    use crate::career::model::{CareerIdentity, Heroes, Modes};
    use crate::time::iso8601;
    use crate::tracker::PlayedRun;
    use crate::APP_NAME;
    use CardPiece::{Best, Moment, More, Rank, Record, Title, Tonight};
    use CareerPeriod::{All, Last, Season, Today, Week};
    use RecordMode::{Both, Competitive, QuickPlay};

    const HOUR_LONG: Millis = 3_600_000;

    /// A day of October 2026 (the 26th is a Monday), and an hour of it.
    pub(crate) fn day(date: i64, hour: f64) -> Millis {
        let first = iso8601::read("2026-10-01T00:00:00Z").unwrap();
        first + (date - 1) * DAY + (hour * HOUR_LONG as f64).round() as Millis
    }
    /// The same of December.
    pub(crate) fn december(date: i64, hour: f64) -> Millis {
        day(date + 61, hour)
    }
    pub(crate) fn rank(role: Role, division: &str, tier: i64, icon: &str) -> CareerRank {
        CareerRank::new(role, division, tier, &format!("https://x/{icon}.png"))
    }
    pub(crate) fn tank() -> CareerRank {
        rank(Role::Tank, "emerald", 1, "emerald")
    }
    pub(crate) fn sixes() -> CareerRank {
        rank(Role::Open, "emerald", 1, "emerald6")
    }
    pub(crate) fn sixes_only() -> CareerRank {
        rank(Role::Open, "gold", 3, "gold6")
    }
    pub(crate) fn times(entries: &[(&str, i64)]) -> BTreeMap<String, i64> {
        let named = entries.iter().map(|(key, value)| (key.to_string(), *value));
        named.collect()
    }
    pub(crate) fn run(start: Millis, end: Millis, matches: i64) -> PlayedRun {
        PlayedRun {
            start,
            end,
            matches: Some(matches),
            slept: None,
        }
    }
    pub(crate) fn change(at: Millis, session: LastSession) -> ProfileChange {
        ProfileChange::new(at, Some(25), session, &Modes::new(), &Modes::new())
    }
    pub(crate) fn hours_of(heroes: &[(&str, i64)]) -> Option<HeroHours> {
        Some(HeroHours {
            heroes: times(heroes),
            ..HeroHours::new(day(20, 18.0))
        })
    }

    /// pyxee: Support mostly (Juno, Ana), 42 hours in all; Tank up a division in today's session, with a new best.
    pub(crate) fn profile() -> CareerCard {
        let hero = |name: &str, picture: &str, role| CareerHero {
            name: name.to_string(),
            portrait: Some(format!("https://x/{picture}.png")),
            role: Some(role),
        };
        let heroes = Heroes::from([
            ("juno".to_string(), hero("Juno", "juno", Role::Support)),
            ("ana".to_string(), hero("Ana", "ana", Role::Support)),
            (
                "reinhardt".to_string(),
                hero("Reinhardt", "rein", Role::Tank),
            ),
            (
                "widowmaker".to_string(),
                hero("Widowmaker", "widow", Role::Damage),
            ),
            (
                "wuyang".to_string(),
                hero("Wuyang", "wuyang", Role::Support),
            ),
        ]);
        let competitive = ModeStats {
            games: Tally::new(98, 46, 52),
            heroes: times(&[("reinhardt", 25560), ("widowmaker", 21600), ("ana", 32040)]),
            bests: times(&[
                ("eliminations_most_in_game", 53),
                ("all_damage_done_most_in_game", 39448),
                ("healing_done_most_in_game", 16163),
                ("kill_streak_best", 27),
                ("multikill_best", 6),
            ]),
            ..ModeStats::default()
        };
        let quickplay = ModeStats {
            games: Tally::new(578, 297, 281),
            heroes: times(&[("juno", 55800), ("wuyang", 18000)]),
            bests: times(&[("eliminations_most_in_game", 41)]),
            hero_games: Some(BTreeMap::from([(
                "juno".to_string(),
                Tally::new(40, 22, 18),
            )])),
            ..ModeStats::default()
        };
        CareerCard {
            identity: Some(CareerIdentity {
                name: "pyxee".into(),
                title: Some(":3".into()),
                endorsement: Some(5),
                avatar: Some("https://x/avatar.png".into()),
                namecard: None,
            }),
            ranks: vec![tank(), sixes()],
            season: Some(25),
            last: Some(today().session),
            hero: heroes.get("widowmaker").cloned(),
            page: Some("https://overwatch.blizzard.com/en-us/career/pyxee-11248/".into()),
            totals: Modes::from([
                (COMPETITIVE.to_string(), competitive),
                (QUICKPLAY.to_string(), quickplay),
            ]),
            heroes,
            bests: BTreeMap::new(),
        }
    }
    /// Today's session, played this afternoon: Tank up a division, a new best, Juno past ten hours.
    pub(crate) fn today() -> ProfileChange {
        let session = LastSession {
            competitive: Tally::new(1, 1, 0),
            other: Some(1),
            hero: Some("widowmaker".into()),
            role: Some(Role::Tank),
            eliminations: 31,
            deaths: 7,
            damage: 10623,
            best: Some(CareerBest {
                key: "eliminations_most_in_game".into(),
                value: 53,
            }),
            rank: Some(tank()),
            promoted: true,
            ..LastSession::default()
        };
        let mut change = change(day(28, 13.0), session);
        change.rank_steps = Some(1);
        change.season_high = Some(tank());
        change.milestone = Some(Milestone {
            hero: "juno".into(),
            hours: 10,
        });
        change
    }
    pub(crate) fn history() -> CareerHistory {
        let session = LastSession {
            competitive: Tally::new(3, 2, 1),
            other: Some(0),
            ..LastSession::default()
        };
        let mut monday = change(day(26, 22.0), session);
        monday.heroes = times(&[("juno", 3000)]);
        CareerHistory {
            changes: vec![monday, today()],
            season: Some(25),
            season_seen: Some(day(20, 18.0)),
            season_first: vec![rank(Role::Tank, "gold", 2, "gold")],
            season_peak: vec![tank(), sixes()],
            looked: Some(day(28, 19.0)),
            season_follows: true,
            runs: vec![
                run(day(26, 21.0), day(26, 23.0), 3),
                run(day(27, 21.0), day(27, 23.0), 2),
            ],
            ..CareerHistory::default()
        }
    }
    /// The card's words as Swift's tests give them: the game is played with Recall, on a Mac.
    pub(crate) fn texts() -> PresenceTexts {
        PresenceTexts::new(
            "In Menus",
            "In a Match",
            "In Group Voice",
            "Playing on Mac with Recall",
        )
    }

    /// Everything a card is made from, owned, so a test can change any of it (Swift: the tests' `inputs`).
    pub(crate) struct Scene {
        pub place: PresenceState,
        pub voice: Option<GroupVoice>,
        pub competitive: Option<bool>,
        pub profile: Option<CareerCard>,
        pub history: CareerHistory,
        pub tag_name: Option<String>,
        pub launched: Millis,
        pub matches: i64,
        pub now: Millis,
        pub texts: PresenceTexts,
        pub calendar: Calendar,
        pub mac: bool,
        pub played_with: Option<PlayedWith<'static>>,
    }

    /// Wednesday evening: the game opened at 19:00, it's 20:00 now, in the menus after two matches. On a Mac and
    /// played with Recall, as Swift's tests are.
    pub(crate) fn scene() -> Scene {
        Scene {
            place: PresenceState::Menu,
            voice: None,
            competitive: None,
            profile: Some(profile()),
            history: history(),
            tag_name: Some("pyxee".into()),
            launched: day(28, 19.0),
            matches: 2,
            now: day(28, 20.0),
            texts: texts(),
            calendar: Calendar::utc(),
            mac: true,
            played_with: Some(PlayedWith::RECALL),
        }
    }

    impl Scene {
        pub(crate) fn known(&self) -> Known<'_> {
            Known::new(CardInputs {
                place: self.place,
                voice: self.voice.as_ref(),
                competitive: self.competitive,
                profile: self.profile.as_ref(),
                history: &self.history,
                tag_name: self.tag_name.as_deref(),
                launched: self.launched,
                matches: self.matches,
                slept: 0,
                now: self.now,
                texts: &self.texts,
                calendar: &self.calendar,
                mac: self.mac,
                played_with: self.played_with,
            })
        }
        /// The piece's words, with the rank last played.
        pub(crate) fn text(&self, piece: CardPiece) -> Option<String> {
            piece.text(&self.known(), RankChoice::LastPlayed)
        }
        fn text_of(&self, piece: CardPiece, rank: RankChoice) -> Option<String> {
            piece.text(&self.known(), rank)
        }
        fn picture(&self, piece: CardPiece) -> CardPicture {
            piece.picture(&self.known(), RankChoice::LastPlayed)
        }
        fn one(&self, item: LineOne) -> Option<String> {
            let known = self.known();
            let said = known.line_one(item, RankChoice::LastPlayed);
            said.map(Cow::into_owned)
        }
        pub(crate) fn comp(&mut self) -> &mut ModeStats {
            let profile = self.profile.as_mut().unwrap();
            profile.totals.get_mut(COMPETITIVE).unwrap()
        }
        pub(crate) fn quick(&mut self) -> &mut ModeStats {
            let profile = self.profile.as_mut().unwrap();
            profile.totals.get_mut(QUICKPLAY).unwrap()
        }
    }

    pub(crate) fn in_match() -> PresenceState {
        PresenceState::Match {
            since: day(28, 19.9),
        }
    }
    pub(crate) fn with_history(history: CareerHistory) -> Scene {
        Scene { history, ..scene() }
    }
    pub(crate) fn with_profile(profile: Option<CareerCard>) -> Scene {
        Scene { profile, ..scene() }
    }
    pub(crate) fn at(now: Millis) -> Scene {
        Scene { now, ..scene() }
    }
    fn matches(matches: i64) -> Scene {
        Scene { matches, ..scene() }
    }
    pub(crate) fn record(period: CareerPeriod, mode: RecordMode, win_rate: bool) -> CardPiece {
        Record {
            period,
            mode,
            win_rate,
        }
    }
    fn hero(key: Option<&str>, line: HeroLine) -> CardPiece {
        CardPiece::Hero(key.map(str::to_string), line)
    }
    #[track_caller]
    fn says(scene: &Scene, piece: CardPiece, words: &str) {
        assert_eq!(scene.text(piece).as_deref(), Some(words));
    }
    #[track_caller]
    fn silent(scene: &Scene, piece: CardPiece) {
        assert_eq!(scene.text(piece), None);
    }

    // Swift: DiscordCardTests.words.

    #[test]
    fn a_rank_and_how_the_last_session_moved_it() {
        // How the last session moved it while that's news (↑ one division; no mark when it didn't move), the
        // season's climb and peak (none when the peak is the rank now), every role.
        let pyxee = scene();
        says(&pyxee, Rank(RankLine::Current), "Tank ↑ Emerald 1");
        let open = RankChoice::Role(Role::Open);
        assert_eq!(
            pyxee.text_of(Rank(RankLine::Current), open).as_deref(),
            Some("6v6 Emerald 1")
        );
        says(
            &pyxee,
            Rank(RankLine::Climb),
            "Gold 2 → Emerald 1 this season",
        );
        // The peak is the rank now: no turn.
        silent(&pyxee, Rank(RankLine::Peak));
        let mut higher = history();
        higher.season_peak[0] = rank(Role::Tank, "diamond", 5, "diamond");
        says(
            &with_history(higher.clone()),
            Rank(RankLine::Peak),
            "Season peak: Diamond 5",
        );
        // Old news: no mark.
        let mut later = with_history(higher.clone());
        later
            .history
            .runs
            .push(run(day(29, 20.0), day(29, 22.0), 2));
        later.launched = day(30, 19.0);
        later.now = day(30, 20.0);
        later.history.looked = Some(day(29, 23.0));
        says(&later, Rank(RankLine::Current), "Tank Emerald 1");
        says(
            &later,
            Rank(RankLine::All),
            "Tank Emerald 1 · 6v6 Emerald 1",
        );
        says(
            &pyxee,
            Rank(RankLine::All),
            "Tank ↑ Emerald 1 · 6v6 Emerald 1",
        );
        says(&pyxee, Rank(RankLine::Change), "Tank ↑ Emerald 1");
        // No rank in that role; no climb without a first rank.
        let support = RankChoice::Role(Role::Support);
        assert_eq!(pyxee.text_of(Rank(RankLine::Current), support), None);
        assert_eq!(pyxee.text_of(Rank(RankLine::Climb), open), None);
        // A season the app joined partway: from the first rank it saw, with that day.
        let mut partway = with_history(higher);
        partway.history.season_follows = false;
        says(
            &partway,
            Rank(RankLine::Climb),
            "Gold 2 → Emerald 1 since Oct 20",
        );
        says(
            &partway,
            Rank(RankLine::Peak),
            "Peak since Oct 20: Diamond 5",
        );
    }

    #[test]
    fn each_roles_own_move() {
        let mut two = today();
        two.rank_steps = Some(2);
        let mut moved = scene();
        moved.history.changes[1] = two.clone();
        says(&moved, Rank(RankLine::Current), "Tank ↟ Emerald 1");
        two.rank_steps = Some(-1);
        two.session.promoted = false;
        moved.history.changes[1] = two.clone();
        says(&moved, Rank(RankLine::Current), "Tank ↓ Emerald 1");
        // Each role's own move, when the change kept them: the profile page's marks for every role, not one.
        two.rank_moves = Some(times(&[("tank", 1), ("open", -2)]));
        moved.history.changes[1] = two.clone();
        says(
            &moved,
            Rank(RankLine::All),
            "Tank ↑ Emerald 1 · 6v6 ↡ Emerald 1",
        );
        // Kept, and none moved.
        two.rank_moves = Some(BTreeMap::new());
        moved.history.changes[1] = two;
        says(
            &moved,
            Rank(RankLine::All),
            "Tank Emerald 1 · 6v6 Emerald 1",
        );
    }

    #[test]
    fn records_by_period() {
        // Each period with its tag, the last session's other modes, both modes, a win rate; none with no games.
        // The last session and today say when; the season says "this season", never a number.
        let pyxee = scene();
        says(
            &pyxee,
            record(Last, Competitive, false),
            "Earlier today · Comp 1–0 · 1 other",
        );
        says(
            &pyxee,
            record(Today, Competitive, false),
            "Earlier today · Comp 1–0",
        );
        says(
            &at(day(28, 14.0)),
            record(Today, Competitive, false),
            "Earlier today · Comp 1–0",
        );
        says(
            &pyxee,
            record(Week, Competitive, false),
            "This week · Comp 3–1",
        );
        says(
            &pyxee,
            record(Season, Competitive, false),
            "This season · Comp 46–52",
        );
        says(
            &pyxee,
            record(All, Competitive, false),
            "This season · Comp 46–52",
        );
        says(
            &pyxee,
            record(All, Both, false),
            "This season · Comp 46–52 · All time · QP 297–281",
        );
        says(
            &pyxee,
            record(All, QuickPlay, false),
            "All time · QP 297–281",
        );
        // No rank this season: the Comp totals are an older season's.
        let mut unranked = scene();
        unranked.profile.as_mut().unwrap().ranks = Vec::new();
        says(&unranked, record(All, Both, false), "All time · QP 297–281");
        // A day word for the last session; after a week, none.
        says(
            &at(day(29, 20.0)),
            record(Last, Competitive, false),
            "Last night · Comp 1–0 · 1 other",
        );
        says(
            &at(day(31, 20.0)),
            record(Last, Competitive, false),
            "Wednesday · Comp 1–0 · 1 other",
        );
        silent(
            &at(day(28, 20.0) + 8 * DAY),
            record(Last, Competitive, false),
        );
        // A season the app has known for over ten weeks is one the player stopped playing.
        let mut old = scene();
        old.history.season_seen = Some(day(1, 0.0) - 60 * DAY);
        silent(&old, record(Season, Competitive, false));
        says(
            &pyxee,
            record(Week, Competitive, true),
            "This week · Comp 3–1 · 75%",
        );
        silent(&pyxee, record(Week, QuickPlay, false));
        // Nothing yet today.
        silent(&at(day(29, 20.0)), record(Today, Competitive, false));
    }

    #[test]
    fn a_seasons_quick_play_is_what_the_app_added_up() {
        // The season's Competitive is the profile's own; a season the app joined partway has no Quick Play total of
        // its own.
        let mut with_quick = scene();
        with_quick.history.changes[1].session.quickplay = Tally::new(2, 1, 1);
        says(
            &with_quick,
            record(Season, QuickPlay, false),
            "This season · QP 1–1",
        );
        let mut joined_late = with_quick;
        joined_late.history.season_follows = false;
        silent(&joined_late, record(Season, QuickPlay, false));
        says(
            &joined_late,
            record(Season, Competitive, false),
            "This season · Comp 46–52",
        );
    }

    #[test]
    fn heroes_and_bests() {
        // "Main" is earned by the most-played only; hours, role, win rate.
        let pyxee = scene();
        says(&pyxee, hero(None, HeroLine::Main), "Juno main");
        silent(&pyxee, hero(Some("ana"), HeroLine::Main));
        says(&pyxee, hero(Some("ana"), HeroLine::Hours), "Ana · 8h");
        says(&pyxee, hero(None, HeroLine::Role), "Support · Juno 15h");
        says(
            &pyxee,
            hero(None, HeroLine::WinRate),
            "Juno · 55% wins in 40 games",
        );
        silent(&pyxee, hero(Some("ana"), HeroLine::WinRate));
        // Bests, over both modes; the new one only while it is news.
        says(&pyxee, Best(BestLine::Eliminations), "Best: 53 elims");
        says(&pyxee, Best(BestLine::Damage), "Best: 39,448 damage");
        says(&pyxee, Best(BestLine::Healing), "Best: 16,163 healing");
        says(&pyxee, Best(BestLine::KillStreak), "Best: 27 kill streak");
        says(&pyxee, Best(BestLine::Multikill), "Best: 6-kill multikill");
        says(&pyxee, Best(BestLine::New), "★ New best: 53 elims");
    }

    #[test]
    fn tonight_from_the_log_and_the_runs() {
        // No BattleTag needed.
        says(&scene(), Tonight(TonightLine::Matches), "2 matches tonight");
        says(
            &matches(1),
            Tonight(TonightLine::Matches),
            "1 match tonight",
        );
        silent(&matches(0), Tonight(TonightLine::Matches));
        let playing = Scene {
            place: in_match(),
            matches: 3,
            ..scene()
        };
        says(&playing, Tonight(TonightLine::Matches), "Match 3 tonight");
        // "Today" in the daytime; every run earlier the same night joins the count (a relaunch, or another
        // session).
        says(
            &at(day(28, 14.0)),
            Tonight(TonightLine::Matches),
            "2 matches today",
        );
        let mut relaunched = scene();
        let runs = &mut relaunched.history.runs;
        runs.push(run(day(28, 17.5), day(28, 18.9), 4));
        says(
            &relaunched,
            Tonight(TonightLine::Matches),
            "6 matches tonight",
        );
        // Half an hour apart: another session, the same night's.
        relaunched.history.runs.last_mut().unwrap().end = day(28, 18.5);
        says(
            &relaunched,
            Tonight(TonightLine::Matches),
            "6 matches tonight",
        );
        // An afternoon's matches count, and make it today's.
        let mut afternoon = matches(3);
        let runs = &mut afternoon.history.runs;
        runs.push(run(day(28, 13.0), day(28, 15.0), 5));
        says(&afternoon, Tonight(TonightLine::Matches), "8 matches today");
        let private = with_profile(None);
        says(&private, Tonight(TonightLine::Nights), "3 days in a row");
        says(
            &private,
            Tonight(TonightLine::Week),
            "This week · 5h played",
        );
        // A game opened at ten keeps its night past four in the morning.
        let late = Scene {
            profile: None,
            now: day(29, 4.5),
            launched: day(28, 22.0),
            ..scene()
        };
        says(&late, Tonight(TonightLine::Nights), "3 days in a row");
    }

    #[test]
    fn titles_and_moments() {
        // Titles earned from the hours (Support has the most; no role under 20% for flex; Juno 36%; 42 hours).
        let pyxee = scene();
        says(&pyxee, Title(TitleLine::Endorsement), "Endorsement 5");
        says(&pyxee, Title(TitleLine::Hours), "42h in Overwatch");
        says(&pyxee, Title(TitleLine::RoleMain), "Support main");
        silent(&pyxee, Title(TitleLine::Flex));
        silent(&pyxee, Title(TitleLine::OneTrick));
        silent(&pyxee, Title(TitleLine::Century));
        // Moments: while they are news, in the menus.
        says(&pyxee, Moment(CardMoment::RankChange), "Tank ↑ Emerald 1");
        says(&pyxee, Moment(CardMoment::NewBest), "★ New best: 53 elims");
        says(
            &pyxee,
            Moment(CardMoment::SeasonHigh),
            "★ Season high: Emerald 1",
        );
        says(&pyxee, Moment(CardMoment::Milestone), "★ 10 hours on Juno");
        silent(&pyxee, Moment(CardMoment::Comeback));
        silent(&pyxee, Moment(CardMoment::NewSeason));
        // A game earlier the same night: still news, all night.
        let mut played = scene();
        let runs = &mut played.history.runs;
        runs.push(run(day(28, 15.0), day(28, 17.0), 4));
        assert!(played.text(Moment(CardMoment::RankChange)).is_some());
        // A game on a night since: no longer news.
        let tomorrow = Scene {
            launched: day(29, 19.0),
            now: day(29, 20.0),
            ..played
        };
        silent(&tomorrow, Moment(CardMoment::RankChange));
        silent(&tomorrow, Best(BestLine::New));
        let mut away = with_profile(None);
        away.history.runs = vec![run(day(20, 20.0), day(21, 22.0), 2)];
        away.history.changes = Vec::new();
        says(&away, Moment(CardMoment::Comeback), "First game in 6 days");
        // A session the profile told counts, wherever it was played.
        let told = LastSession {
            competitive: Tally::new(1, 0, 0),
            ..LastSession::default()
        };
        away.history.changes = vec![change(day(27, 22.0), told)];
        silent(&away, Moment(CardMoment::Comeback));
        // "First game of the season" is retired (D8e): it never shows.
        let mut season = scene();
        season.history.season_follows = true;
        season.history.season_seen = Some(day(28, 19.0));
        silent(&season, Moment(CardMoment::NewSeason));
    }

    #[test]
    fn without_the_profile_only_the_log_and_the_runs() {
        let private = with_profile(None);
        for piece in [
            Rank(RankLine::Current),
            record(All, Competitive, false),
            hero(None, HeroLine::Hours),
            Best(BestLine::Eliminations),
            Title(TitleLine::Endorsement),
            Moment(CardMoment::RankChange),
        ] {
            assert_eq!(private.text(piece.clone()), None, "{piece:?}");
        }
        // An old look and matches played since: the rank may have moved, so it isn't shown.
        let mut stale = scene();
        stale.history.looked = Some(day(24, 12.0));
        let runs = &mut stale.history.runs;
        runs.push(run(day(25, 20.0), day(25, 22.0), 3));
        silent(&stale, Rank(RankLine::Current));
        silent(&stale, Rank(RankLine::All));
        assert!(stale.text(record(All, Competitive, false)).is_some());
    }

    #[test]
    fn line_ones_words() {
        let pyxee = scene();
        assert_eq!(pyxee.one(LineOne::Name).as_deref(), Some("pyxee"));
        assert_eq!(
            pyxee.one(LineOne::NameAndTitle).as_deref(),
            Some("pyxee :3")
        );
        assert_eq!(pyxee.one(LineOne::Main).as_deref(), Some("Juno main"));
        assert_eq!(
            pyxee.one(LineOne::Rank).as_deref(),
            Some("Tank ↑ Emerald 1")
        );
        let playing = Scene {
            place: in_match(),
            ..scene()
        };
        assert_eq!(playing.one(LineOne::Rank).as_deref(), Some("pyxee"));
        assert_eq!(pyxee.one(LineOne::PlaceOnly), None);
        // The BattleTag's name without a profile.
        let private = with_profile(None);
        assert_eq!(private.one(LineOne::NameAndTitle).as_deref(), Some("pyxee"));
        // A title that would cut the place goes first.
        let mut titled = scene();
        let identity = titled.profile.as_mut().unwrap().identity.as_mut();
        identity.unwrap().title = Some("Shieldbreaker Supreme".into());
        assert_eq!(titled.one(LineOne::NameAndTitle).as_deref(), Some("pyxee"));
    }

    #[test]
    fn rates_and_counts() {
        // Rates never contradict their record; counts carry their thousands separator.
        assert_eq!(rate(Tally::new(201, 200, 1)), "99");
        assert_eq!(rate(Tally::new(201, 1, 200)), "1");
        assert_eq!(rate(Tally::new(4, 4, 0)), "100");
        assert_eq!(hours(1_204 * 3600), "1,204h");
        assert_eq!(count(12_345), "12,345");
        // A period's record brings the hero played most in it.
        assert_eq!(
            scene().picture(record(Week, Competitive, false)),
            CardPicture::Hero("juno".into())
        );
    }

    // Swift: DiscordCardTests.countedHours.

    /// Once the app counts the hours, the card's hours are its count (a new season doesn't take them away), and
    /// without the profile there are none.
    #[test]
    fn counted_hours() {
        let mut counted = scene();
        counted.history.hours = hours_of(&[("ana", 120 * 3600), ("juno", 3600)]);
        let i = counted.known();
        assert_eq!(i.hero_time(), [("ana", 120 * 3600), ("juno", 3600)]);
        assert_eq!(i.top_heroes(), ["ana", "juno"]);
        says(
            &counted,
            Title(TitleLine::Hours),
            &format!("121h tracked by {APP_NAME}"),
        );
        says(&counted, Title(TitleLine::Century), "100 hours in");
        // No profile, no hours.
        counted.profile = None;
        assert!(counted.known().hero_time().is_empty());
        // Before the app counts: the profile's own.
        let pyxee = scene();
        let mut own: BTreeMap<&str, i64> = BTreeMap::new();
        let known = pyxee.known();
        for (hero, seconds) in known.modes().flat_map(|mode| &mode.heroes) {
            *own.entry(hero).or_default() += seconds;
        }
        let own: Vec<(&str, i64)> = own.into_iter().collect();
        assert_eq!(known.hero_time(), own);
        assert_eq!(own.len(), 5);
    }

    #[test]
    fn cardboard_support() {
        // Support main (45% or more of the hours, the most of any role) whose support heroes did more damage than
        // healing (Damage games don't count).
        let cardboard = Title(TitleLine::CardboardSupport);
        let progress = |scene: &Scene| cardboard.progress(&scene.known()).unwrap();
        let mut hitter = scene();
        let hours = [
            ("juno", 60 * 3600),
            ("ana", 20 * 3600),
            ("reinhardt", 20 * 3600),
        ];
        hitter.history.hours = hours_of(&hours);
        hitter.comp().hero_damage = Some(times(&[("juno", 900_000), ("reinhardt", 5_000_000)]));
        hitter.comp().hero_healing = Some(times(&[("juno", 10)]));
        says(&hitter, cardboard.clone(), "Cardboard Support");
        assert_eq!(progress(&hitter).done, 1.0);
        // Only the support heroes' own.
        let damage_games = times(&[("juno", 5), ("reinhardt", 5_000_000)]);
        let was = hitter.comp().hero_damage.replace(damage_games);
        silent(&hitter, cardboard.clone());
        hitter.comp().hero_damage = was;
        hitter.comp().hero_healing = Some(times(&[("juno", 2_000_000)]));
        let healer = hitter;
        silent(&healer, cardboard.clone());
        let short = progress(&healer);
        assert!(short.done < 1.0, "{short:?}");
        assert!(short
            .needed
            .is_some_and(|needed| needed.contains("healing")));
        let mut tank_hours = healer;
        tank_hours.comp().hero_healing = Some(times(&[("juno", 10)]));
        tank_hours.history.hours = hours_of(&[("reinhardt", 80 * 3600), ("juno", 20 * 3600)]);
        silent(&tank_hours, cardboard.clone());
        assert!(progress(&tank_hours).done <= 0.5);
    }

    // Swift: DiscordCardTests.cardUpdate (the card's own part of it is in design/activity.rs).

    #[test]
    fn a_heros_record_and_sixes() {
        // A hero's record under ten games adds up to its games, draws and all.
        let mut drawn = scene();
        drawn.quick().hero_games =
            Some(BTreeMap::from([("juno".to_string(), Tally::new(6, 3, 2))]));
        says(&drawn, hero(None, HeroLine::WinRate), "Juno · 3–2–1");
        // Competitive that is all 6v6 says so, like its rank; with 5v5 ranks too it's "Comp".
        let mut sixes = scene();
        sixes.profile.as_mut().unwrap().ranks = vec![sixes_only()];
        says(
            &sixes,
            record(Season, Competitive, false),
            "This season · 6v6 46–52",
        );
        says(
            &scene(),
            record(Season, Competitive, false),
            "This season · Comp 46–52",
        );
        says(&sixes, record(Last, Both, false), "Earlier today · 6v6 1–0");
        // Best damage is damage to heroes; all damage only without it.
        let mut hero_damage = scene();
        let bests = &mut hero_damage.comp().bests;
        bests.insert("hero_damage_done_most_in_game".into(), 25312);
        says(&hero_damage, Best(BestLine::Damage), "Best: 25,312 damage");
        says(&scene(), Best(BestLine::Damage), "Best: 39,448 damage");
        // The app's own count of the hours says so.
        let mut counted = scene();
        counted.history.hours = hours_of(&[("juno", 20 * 3600), ("ana", 10 * 3600)]);
        says(&counted, hero(None, HeroLine::Hours), "Juno · 20h tracked");
        says(&scene(), hero(None, HeroLine::Hours), "Juno · 15h");
        says(
            &counted,
            Title(TitleLine::Hours),
            &format!("30h tracked by {APP_NAME}"),
        );
    }

    #[test]
    fn the_seasons_dates() {
        // Its last week counts down; past the next one's start, the ranks are last season's.
        let ends = More(MoreLine::SeasonEnds);
        silent(&scene(), ends.clone());
        // Only in the last seven days.
        silent(&at(december(1, 18.0)), ends.clone());
        says(
            &at(december(5, 20.0)),
            ends.clone(),
            "Season ends in 3 days",
        );
        says(&at(december(8, 18.0)), ends.clone(), "Season ends in 1 day");
        let mut turned = at(december(9, 20.0));
        turned.history.looked = Some(december(9, 19.0));
        assert!(turned.known().season_turned());
        says(
            &turned,
            Rank(RankLine::Current),
            "New season · not placed yet",
        );
        says(&turned, Rank(RankLine::All), "New season · not placed yet");
        silent(&turned, Rank(RankLine::Peak));
        silent(&turned, record(Season, Competitive, false));
        silent(&turned, ends);
        assert_eq!(turned.known().rank(RankChoice::Highest), None);
        // Last season's Comp is no longer this season's.
        says(&turned, record(All, Both, false), "All time · QP 297–281");
        // Placed in the new season: its rank.
        let mut placed = turned;
        placed.profile.as_mut().unwrap().season = Some(26);
        assert!(!placed.known().season_turned());
        says(&placed, Rank(RankLine::Current), "Tank ↑ Emerald 1");
    }

    #[test]
    fn the_later_lines() {
        // Each says something true or skips its turn, and brings its hero's picture.
        let pyxee = scene();
        let mut rates = scene();
        rates.comp().hero_games =
            Some(BTreeMap::from([("ana".to_string(), Tally::new(20, 7, 13))]));
        says(
            &rates,
            More(MoreLine::ComfortPick),
            "Comfort pick: Juno · 55%",
        );
        says(&rates, More(MoreLine::CursedOn), "Cursed on Ana · 35%");
        // No hero under 45%.
        silent(&pyxee, More(MoreLine::CursedOn));
        assert_eq!(
            rates.picture(More(MoreLine::CursedOn)),
            CardPicture::Hero("ana".into())
        );
        says(&pyxee, More(MoreLine::NextMilestone), "2h to 10 on Ana");
        says(&pyxee, More(MoreLine::Duo), "Juno & Ana enjoyer");
        says(&pyxee, More(MoreLine::WeekHero), "Juno this week · 50m");
        silent(&pyxee, More(MoreLine::Cheating));
        silent(&pyxee, More(MoreLine::TonightPick));
        let mut switched = scene();
        switched.history.changes[1].heroes = times(&[("ana", 4000)]);
        says(
            &switched,
            More(MoreLine::Cheating),
            "Cheating on Juno with Ana",
        );
        says(
            &switched,
            More(MoreLine::TonightPick),
            "Tonight’s pick: Ana",
        );
        assert_eq!(
            switched.picture(More(MoreLine::TonightPick)),
            CardPicture::Hero("ana".into())
        );
        says(&switched, More(MoreLine::WeekHero), "Ana this week · 1h");
        let private = with_profile(None);
        for line in MoreLine::ALL {
            assert_eq!(private.text(More(*line)), None, "{line:?}");
            assert!(More(*line).safe_in_match(), "{line:?}");
        }
        assert_eq!(More(MoreLine::Duo).key(), "more.duo");
    }

    // Swift: DiscordCardTests.designs (the keys) and codes (its last block but one).

    #[test]
    fn unlocked_lines_are_kept_by_their_cases_names() {
        // An earlier build's keys read the same.
        assert_eq!(Title(TitleLine::Flex).key(), "title.flex");
        assert_eq!(
            CardPiece::stable_key("title(Recall.TitleLine.flex)"),
            "title.flex"
        );
        assert_eq!(CardPiece::stable_key("title.century"), "title.century");
        assert_eq!(hero(None, HeroLine::Hours).key(), "hero.top.hours");
        // Not in Swift's tests: every other kind of piece.
        assert_eq!(CardPiece::Highlights.key(), "highlights");
        assert_eq!(Moment(CardMoment::NewBest).key(), "moment.newBest");
        assert_eq!(Rank(RankLine::Peak).key(), "rank.peak");
        assert_eq!(
            record(Week, QuickPlay, false).key(),
            "record.week.quickPlay"
        );
        assert_eq!(record(All, Both, true).key(), "record.all.both.winRate");
        assert_eq!(
            hero(Some("ana"), HeroLine::WinRate).key(),
            "hero.ana.winRate"
        );
        assert_eq!(Best(BestLine::KillStreak).key(), "best.killStreak");
        assert_eq!(Tonight(TonightLine::Week).key(), "tonight.week");
        assert_eq!(CardPiece::stable_key("highlights"), "highlights");
        assert_eq!(CardPiece::stable_key("odd(key"), "odd(key");
    }

    #[test]
    fn the_extra_pictures_load_from_the_repository() {
        // Discord loads them from the repository, and the hover says which.
        let art = CardPicture::Art(super::super::template::CardArt::JetpackCat);
        let cat = art
            .image(&scene().known(), RankChoice::LastPlayed, 0)
            .unwrap();
        assert!(cat.url.ends_with("/JetpackCat.gif") && cat.url.starts_with("https://"));
        assert_eq!(cat.hover.as_deref(), Some("Jetpack Cat"));
    }

    // What follows is not in Swift's tests.

    #[test]
    fn what_is_safe_to_show_where() {
        use CardPiece::Highlights;
        let safe = |piece: CardPiece| (piece.safe_in_match(), piece.safe_when_unsure());
        assert_eq!(safe(Highlights), (true, true));
        assert_eq!(safe(hero(None, HeroLine::Main)), (true, true));
        assert_eq!(safe(Tonight(TonightLine::Matches)), (true, true));
        assert_eq!(safe(Title(TitleLine::Flex)), (true, true));
        assert_eq!(safe(record(Week, Both, false)), (false, true));
        assert_eq!(safe(Best(BestLine::New)), (false, true));
        assert_eq!(safe(Rank(RankLine::Current)), (false, false));
        assert_eq!(safe(Moment(CardMoment::Milestone)), (false, false));
    }

    #[test]
    fn dates_in_english() {
        // "Sep", not "Sept"; a single digit as it is.
        let mut early = scene();
        early.history.season_seen = Some(iso8601::read("2026-09-05T02:00:00Z").unwrap());
        assert_eq!(early.known().seen_since().as_deref(), Some("Sep 5"));
        // By the calendar's own day: still the 4th in Santiago.
        early.calendar = Calendar::named("America/Santiago", Weekday::Monday).unwrap();
        assert_eq!(early.known().seen_since().as_deref(), Some("Sep 4"));
        early.history.season_seen = None;
        assert_eq!(early.known().seen_since(), None);
        // The days of a week, each by the night it belongs to.
        let now = scene();
        let known = now.known();
        let when = |date: i64, hour: f64| known.when(day(date, hour));
        assert_eq!(when(28, 13.0).as_deref(), Some("Earlier today"));
        assert_eq!(when(28, 18.0).as_deref(), Some("Earlier tonight"));
        assert_eq!(when(28, 3.0).as_deref(), Some("Last night"));
        assert_eq!(when(27, 3.0).as_deref(), Some("Monday"));
        let days = [22, 23, 24, 25, 26].map(|date| when(date, 12.0).unwrap());
        assert_eq!(days, ["Thursday", "Friday", "Saturday", "Sunday", "Monday"]);
        assert_eq!(when(21, 12.0), None);
        assert_eq!(when(29, 12.0), None, "a day ahead is no day");
    }

    #[test]
    fn times_and_rates_at_their_edges() {
        assert_eq!(hours(3600), "1h");
        assert_eq!(hours(3599), "59m");
        assert_eq!(hours(59), "1m");
        assert_eq!(hours(0), "1m");
        assert_eq!(rate(Tally::default()), "0");
        assert_eq!(rate(Tally::new(3, 0, 3)), "0");
        assert_eq!(rate(Tally::new(2, 1, 1)), "50");
        assert_eq!(rate(Tally::new(3, 2, 1)), "67");
        assert_eq!(rate(Tally::new(1000, 0, 0)), "0");
        assert_eq!(count(-1_234), "-1,234");
    }

    #[test]
    fn earned_lines_say_how_far_along() {
        let pyxee = scene();
        let known = pyxee.known();
        let progress = |piece: CardPiece| piece.progress(&known).unwrap();
        let main = progress(Title(TitleLine::RoleMain));
        assert_eq!(
            (main.done, main.earned.as_deref()),
            (1.0, Some("Earned: Support is 69% of your hours"))
        );
        let flex = progress(Title(TitleLine::Flex));
        assert!((flex.done - 0.7058).abs() < 0.001, "{flex:?}");
        let words = "Your least-played role is 14% of your hours; flex needs 20% of each.";
        assert_eq!(flex.needed.as_deref(), Some(words));
        let trick = progress(Title(TitleLine::OneTrick));
        let words = "Juno is 36% of your hours; needs over half.";
        assert_eq!(trick.needed.as_deref(), Some(words));
        let century = progress(Title(TitleLine::Century));
        assert_eq!(
            (century.done, century.needed.as_deref()),
            (0.42, Some("42 of 100 hours played."))
        );
        let words = "Earned: main, 15h. One-trick past half your hours (36% now)";
        assert_eq!(
            progress(hero(None, HeroLine::Main)).earned.as_deref(),
            Some(words)
        );
        let ana = progress(hero(Some("ana"), HeroLine::Main));
        let words = "Ana 8h. Your most-played, Juno, has 15h.";
        assert_eq!(ana.needed.as_deref(), Some(words));
        assert!((ana.done - 32040.0 / 55800.0).abs() < 1e-9);
        let cardboard = progress(Title(TitleLine::CardboardSupport));
        let words = "Support main. Damage 0, healing 0: damage has to be more.";
        assert_eq!(
            (cardboard.done, cardboard.needed.as_deref()),
            (0.5, Some(words))
        );
        // Lines that aren't earned have none, and no profile has none at all.
        assert_eq!(Title(TitleLine::Hours).progress(&known), None);
        assert_eq!(hero(None, HeroLine::Hours).progress(&known), None);
        let private = with_profile(None);
        assert_eq!(Title(TitleLine::Flex).progress(&private.known()), None);
    }

    #[test]
    fn the_same_answer_however_often_asked() {
        // What is kept while a card is made is what a new look would find.
        let pyxee = scene();
        let known = pyxee.known();
        for piece in [
            CardPiece::Highlights,
            Rank(RankLine::All),
            hero(None, HeroLine::Role),
            Title(TitleLine::RoleMain),
            More(MoreLine::NextMilestone),
            Tonight(TonightLine::Matches),
        ] {
            let first = piece.text(&known, RankChoice::LastPlayed);
            assert_eq!(piece.text(&known, RankChoice::LastPlayed), first);
            assert_eq!(pyxee.text(piece), first);
        }
        let highlight = CardPiece::highlight(&known).unwrap();
        let news = (
            Moment(CardMoment::RankChange),
            "Tank ↑ Emerald 1".to_string(),
        );
        assert_eq!(highlight, &news);
    }

    #[test]
    fn inputs_start_with_nothing_known() {
        let (history, texts, calendar) = (CareerHistory::default(), texts(), Calendar::utc());
        let inputs = CardInputs::new(
            &history,
            &texts,
            &calendar,
            day(28, 19.0),
            day(28, 20.0),
            false,
        );
        assert_eq!(inputs.place, PresenceState::Unknown);
        assert!(inputs.profile.is_none() && inputs.voice.is_none() && !inputs.mac);
        assert!(inputs.played_with.is_none());
        let known = Known::from(inputs);
        assert!(known.unsure() && !known.menus() && !known.in_match());
        assert_eq!((known.name(), known.tonight()), (None, 0));
        assert_eq!(CardPiece::highlight(&known), None);
        assert!(known.top_heroes().is_empty() && known.all_ranks().is_empty());
    }

    #[test]
    fn numbers_out_of_all_reason_say_something_or_nothing() {
        let mut wild = scene();
        wild.comp().heroes = times(&[("ana", i64::MAX), ("juno", i64::MAX), ("zarya", i64::MIN)]);
        wild.comp().games = Tally::new(i64::MAX, i64::MAX, i64::MIN);
        wild.comp().hero_games = Some(BTreeMap::from([(
            "juno".to_string(),
            Tally::new(i64::MAX, 1, 0),
        )]));
        wild.matches = i64::MAX;
        wild.history.season = Some(i64::MAX);
        wild.profile.as_mut().unwrap().season = Some(i64::MAX);
        let known = wild.known();
        let pieces = [
            CardPiece::Highlights,
            record(All, Both, true),
            hero(None, HeroLine::WinRate),
            Title(TitleLine::Hours),
            Title(TitleLine::Century),
            More(MoreLine::NextMilestone),
            More(MoreLine::SeasonEnds),
            Tonight(TonightLine::Matches),
        ];
        for piece in pieces {
            let _ = piece.text(&known, RankChoice::Highest);
            let _ = piece.progress(&known);
        }
        assert!(!known.season_turned());
    }
}
