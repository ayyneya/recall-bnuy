//! What the profile holds (Swift: CareerProfile.swift's types). Saved types outlive the version that wrote them: a
//! field added later must be optional.
//!
//! The saved ones read and write Swift's JSON as its synthesized Codable does: every field that isn't optional must
//! be there, an optional one that is empty is left out, and what isn't known is skipped.
//! Swift: its numbers trap when they overflow; here they stop at the largest (a kept file can say anything).

use crate::words::text;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

/// The two modes the profile's totals are kept for, by OverFast's names.
pub const COMPETITIVE: &str = "competitive";
pub const QUICKPLAY: &str = "quickplay";

/// Each mode's totals, by the mode's name.
pub type Modes = BTreeMap<String, ModeStats>;
/// OverFast's hero list, by its keys ("soldier-76").
pub type Heroes = BTreeMap<String, CareerHero>;

/// The roles a competitive rank is for; `Open` is 6v6's (Swift: CareerRank.Role).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Tank,
    Damage,
    Support,
    Open,
}

impl Role {
    /// Swift's `allCases`, in its order.
    pub const ALL: [Role; 4] = [Role::Tank, Role::Damage, Role::Support, Role::Open];

    /// The role as OverFast and the saved files name it (Swift: rawValue).
    pub fn raw(self) -> &'static str {
        match self {
            Role::Tank => "tank",
            Role::Damage => "damage",
            Role::Support => "support",
            Role::Open => "open",
        }
    }

    pub fn from_raw(name: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|role| role.raw() == name)
    }

    /// The role's name on the card.
    pub fn label(self) -> &'static str {
        match self {
            Role::Tank => "Tank",
            Role::Damage => "Damage",
            Role::Support => "Support",
            Role::Open => "6v6",
        }
    }
}

/// A competitive rank on PC for one role, as the profile shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CareerRank {
    pub role: Role,
    /// "emerald": the division's name as OverFast gives it.
    // Kept before Champion was read right: "ultimate" reads as Champion.
    #[serde(deserialize_with = "kept_division")]
    pub division: String,
    /// 1 is the division's best, 5 its lowest.
    pub tier: i64,
    #[serde(deserialize_with = "link::kept")]
    pub icon: String,
}

impl CareerRank {
    /// The divisions, lowest first. OverFast names Champion "ultimate"; a division not listed is no rank (no arrow,
    /// move or peak).
    pub const DIVISIONS: [&'static str; 9] = [
        "bronze",
        "silver",
        "gold",
        "platinum",
        "emerald",
        "diamond",
        "master",
        "grandmaster",
        "champion",
    ];

    pub fn new(role: Role, division: &str, tier: i64, icon: &str) -> Self {
        Self {
            role,
            division: division.to_string(),
            tier,
            icon: icon.to_string(),
        }
    }

    /// The division as it is kept; none for one that isn't known.
    pub fn division(name: &str) -> Option<&'static str> {
        let known = if name == "ultimate" { "champion" } else { name };
        Self::DIVISIONS.into_iter().find(|listed| *listed == known)
    }

    /// The division's place among them, lowest first; -1 for one that isn't known.
    fn division_place(&self) -> i64 {
        let found = Self::DIVISIONS.iter().position(|d| *d == self.division);
        found.map_or(-1, |index| index as i64)
    }

    /// Higher is better: the division, then the tier within it.
    pub fn standing(&self) -> i64 {
        (self.division_place() * 10).saturating_add(6i64.saturating_sub(self.tier))
    }

    /// "Emerald 1".
    pub fn name(&self) -> String {
        format!("{} {}", Self::division_name(&self.division), self.tier)
    }

    /// "Emerald" (Swift: the static `name`).
    pub fn division_name(division: &str) -> String {
        let known = match division {
            "bronze" => "Bronze",
            "silver" => "Silver",
            "gold" => "Gold",
            "platinum" => "Platinum",
            "emerald" => "Emerald",
            "diamond" => "Diamond",
            "master" => "Master",
            "grandmaster" => "Grandmaster",
            "champion" => "Champion",
            _ => return capitalized(division),
        };
        known.to_string()
    }

    /// "Tank: Emerald 1".
    pub fn label(&self) -> String {
        self.label_with(&self.name())
    }

    /// The same with other words after the role ("Tank: up to Emerald 1").
    pub fn label_with(&self, words: &str) -> String {
        // One phrase per role, so a role's name never shares a key with the same word elsewhere.
        let phrase = match self.role {
            Role::Tank => "Tank: {0}",
            Role::Damage => "Damage: {0}",
            Role::Support => "Support: {0}",
            // The career page's fourth row, which the game plays as 6v6.
            Role::Open => "6v6: {0}",
        };
        text(phrase, &[words])
    }
}

fn kept_division<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let name = String::deserialize(deserializer)?;
    Ok(match CareerRank::division(&name) {
        Some(known) if known != name => known.to_string(),
        _ => name,
    })
}

/// Divisions between two ranks (Gold 1 to Platinum 5 is one, Gold 3 to Gold 1 is two); positive is up.
/// A stand-in for CareerHistory.swift's `steps(from:)`, which `LastSession::ranks` needs and the history's own
/// module ports.
fn steps(new: &CareerRank, old: &CareerRank) -> i64 {
    let place = |rank: &CareerRank| {
        (rank.division_place() * 5).saturating_add(5i64.saturating_sub(rank.tier))
    };
    place(new).saturating_sub(place(old))
}

/// Games, as the profile counts them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    pub played: i64,
    pub won: i64,
    pub lost: i64,
}

impl Tally {
    pub fn new(played: i64, won: i64, lost: i64) -> Self {
        Self { played, won, lost }
    }

    /// Games neither won nor lost (Overwatch's draws): what's played beyond the two.
    pub fn drawn(&self) -> i64 {
        self.played
            .saturating_sub(self.won)
            .saturating_sub(self.lost)
            .max(0)
    }

    /// "Comp 2–1", or "Comp 2–1–1" with a draw, so the record adds up to the games played (and to its win rate).
    pub fn comp(&self) -> String {
        self.record("Comp {0}–{1}", "Comp {0}–{1}–{2}")
    }

    pub fn quick(&self) -> String {
        self.record("QP {0}–{1}", "QP {0}–{1}–{2}")
    }

    /// Competitive that is all 6v6, as the rank says it ("6v6 Emerald 1").
    pub fn sixes(&self) -> String {
        self.record("6v6 {0}–{1}", "6v6 {0}–{1}–{2}")
    }

    fn record(&self, plain: &str, with_draws: &str) -> String {
        let (won, lost, drawn) = (self.won.to_string(), self.lost.to_string(), self.drawn());
        if drawn > 0 {
            text(with_draws, &[&won, &lost, &drawn.to_string()])
        } else {
            text(plain, &[&won, &lost])
        }
    }
}

/// One mode's totals on the profile (all heroes), each hero's time played, and its best games.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeStats {
    pub games: Tally,
    pub heroes: BTreeMap<String, i64>,
    pub eliminations: i64,
    pub deaths: i64,
    pub damage: i64,
    pub healing: i64,
    /// The profile's "best in a game" records ("eliminations_most_in_game": 46).
    pub bests: BTreeMap<String, i64>,
    /// Each hero's games, for its win rate; none in what an older version kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero_games: Option<BTreeMap<String, Tally>>,
    /// Each hero's damage and healing (Cardboard Support); none in what an older version kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero_damage: Option<BTreeMap<String, i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero_healing: Option<BTreeMap<String, i64>>,
}

/// Who the player is in the game: what the profile's header shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CareerIdentity {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endorsement: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "link::kept_or_none"
    )]
    pub avatar: Option<String>,
    /// The name card's picture (read, though the card doesn't show it).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "link::kept_or_none"
    )]
    pub namecard: Option<String>,
}

/// A hero as OverFast lists them: name, portrait and role.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CareerHero {
    pub name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "link::kept_or_none"
    )]
    pub portrait: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
}

impl CareerHero {
    /// Heroes Blizzard renamed: the old key reads as the new one, so its hours stay one hero's.
    pub const RENAMED: [(&'static str, &'static str); 1] = [("mccree", "cassidy")];

    pub fn current(key: &str) -> &str {
        let renamed = Self::RENAMED.iter().find(|(old, _)| *old == key);
        renamed.map_or(key, |(_, new)| new)
    }

    /// A hero's name before OverFast's list has it: "junker-queen" is "Junker Queen".
    pub fn name(key: &str) -> String {
        let words: Vec<String> = key
            .split('-')
            .filter(|word| !word.is_empty())
            .map(capitalized)
            .collect();
        words.join(" ")
    }
}

/// A record beaten in the last session ("eliminations_most_in_game" is now 46).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CareerBest {
    pub key: String,
    pub value: i64,
}

impl CareerBest {
    /// The records the card tells, in the order it prefers them.
    /// Damage is damage to heroes; all damage (barriers too) only on a profile without it.
    pub const TOLD: [&'static str; 8] = [
        "eliminations_most_in_game",
        HERO_DAMAGE_BEST,
        ALL_DAMAGE_BEST,
        "healing_done_most_in_game",
        "final_blows_most_in_game",
        "solo_kills_most_in_game",
        "kill_streak_best",
        "multikill_best",
    ];
}

const HERO_DAMAGE_BEST: &str = "hero_damage_done_most_in_game";
const ALL_DAMAGE_BEST: &str = "all_damage_done_most_in_game";

/// What changed on the profile since it was last looked at: the session (or sessions) before this one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastSession {
    pub competitive: Tally,
    pub quickplay: Tally,
    /// Matches the log saw beyond these two modes (Arcade, custom games); none when it wasn't followed throughout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<i64>,
    /// The hero played longest (OverFast's key, "soldier-76"), and the role of Competitive's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    pub eliminations: i64,
    pub deaths: i64,
    pub damage: i64,
    pub healing: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best: Option<CareerBest>,
    /// A rank that moved, and which way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank: Option<CareerRank>,
    pub promoted: bool,
}

impl LastSession {
    pub fn played(&self) -> i64 {
        self.competitive
            .played
            .saturating_add(self.quickplay.played)
            .saturating_add(self.other.unwrap_or(0))
    }

    /// The difference between two looks, with the log's matches between them; none when nothing was played.
    /// Competitive starts over at a season (`new_season`, or fewer games), though its bests are still compared with
    /// the highest ever read (`bests`).
    pub fn between(
        before: &Modes,
        after: &Modes,
        heroes: &Heroes,
        matches: Option<i64>,
        new_season: bool,
        bests: Option<&BTreeMap<String, i64>>,
    ) -> Option<LastSession> {
        let (kept_comp, new_comp) = (before.get(COMPETITIVE)?, after.get(COMPETITIVE)?);
        let (old_quick, new_quick) = (before.get(QUICKPLAY)?, after.get(QUICKPLAY)?);
        let started_over;
        let old_comp = if new_season || new_comp.games.played < kept_comp.games.played {
            started_over = ModeStats {
                bests: kept_comp.bests.clone(),
                ..ModeStats::default()
            };
            &started_over
        } else {
            kept_comp
        };
        let mut session = LastSession {
            competitive: change(old_comp.games, new_comp.games),
            quickplay: change(old_quick.games, new_quick.games),
            ..LastSession::default()
        };
        // The log's matches beyond these modes; a count lower than theirs means it missed some, and tells nothing.
        let told = session
            .competitive
            .played
            .saturating_add(session.quickplay.played);
        session.other = matches.filter(|seen| *seen >= told).map(|seen| seen - told);
        if session.played() <= 0 {
            return None;
        }
        let both = together(&new_quick.heroes, &new_comp.heroes);
        let both_before = together(&old_quick.heroes, &old_comp.heroes);
        let hero = most(both.iter().map(|(key, value)| (*key, *value)), |key| {
            both_before.get(key).copied()
        });
        session.hero = hero.map(str::to_string);
        let ranked = most(
            new_comp.heroes.iter().map(|(key, value)| (&**key, *value)),
            |key| old_comp.heroes.get(key).copied(),
        );
        session.role = ranked.and_then(|key| heroes.get(key)?.role);
        let modes = [(old_comp, new_comp), (old_quick, new_quick)];
        for (old, new) in modes {
            let add = |sum: &mut i64, new: i64, old: i64| {
                *sum = sum.saturating_add(new.saturating_sub(old).max(0));
            };
            add(
                &mut session.eliminations,
                new.eliminations,
                old.eliminations,
            );
            add(&mut session.deaths, new.deaths, old.deaths);
            add(&mut session.damage, new.damage, old.damage);
            add(&mut session.healing, new.healing, old.healing);
        }
        // A record beaten in either mode: the first the card prefers, at its new value.
        session.best = CareerBest::TOLD.into_iter().find_map(|key| {
            let ever = bests.and_then(|kept| kept.get(key)).copied().unwrap_or(0);
            let beaten = modes.into_iter().filter_map(|(old, new)| {
                if key == ALL_DAMAGE_BEST && new.bests.contains_key(HERO_DAMAGE_BEST) {
                    return None;
                }
                let (value, was) = (*new.bests.get(key)?, *old.bests.get(key)?);
                (was > 0 && value > was.max(ever)).then_some(value)
            });
            let value = beaten.max()?;
            let key = key.to_string();
            Some(CareerBest { key, value })
        });
        Some(session)
    }

    /// The rank the session told: the best move up, in divisions (the first of two alike); none when every role
    /// fell or at a new season.
    pub fn ranks(&mut self, before: &[CareerRank], after: &[CareerRank]) {
        let mut moved: Option<(&CareerRank, i64)> = None;
        for new in after {
            let Some(old) = before.iter().find(|old| old.role == new.role) else {
                continue;
            };
            let up = steps(new, old);
            if up > 0 && moved.is_none_or(|(_, most)| most < up) {
                moved = Some((new, up));
            }
        }
        self.rank = moved.map(|(rank, _)| rank.clone());
        self.promoted = moved.is_some();
    }

    /// "Comp 2–1 · QP 1–0 · 1 other": short, as Discord cuts Line 2 at about 30 characters.
    pub fn summary(&self) -> String {
        self.summary_as(false)
    }

    /// The same, its Competitive as 6v6 when that's all the player's Competitive is.
    pub fn summary_as(&self, sixes: bool) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(3);
        if self.competitive.played > 0 {
            parts.push(if sixes {
                self.competitive.sixes()
            } else {
                self.competitive.comp()
            });
        }
        if self.quickplay.played > 0 {
            parts.push(self.quickplay.quick());
        }
        if parts.is_empty() {
            let played = self.played();
            return if played == 1 {
                text("1 match", &[])
            } else {
                text("{0} matches", &[&played.to_string()])
            };
        }
        if let Some(other) = self.other.filter(|other| *other > 0) {
            parts.push(text("{0} other", &[&other.to_string()]));
        }
        parts.join(" · ")
    }

    /// "38 eliminations, 9 deaths, 14,032 healing" (healing or damage, whichever there was more of).
    pub fn stats(&self) -> Option<String> {
        let all = [self.eliminations, self.deaths, self.damage, self.healing];
        if all.into_iter().fold(0i64, i64::saturating_add) <= 0 {
            return None;
        }
        let kills = if self.eliminations == 1 {
            text("1 elimination", &[])
        } else {
            text("{0} eliminations", &[&grouped(self.eliminations)])
        };
        let died = if self.deaths == 1 {
            text("1 death", &[])
        } else {
            text("{0} deaths", &[&grouped(self.deaths)])
        };
        let most = if self.healing > self.damage {
            text("{0} healing", &[&grouped(self.healing)])
        } else {
            text("{0} damage", &[&grouped(self.damage)])
        };
        Some(text("{0}, {1}, {2}", &[&kills, &died, &most]))
    }
}

fn change(old: Tally, new: Tally) -> Tally {
    let gain = |new: i64, old: i64| new.saturating_sub(old).max(0);
    Tally::new(
        gain(new.played, old.played),
        gain(new.won, old.won),
        gain(new.lost, old.lost),
    )
}

/// Each hero's time over two modes, by name.
fn together<'a>(
    one: &'a BTreeMap<String, i64>,
    other: &'a BTreeMap<String, i64>,
) -> BTreeMap<&'a str, i64> {
    let mut both: BTreeMap<&str, i64> = one.iter().map(|(key, value)| (&**key, *value)).collect();
    for (key, value) in other {
        let sum = both.entry(key).or_insert(0);
        *sum = sum.saturating_add(*value);
    }
    both
}

/// The key that grew most (the first by name when two grew alike). `new` comes in the order of its names.
fn most<'a>(
    new: impl Iterator<Item = (&'a str, i64)>,
    old: impl Fn(&str) -> Option<i64>,
) -> Option<&'a str> {
    let mut best: Option<(&str, i64)> = None;
    for (key, value) in new {
        let gain = value.saturating_sub(old(key).unwrap_or(0));
        if gain > 0 && gain > best.map_or(0, |(_, most)| most) {
            best = Some((key, gain));
        }
    }
    best.map(|(key, _)| key)
}

/// What the card shows from the profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CareerCard {
    pub identity: Option<CareerIdentity>,
    pub ranks: Vec<CareerRank>,
    pub season: Option<i64>,
    pub last: Option<LastSession>,
    /// The last session's hero, as OverFast lists them.
    pub hero: Option<CareerHero>,
    /// The player's career page on Blizzard's site, for the card's button.
    pub page: Option<String>,
    /// The totals by mode (all time: records, bests, each hero's time and games), and OverFast's hero list.
    pub totals: Modes,
    pub heroes: Heroes,
    /// The highest bests ever read (a new season's totals start their own over).
    pub bests: BTreeMap<String, i64>,
}

impl CareerCard {
    /// The rank shown: the role whose rank the session moved, then the role its Competitive games were in, then the
    /// best one (the first of two alike).
    pub fn rank(&self) -> Option<&CareerRank> {
        let of = |role: Role| self.ranks.iter().find(|rank| rank.role == role);
        let last = self.last.as_ref();
        let moved = last.and_then(|last| last.rank.as_ref());
        if let Some(rank) = moved.and_then(|moved| of(moved.role)) {
            return Some(rank);
        }
        let played = last.filter(|last| last.competitive.played > 0);
        if let Some(rank) = played.and_then(|last| of(last.role?)) {
            return Some(rank);
        }
        let mut best: Option<&CareerRank> = None;
        for rank in &self.ranks {
            if best.is_none_or(|best| best.standing() < rank.standing()) {
                best = Some(rank);
            }
        }
        best
    }
}

/// Each word's first letter large and the rest small, as Swift's `capitalized` writes a key ("novel" is "Novel").
fn capitalized(word: &str) -> String {
    let mut written = String::with_capacity(word.len());
    let mut starts = true;
    for c in word.chars() {
        if starts {
            written.extend(c.to_uppercase());
        } else {
            written.extend(c.to_lowercase());
        }
        starts = c.is_whitespace();
    }
    written
}

/// A number as the card writes it, in English: "14,032".
fn grouped(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut written = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if value < 0 {
        written.push('-');
    }
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            written.push(',');
        }
        written.push(digit);
    }
    written
}

/// Links (Swift: URL) are kept as text. Swift reads any text as one, but none at all.
mod link {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer};

    pub fn kept<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
        let link = String::deserialize(deserializer)?;
        if link.is_empty() {
            return Err(D::Error::custom("not a link"));
        }
        Ok(link)
    }

    pub fn kept_or_none<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<String>, D::Error> {
        match Option::<String>::deserialize(deserializer)? {
            Some(link) if link.is_empty() => Err(D::Error::custom("not a link")),
            link => Ok(link),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ICON: &str = "https://x/r.png";

    fn rank(role: Role, division: &str, tier: i64) -> CareerRank {
        CareerRank::new(role, division, tier, ICON)
    }
    fn times(entries: &[(&str, i64)]) -> BTreeMap<String, i64> {
        let named = entries.iter().map(|(key, value)| (key.to_string(), *value));
        named.collect()
    }
    fn modes(competitive: ModeStats, quickplay: ModeStats) -> Modes {
        Modes::from([
            (COMPETITIVE.to_string(), competitive),
            (QUICKPLAY.to_string(), quickplay),
        ])
    }
    fn heroes() -> Heroes {
        let hero = |name: &str, role| CareerHero {
            name: name.to_string(),
            portrait: Some(format!("https://x/{}.png", name.to_lowercase())),
            role: Some(role),
        };
        Heroes::from([
            ("ana".to_string(), hero("Ana", Role::Support)),
            ("reinhardt".to_string(), hero("Reinhardt", Role::Tank)),
            ("juno".to_string(), hero("Juno", Role::Support)),
        ])
    }
    /// Swift's `LastSession.between` with its defaults.
    fn between(before: &Modes, after: &Modes) -> Option<LastSession> {
        LastSession::between(before, after, &Heroes::new(), None, false, None)
    }
    fn before() -> Modes {
        modes(
            ModeStats {
                games: Tally::new(96, 46, 50),
                heroes: times(&[("ana", 10000), ("reinhardt", 5000)]),
                eliminations: 1700,
                deaths: 580,
                damage: 700_000,
                healing: 590_000,
                bests: times(&[
                    ("eliminations_most_in_game", 40),
                    ("healing_done_most_in_game", 16000),
                ]),
                ..ModeStats::default()
            },
            ModeStats {
                games: Tally::new(500, 250, 250),
                heroes: times(&[("juno", 40000)]),
                eliminations: 9000,
                deaths: 3000,
                damage: 900_000,
                healing: 800_000,
                ..ModeStats::default()
            },
        )
    }
    /// Two Competitive games on Reinhardt and a Quick Play one on Juno, a record beaten.
    fn after() -> Modes {
        modes(
            ModeStats {
                games: Tally::new(98, 47, 51),
                heroes: times(&[("ana", 10100), ("reinhardt", 6200)]),
                eliminations: 1730,
                deaths: 590,
                damage: 715_000,
                healing: 590_500,
                bests: times(&[
                    ("eliminations_most_in_game", 40),
                    ("healing_done_most_in_game", 17000),
                ]),
                ..ModeStats::default()
            },
            ModeStats {
                games: Tally::new(501, 251, 250),
                heroes: times(&[("juno", 40900)]),
                eliminations: 9012,
                deaths: 3004,
                damage: 901_000,
                healing: 806_000,
                ..ModeStats::default()
            },
        )
    }
    fn comp(modes: &mut Modes) -> &mut ModeStats {
        modes.get_mut(COMPETITIVE).unwrap()
    }
    fn best(key: &str, value: i64) -> Option<CareerBest> {
        let key = key.to_string();
        Some(CareerBest { key, value })
    }

    // Swift: CareerProfileTests.lastSession.

    #[test]
    fn a_new_damage_best_is_damage_to_heroes() {
        // All damage (barriers too) only on a profile without it.
        let mut damaged = before();
        let bests = &mut comp(&mut damaged).bests;
        bests.insert(HERO_DAMAGE_BEST.into(), 20000);
        bests.insert(ALL_DAMAGE_BEST.into(), 30000);
        let mut beat = damaged.clone();
        comp(&mut beat).games.played += 1;
        comp(&mut beat).bests.insert(ALL_DAMAGE_BEST.into(), 40000);
        let session = between(&damaged, &beat).unwrap();
        assert_eq!(session.best, None, "barrier damage alone is no new best");
        comp(&mut beat).bests.insert(HERO_DAMAGE_BEST.into(), 25000);
        let session = between(&damaged, &beat).unwrap();
        assert_eq!(session.best, best(HERO_DAMAGE_BEST, 25000));
        let mut all_only = before();
        comp(&mut all_only)
            .bests
            .insert(ALL_DAMAGE_BEST.into(), 30000);
        let mut all_beat = all_only.clone();
        comp(&mut all_beat).games.played += 1;
        comp(&mut all_beat)
            .bests
            .insert(ALL_DAMAGE_BEST.into(), 40000);
        let session = between(&all_only, &all_beat).unwrap();
        assert_eq!(session.best, best(ALL_DAMAGE_BEST, 40000));
    }

    #[test]
    fn nothing_played_is_no_session() {
        let (before, same) = (before(), before());
        assert_eq!(between(&before, &same), None);
        assert_eq!(between(&Modes::new(), &same), None);
        // Unless the log saw matches outside the two modes.
        let seen = LastSession::between(&before, &same, &Heroes::new(), Some(2), false, None);
        let other = LastSession {
            other: Some(2),
            ..LastSession::default()
        };
        assert_eq!(seen, Some(other));
    }

    #[test]
    fn the_session_between_two_looks() {
        let (before, after, heroes) = (before(), after(), heroes());
        // The log saw four matches.
        let session = LastSession::between(&before, &after, &heroes, Some(4), false, None).unwrap();
        assert_eq!(session.competitive, Tally::new(2, 1, 1));
        assert_eq!(session.quickplay, Tally::new(1, 1, 0));
        assert_eq!((session.other, session.played()), (Some(1), 4));
        // The hero played longest over both modes; the role of Competitive's.
        assert_eq!(session.hero.as_deref(), Some("reinhardt"));
        assert_eq!(session.role, Some(Role::Tank));
        assert_eq!((session.eliminations, session.deaths), (42, 14));
        assert_eq!((session.damage, session.healing), (16000, 6500));
        assert_eq!(session.best, best("healing_done_most_in_game", 17000));
        // A log that saw fewer matches than the profile missed some: it tells nothing about other modes.
        let fewer = LastSession::between(&before, &after, &heroes, Some(2), false, None).unwrap();
        assert_eq!(fewer.other, None);
        let unseen = LastSession::between(&before, &after, &heroes, None, false, None).unwrap();
        assert_eq!(unseen.other, None);
    }

    #[test]
    fn the_best_move_up_is_the_rank_told() {
        let mut moved =
            LastSession::between(&before(), &after(), &heroes(), Some(4), false, None).unwrap();
        // Tank up one over 6v6 down two; a role with no rank before moves nothing.
        moved.ranks(
            &[rank(Role::Tank, "gold", 1), rank(Role::Open, "gold", 2)],
            &[
                rank(Role::Tank, "platinum", 5),
                rank(Role::Open, "gold", 4),
                rank(Role::Support, "gold", 1),
            ],
        );
        assert_eq!(moved.rank.as_ref().map(|rank| rank.role), Some(Role::Tank));
        assert!(moved.promoted);
        // None when every role fell.
        moved.ranks(
            &[rank(Role::Open, "gold", 2)],
            &[rank(Role::Open, "gold", 4)],
        );
        assert_eq!((moved.rank.clone(), moved.promoted), (None, false));
        moved.ranks(&[], &[rank(Role::Open, "gold", 4)]);
        assert_eq!(moved.rank, None);
        // The move that's most in divisions: Gold 3 to Gold 1 (two) over Gold 1 to Platinum 5 (one).
        moved.ranks(
            &[rank(Role::Tank, "gold", 1), rank(Role::Support, "gold", 3)],
            &[
                rank(Role::Tank, "platinum", 5),
                rank(Role::Support, "gold", 1),
            ],
        );
        assert_eq!(
            moved.rank.as_ref().map(|rank| rank.role),
            Some(Role::Support)
        );
        assert!(moved.promoted);
    }

    #[test]
    fn two_moves_alike_tell_the_first() {
        let mut session = LastSession::default();
        session.ranks(
            &[rank(Role::Tank, "gold", 2), rank(Role::Support, "gold", 2)],
            &[rank(Role::Support, "gold", 1), rank(Role::Tank, "gold", 1)],
        );
        assert_eq!(session.rank, Some(rank(Role::Support, "gold", 1)));
    }

    #[test]
    fn a_new_season_starts_competitive_over() {
        // All of its totals are the session's, though its records are still the old ones to beat. Fewer games than
        // before tell it too.
        let (before, heroes) = (before(), heroes());
        let mut reset = after();
        *comp(&mut reset) = ModeStats {
            games: Tally::new(2, 1, 1),
            heroes: times(&[("reinhardt", 1200)]),
            eliminations: 30,
            deaths: 10,
            damage: 15000,
            healing: 500,
            bests: times(&[
                ("eliminations_most_in_game", 35),
                ("healing_done_most_in_game", 17000),
            ]),
            ..ModeStats::default()
        };
        for new_season in [true, false] {
            let season =
                LastSession::between(&before, &reset, &heroes, None, new_season, None).unwrap();
            assert_eq!(season.competitive, Tally::new(2, 1, 1));
            assert_eq!(season.hero.as_deref(), Some("reinhardt"));
            assert_eq!((season.eliminations, season.deaths), (42, 14));
            assert_eq!((season.damage, season.healing), (16000, 6500));
            assert_eq!(season.best, best("healing_done_most_in_game", 17000));
        }
    }

    #[test]
    fn a_best_below_the_highest_ever_read_is_no_news() {
        let (before, after) = (before(), after());
        let ever = times(&[("healing_done_most_in_game", 17000)]);
        let session =
            LastSession::between(&before, &after, &Heroes::new(), None, false, Some(&ever));
        assert_eq!(session.unwrap().best, None);
        let ever = times(&[("healing_done_most_in_game", 16999)]);
        let session =
            LastSession::between(&before, &after, &Heroes::new(), None, false, Some(&ever));
        assert_eq!(
            session.unwrap().best,
            best("healing_done_most_in_game", 17000)
        );
    }

    #[test]
    fn two_heroes_that_grew_alike_tell_the_first_by_name() {
        let before = modes(ModeStats::default(), ModeStats::default());
        let mut after = before.clone();
        comp(&mut after).games.played = 1;
        comp(&mut after).heroes = times(&[("juno", 600), ("ana", 600), ("zarya", 0)]);
        let session = between(&before, &after).unwrap();
        assert_eq!(session.hero.as_deref(), Some("ana"));
        assert_eq!(session.role, None, "a hero the list doesn't have");
    }

    // Swift: CareerProfileTests.cardText.

    #[test]
    fn a_rank_in_words() {
        let tank = rank(Role::Tank, "emerald", 1);
        let support = rank(Role::Support, "gold", 3);
        assert_eq!(tank.label(), "Tank: Emerald 1");
        assert_eq!(rank(Role::Open, "novel", 2).label(), "6v6: Novel 2");
        assert!(tank.standing() > support.standing());
        assert!(rank(Role::Damage, "gold", 1).standing() > support.standing());
        assert_eq!(tank.name(), "Emerald 1");
        assert_eq!(tank.label_with("up to Emerald 1"), "Tank: up to Emerald 1");
        assert_eq!(
            rank(Role::Damage, "grandmaster", 5).label(),
            "Damage: Grandmaster 5"
        );
        assert_eq!(
            rank(Role::Support, "champion", 2).label(),
            "Support: Champion 2"
        );
        let labels = Role::ALL.map(Role::label);
        assert_eq!(labels, ["Tank", "Damage", "Support", "6v6"]);
    }

    #[test]
    fn the_rank_the_card_shows() {
        let tank = rank(Role::Tank, "emerald", 1);
        let support = rank(Role::Support, "gold", 3);
        let card = |last: Option<LastSession>| CareerCard {
            ranks: vec![support.clone(), tank.clone()],
            last,
            ..CareerCard::default()
        };
        // The role of the last session's competitive games, or else the best.
        assert_eq!(card(None).rank(), Some(&tank));
        let competitive = LastSession {
            competitive: Tally::new(3, 2, 1),
            role: Some(Role::Support),
            ..LastSession::default()
        };
        assert_eq!(card(Some(competitive.clone())).rank(), Some(&support));
        let quickplay = LastSession {
            quickplay: Tally::new(3, 2, 1),
            role: Some(Role::Support),
            ..LastSession::default()
        };
        assert_eq!(card(Some(quickplay)).rank(), Some(&tank));
        assert_eq!(CareerCard::default().rank(), None);
        // The role whose rank the session moved comes first, as the profile has it now.
        let moved = LastSession {
            rank: Some(rank(Role::Support, "gold", 4)),
            ..competitive
        };
        assert_eq!(card(Some(moved)).rank(), Some(&support));
        // Two ranks alike: the first.
        let alike = CareerCard {
            ranks: vec![rank(Role::Damage, "gold", 1), rank(Role::Open, "gold", 1)],
            ..CareerCard::default()
        };
        assert_eq!(alike.rank().map(|rank| rank.role), Some(Role::Damage));
    }

    #[test]
    fn the_sessions_words() {
        let session = LastSession {
            competitive: Tally::new(3, 2, 1),
            quickplay: Tally::new(1, 1, 0),
            other: Some(1),
            ..LastSession::default()
        };
        assert_eq!(session.summary(), "Comp 2–1 · QP 1–0 · 1 other");
        assert_eq!(session.summary_as(true), "6v6 2–1 · QP 1–0 · 1 other");
        let lost = LastSession {
            competitive: Tally::new(1, 0, 1),
            ..LastSession::default()
        };
        assert_eq!(lost.summary(), "Comp 0–1");
        let other = |count| LastSession {
            other: Some(count),
            ..LastSession::default()
        };
        assert_eq!(other(3).summary(), "3 matches");
        assert_eq!(other(1).summary(), "1 match");
        let healed = LastSession {
            competitive: Tally::new(1, 0, 0),
            eliminations: 38,
            deaths: 9,
            damage: 4000,
            healing: 14032,
            ..LastSession::default()
        };
        assert_eq!(
            healed.stats().as_deref(),
            Some("38 eliminations, 9 deaths, 14,032 healing")
        );
        let hit = LastSession {
            competitive: Tally::new(1, 0, 0),
            eliminations: 20,
            deaths: 5,
            damage: 12500,
            healing: 0,
            ..LastSession::default()
        };
        assert_eq!(
            hit.stats().as_deref(),
            Some("20 eliminations, 5 deaths, 12,500 damage")
        );
        assert_eq!(other(1).stats(), None);
        // Swift: DiscordCardTests' two (one of each, and none).
        let once = LastSession {
            eliminations: 1,
            deaths: 1,
            damage: 900,
            ..LastSession::default()
        };
        assert_eq!(
            once.stats().as_deref(),
            Some("1 elimination, 1 death, 900 damage")
        );
        let none = LastSession {
            eliminations: 3,
            deaths: 0,
            healing: 5,
            ..LastSession::default()
        };
        assert_eq!(
            none.stats().as_deref(),
            Some("3 eliminations, 0 deaths, 5 healing")
        );
    }

    #[test]
    fn a_record_with_draws_adds_up() {
        let drawn = Tally::new(4, 2, 1);
        assert_eq!(drawn.drawn(), 1);
        assert_eq!(drawn.comp(), "Comp 2–1–1");
        assert_eq!(drawn.quick(), "QP 2–1–1");
        assert_eq!(drawn.sixes(), "6v6 2–1–1");
        let plain = Tally::new(3, 2, 1);
        assert_eq!(
            (plain.comp(), plain.quick(), plain.sixes()),
            ("Comp 2–1".into(), "QP 2–1".into(), "6v6 2–1".into())
        );
        assert_eq!(Tally::new(1, 2, 3).drawn(), 0);
        // Swift: DiscordCardTests.
        assert_eq!(Tally::new(3, 1, 1).sixes(), "6v6 1–1–1");
    }

    #[test]
    fn numbers_as_the_card_writes_them() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(grouped(-14032), "-14,032");
        assert_eq!(grouped(i64::MIN), "-9,223,372,036,854,775,808");
    }

    #[test]
    fn a_hero_by_its_key() {
        assert_eq!(CareerHero::current("mccree"), "cassidy");
        assert_eq!(CareerHero::current("ana"), "ana");
        assert_eq!(CareerHero::name("junker-queen"), "Junker Queen");
        assert_eq!(CareerHero::name("soldier-76"), "Soldier 76");
        assert_eq!(CareerHero::name("ana"), "Ana");
        assert_eq!(CareerHero::name("-wrecking--BALL-"), "Wrecking Ball");
    }

    // Swift: the saved shapes (CareerProfileTests.answers' old Champion, and what Codable writes).

    #[test]
    fn a_rank_kept_before_champion_was_read_right() {
        let kept =
            json!({"role": "tank", "division": "ultimate", "tier": 2, "icon": "https://x/r.png"});
        let old_champion: CareerRank = serde_json::from_value(kept).unwrap();
        assert_eq!(old_champion.division, "champion");
        assert!(old_champion.standing() > rank(Role::Tank, "grandmaster", 1).standing());
        // A division this version doesn't know is kept as it was.
        let kept =
            json!({"role": "open", "division": "mythic", "tier": 1, "icon": "https://x/r.png"});
        let unknown: CareerRank = serde_json::from_value(kept).unwrap();
        assert_eq!(
            (unknown.division.as_str(), unknown.standing()),
            ("mythic", -5)
        );
    }

    #[test]
    fn divisions_by_name() {
        assert_eq!(CareerRank::division("ultimate"), Some("champion"));
        assert_eq!(CareerRank::division("gold"), Some("gold"));
        assert_eq!(CareerRank::division("mythic"), None);
        assert_eq!(CareerRank::division("Gold"), None);
        assert_eq!(Role::from_raw("open"), Some(Role::Open));
        assert_eq!(Role::from_raw("Tank"), None);
        assert_eq!(
            Role::ALL.map(Role::raw),
            ["tank", "damage", "support", "open"]
        );
    }

    #[test]
    fn saved_as_swift_saves_it() {
        let session = LastSession {
            competitive: Tally::new(2, 1, 1),
            hero: Some("ana".into()),
            role: Some(Role::Support),
            best: best("kill_streak_best", 12),
            rank: Some(rank(Role::Open, "gold", 2)),
            promoted: true,
            ..LastSession::default()
        };
        let written = serde_json::to_value(&session).unwrap();
        let expected = json!({
            "competitive": {"played": 2, "won": 1, "lost": 1},
            "quickplay": {"played": 0, "won": 0, "lost": 0},
            "hero": "ana", "role": "support",
            "eliminations": 0, "deaths": 0, "damage": 0, "healing": 0,
            "best": {"key": "kill_streak_best", "value": 12},
            "rank": {"role": "open", "division": "gold", "tier": 2, "icon": "https://x/r.png"},
            "promoted": true
        });
        assert_eq!(written, expected);
        assert_eq!(
            serde_json::from_value::<LastSession>(written).unwrap(),
            session
        );

        let stats = ModeStats {
            games: Tally::new(3, 2, 1),
            heroes: times(&[("ana", 600)]),
            hero_games: Some(BTreeMap::from([("ana".to_string(), Tally::new(3, 2, 1))])),
            hero_damage: Some(times(&[("ana", 900)])),
            hero_healing: Some(BTreeMap::new()),
            ..ModeStats::default()
        };
        let written = serde_json::to_value(&stats).unwrap();
        let expected = json!({
            "games": {"played": 3, "won": 2, "lost": 1}, "heroes": {"ana": 600},
            "eliminations": 0, "deaths": 0, "damage": 0, "healing": 0, "bests": {},
            "heroGames": {"ana": {"played": 3, "won": 2, "lost": 1}},
            "heroDamage": {"ana": 900}, "heroHealing": {}
        });
        assert_eq!(written, expected);
        assert_eq!(serde_json::from_value::<ModeStats>(written).unwrap(), stats);

        let identity = CareerIdentity {
            name: "Player".into(),
            endorsement: Some(4),
            avatar: Some("https://x/avatar.png".into()),
            ..CareerIdentity::default()
        };
        let written = serde_json::to_value(&identity).unwrap();
        let expected =
            json!({"name": "Player", "endorsement": 4, "avatar": "https://x/avatar.png"});
        assert_eq!(written, expected);
        let hero = CareerHero {
            name: "Ana".into(),
            portrait: None,
            role: Some(Role::Support),
        };
        let written = serde_json::to_value(&hero).unwrap();
        assert_eq!(written, json!({"name": "Ana", "role": "support"}));
    }

    #[test]
    fn what_an_older_or_newer_version_kept_still_reads() {
        // What an older version kept: no hero games; a newer one's fields are skipped; an empty one may be null.
        let kept = json!({
            "games": {"played": 1, "won": 1, "lost": 0, "later": true}, "heroes": {}, "later": [1],
            "eliminations": 1, "deaths": 2, "damage": 3, "healing": 4, "bests": {}, "heroDamage": null
        });
        let stats: ModeStats = serde_json::from_value(kept).unwrap();
        assert_eq!(stats.games, Tally::new(1, 1, 0));
        assert_eq!((stats.hero_games, stats.hero_damage), (None, None));
        // As in Swift, a field that isn't optional must be there, and one of another kind isn't read.
        let unread = |kept: serde_json::Value| serde_json::from_value::<LastSession>(kept).is_err();
        let whole = json!({
            "competitive": {"played": 0, "won": 0, "lost": 0}, "quickplay": {"played": 0, "won": 0, "lost": 0},
            "eliminations": 0, "deaths": 0, "damage": 0, "healing": 0, "promoted": false
        });
        assert!(!unread(whole.clone()));
        for gone in ["competitive", "healing", "promoted"] {
            let mut less = whole.clone();
            less.as_object_mut().unwrap().remove(gone);
            assert!(unread(less), "{gone}");
        }
        let mut odd = whole.clone();
        odd["role"] = json!("flex");
        assert!(unread(odd), "a role that isn't one");
        assert!(serde_json::from_value::<Tally>(json!({"played": 1, "won": 1})).is_err());
        // A link is any text but none; a hero's portrait that is no text isn't read.
        let hero = |portrait: serde_json::Value| {
            serde_json::from_value::<CareerHero>(json!({"name": "Ana", "portrait": portrait}))
        };
        assert_eq!(hero(json!(null)).unwrap().portrait, None);
        assert_eq!(
            hero(json!("http://x/a.png")).unwrap().portrait.as_deref(),
            Some("http://x/a.png")
        );
        assert!(hero(json!("")).is_err() && hero(json!(5)).is_err());
        let no_icon = json!({"role": "tank", "division": "gold", "tier": 2, "icon": ""});
        assert!(serde_json::from_value::<CareerRank>(no_icon).is_err());
        let no_icon = json!({"role": "tank", "division": "gold", "tier": 2});
        assert!(serde_json::from_value::<CareerRank>(no_icon).is_err());
    }

    #[test]
    fn numbers_out_of_all_reason_stop_at_the_largest() {
        let wild = modes(
            ModeStats {
                games: Tally::new(i64::MAX, i64::MAX, i64::MIN),
                heroes: times(&[("ana", i64::MAX)]),
                eliminations: i64::MAX,
                ..ModeStats::default()
            },
            ModeStats {
                games: Tally::new(i64::MAX, 0, 0),
                heroes: times(&[("ana", i64::MAX)]),
                eliminations: i64::MAX,
                ..ModeStats::default()
            },
        );
        let nothing = modes(
            ModeStats {
                eliminations: i64::MIN,
                ..ModeStats::default()
            },
            ModeStats::default(),
        );
        let session = between(&nothing, &wild).unwrap();
        assert_eq!(session.played(), i64::MAX);
        assert_eq!(session.eliminations, i64::MAX);
        assert_eq!(session.hero.as_deref(), Some("ana"));
        assert!(session.stats().is_some() && !session.summary().is_empty());
        assert_eq!(Tally::new(i64::MIN, i64::MAX, 0).drawn(), 0);
        let odd = rank(Role::Tank, "gold", i64::MIN);
        assert_eq!(odd.standing(), i64::MAX);
        let mut moved = LastSession::default();
        moved.ranks(&[rank(Role::Tank, "gold", i64::MAX)], &[odd]);
        assert!(moved.promoted);
    }
}
