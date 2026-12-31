//! OverFast's answers, read (Swift: OverFast), and the addresses it is asked at. The career profile comes through
//! OverFast (github.com/TeKrop/overfast-api), never Blizzard's pages, and only the BattleTag is sent.
//!
//! An answer is read as Swift reads it: a value of another kind than expected is as good as missing, never an error
//! for the whole answer.

use super::battletag::is_blank;
use super::model::{
    CareerHero, CareerIdentity, CareerRank, Heroes, ModeStats, Modes, Role, Tally, COMPETITIVE,
    QUICKPLAY,
};
use crate::http;
use crate::Millis;
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;
use unicode_normalization::UnicodeNormalization;

/// The public OverFast.
pub const STANDARD: &str = "https://overfast-api.tekrop.fr";
/// The most any stat is taken as (a self-hosted OverFast can say anything): far above any player's, and never
/// overflowing when added.
pub const MOST: i64 = 1_000_000_000;

type Object = Map<String, Value>;

/// What `/players/{id}/summary` says. `updated` none means private.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub updated: Option<i64>,
    pub ranks: Vec<CareerRank>,
    pub season: Option<i64>,
    pub identity: Option<CareerIdentity>,
}

/// `/players/{id}/summary`: the profile's time, PC ranks and season, and who the player is.
pub fn summary(data: &[u8]) -> Option<Summary> {
    let json = object(data)?;
    let name = string(json.get("username"));
    let updated = int(json.get("last_updated_at"));
    if name.is_none() && updated.is_none() {
        return None;
    }
    let competitive = json.get("competitive").and_then(Value::as_object);
    let pc = competitive.and_then(|all| all.get("pc")?.as_object());
    let ranks = pc.map_or_else(Vec::new, |pc| {
        let ranked = Role::ALL.into_iter().filter_map(|role| rank(pc, role));
        ranked.collect()
    });
    // The player's title, as the game gives it (already in the profile's language).
    let shown = string(json.get("title")).filter(|title| !title.is_empty());
    let endorsement = json.get("endorsement").and_then(Value::as_object);
    let level = endorsement.and_then(|endorsement| int(endorsement.get("level")));
    let identity = name.map(|name| CareerIdentity {
        name: name.to_string(),
        title: shown.map(str::to_string),
        endorsement: level.filter(|level| (1..=5).contains(level)),
        avatar: secure(json.get("avatar")),
        namecard: secure(json.get("namecard")),
    });
    let season = pc.and_then(|pc| int(pc.get("season")));
    Some(Summary {
        updated,
        ranks,
        season: season.filter(|season| *season > 0),
        identity,
    })
}

/// One role's rank; none without a division that is known, a tier of its five, and an https icon.
fn rank(pc: &Object, role: Role) -> Option<CareerRank> {
    let entry = pc.get(role.raw())?.as_object()?;
    let division = CareerRank::division(string(entry.get("division"))?)?;
    let tier = int(entry.get("tier")).filter(|tier| (1..=5).contains(tier))?;
    let icon = secure(entry.get("rank_icon"))?;
    Some(CareerRank {
        role,
        division: division.to_string(),
        tier,
        icon,
    })
}

/// `/players/{id}`: the PC totals of Quick Play and Competitive, from the career stats.
///
/// The answer is hundreds of kilobytes, and all but a few dozen numbers of it go unused. It is read in one pass:
/// one hero's stats are held at a time, and of everything else only that it is JSON, found by the same reading
/// that would have kept it. So the same answers read, the same are refused, and what is read is the same (the
/// tests hold this against the reading it replaced, `whole::profile`).
pub fn profile(data: &[u8]) -> Option<Modes> {
    let mut json = serde_json::Deserializer::from_slice(unmarked(data));
    let answer = Walk(0).deserialize(&mut json).ok()?;
    json.end().ok()?;
    let Kept::Object(answer) = answer else {
        return None;
    };
    let Kept::Object(stats) = answer.get("stats")? else {
        return None;
    };
    let Kept::Object(pc) = stats.get("pc")? else {
        return None;
    };
    let mut modes = Modes::new();
    for mode in [COMPETITIVE, QUICKPLAY] {
        let career = match pc.get(mode) {
            Some(Kept::Object(played)) => match played.get("career_stats") {
                Some(Kept::Career(career)) => Some(career),
                _ => None,
            },
            _ => None,
        };
        modes.insert(mode.to_string(), mode_stats(career));
    }
    Some(modes)
}

/// The names on the way down to a mode's career stats: the answer's, then each object's below.
const WAY: [&[&str]; 4] = [
    &["stats"],
    &["pc"],
    &[COMPETITIVE, QUICKPLAY],
    &["career_stats"],
];
/// The key the totals over every hero are under.
const ALL: &str = "all-heroes";

/// What is kept of a value on that way.
enum Kept {
    /// Anything that isn't an object, or isn't on the way.
    Other,
    /// An object on the way: its members that lead on, the last of each name (as an object read whole keeps).
    Object(BTreeMap<String, Kept>),
    /// A mode's career stats: what is used of each hero's, by OverFast's key, the last of each.
    Career(Career),
}

type Career = BTreeMap<String, HeroStats>;

/// What is used of one hero's stats, or of all heroes'.
#[derive(Default)]
struct HeroStats {
    game: BTreeMap<String, i64>,
    /// The four below are read for all heroes only.
    best: BTreeMap<String, i64>,
    eliminations: Option<i64>,
    deaths: Option<i64>,
    damage: Option<i64>,
    healing: Option<i64>,
}

impl HeroStats {
    /// From the categories as OverFast lists them under the hero's key.
    fn of(key: &str, categories: &Value) -> Self {
        let all = key == ALL;
        let one = |category: &str, key: &str| value(categories, category, key);
        let over_all = |category: &str, key: &str| one(category, key).filter(|_| all);
        Self {
            game: owned(values(categories, "game")),
            best: if all {
                owned(values(categories, "best"))
            } else {
                BTreeMap::new()
            },
            eliminations: over_all("combat", "eliminations"),
            deaths: over_all("combat", "deaths"),
            damage: one("combat", "hero_damage_done"),
            healing: one("assists", "healing_done"),
        }
    }
}

/// Reads one value: `Walk(depth)` for a value that many objects down the way, `Walk(PAST)` for one off it.
///
/// Every value, on the way or off it, is asked for as "any" value, which is how reading into `Value` asks: the
/// same numbers, texts, names and depths are faults here as there.
struct Walk(usize);

/// Off the way: read past, nothing kept.
const PAST: usize = usize::MAX;

impl<'de> DeserializeSeed<'de> for Walk {
    type Value = Kept;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Kept, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Walk {
    type Value = Kept;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Kept, E> {
        Ok(Kept::Other)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Kept, E> {
        Ok(Kept::Other)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Kept, E> {
        Ok(Kept::Other)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Kept, E> {
        Ok(Kept::Other)
    }

    fn visit_str<E>(self, _: &str) -> Result<Kept, E> {
        Ok(Kept::Other)
    }

    fn visit_unit<E>(self) -> Result<Kept, E> {
        Ok(Kept::Other)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Kept, A::Error> {
        // No list is on the way.
        while list.next_element_seed(Walk(PAST))?.is_some() {}
        Ok(Kept::Other)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut object: A) -> Result<Kept, A::Error> {
        let depth = self.0;
        if let Some(on) = WAY.get(depth) {
            let mut kept = BTreeMap::new();
            while let Some(key) = object.next_key::<String>()? {
                let leads_on = on.contains(&key.as_str());
                let below = if leads_on { depth + 1 } else { PAST };
                let value = object.next_value_seed(Walk(below))?;
                if leads_on {
                    kept.insert(key, value);
                }
            }
            Ok(Kept::Object(kept))
        } else if depth == WAY.len() {
            let mut career = Career::new();
            while let Some(key) = object.next_key::<String>()? {
                // One hero's stats as values, for as long as it takes to pick from them.
                let categories: Value = object.next_value()?;
                let stats = HeroStats::of(&key, &categories);
                career.insert(key, stats);
            }
            Ok(Kept::Career(career))
        } else {
            while object.next_key_seed(Walk(PAST))?.is_some() {
                object.next_value_seed(Walk(PAST))?;
            }
            Ok(Kept::Other)
        }
    }
}

/// One mode's totals from its career stats; all empty when the answer has none.
fn mode_stats(career: Option<&Career>) -> ModeStats {
    let Some(career) = career else {
        return ModeStats::default();
    };
    let none = HeroStats::default();
    let all = career.get(ALL).unwrap_or(&none);
    let mut stats = ModeStats {
        games: games(&all.game),
        eliminations: all.eliminations.unwrap_or(0),
        deaths: all.deaths.unwrap_or(0),
        damage: all.damage.unwrap_or(0),
        healing: all.healing.unwrap_or(0),
        bests: all.best.clone(),
        ..ModeStats::default()
    };
    let (mut hero_games, mut damage, mut healing) =
        (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
    for (key, found) in career.iter().filter(|(key, _)| key.as_str() != ALL) {
        let hero = CareerHero::current(key);
        // Swift: with a hero under both its old key and its new, whichever its dictionary gives last. Here the new.
        if hero != key && career.contains_key(hero) {
            continue;
        }
        let game = &found.game;
        let more = |found: Option<i64>| found.filter(|count| *count > 0);
        if let Some(time) = more(game.get("time_played").copied()) {
            stats.heroes.insert(hero.to_string(), time);
        }
        if more(game.get("games_played").copied()).is_some() {
            hero_games.insert(hero.to_string(), games(game));
        }
        if let Some(done) = more(found.damage) {
            damage.insert(hero.to_string(), done);
        }
        if let Some(done) = more(found.healing) {
            healing.insert(hero.to_string(), done);
        }
    }
    if !hero_games.is_empty() {
        stats.hero_games = Some(hero_games);
    }
    if !damage.is_empty() || !healing.is_empty() {
        stats.hero_damage = Some(damage);
        stats.hero_healing = Some(healing);
    }
    stats
}

fn games(game: &BTreeMap<String, i64>) -> Tally {
    let count = |key: &str| game.get(key).copied().unwrap_or(0);
    Tally::new(
        count("games_played"),
        count("games_won"),
        count("games_lost"),
    )
}

fn owned(values: BTreeMap<&str, i64>) -> BTreeMap<String, i64> {
    let named = values
        .into_iter()
        .map(|(key, value)| (key.to_string(), value));
    named.collect()
}

/// A hero's (or all heroes') stats in one category, as OverFast lists them: the first category of that name.
fn listed<'a>(categories: &'a Value, category: &str) -> impl Iterator<Item = &'a Object> {
    let categories = objects(Some(categories));
    let named = categories
        .into_iter()
        .flatten()
        .find(|entry| string(entry.get("category")) == Some(category));
    let stats = named.and_then(|entry| objects(entry.get("stats")));
    stats.into_iter().flatten()
}

/// A hero's (or all heroes') values in one category, the first of each key, none below 0 or above `MOST`.
fn values<'a>(categories: &'a Value, category: &str) -> BTreeMap<&'a str, i64> {
    let mut found = BTreeMap::new();
    for stat in listed(categories, category) {
        let (Some(key), Some(value)) = (string(stat.get("key")), number(stat.get("value"))) else {
            continue;
        };
        found.entry(key).or_insert(value.clamp(0, MOST));
    }
    found
}

/// One of those values.
fn value(categories: &Value, category: &str, key: &str) -> Option<i64> {
    let mut stats = listed(categories, category);
    let named = stats.find_map(|stat| {
        let found = string(stat.get("key")) == Some(key);
        number(stat.get("value")).filter(|_| found)
    });
    named.map(|value| value.clamp(0, MOST))
}

/// A whole profile that looks wrong next to the last: a mode with games gone or emptied, games or time going down,
/// or wins with no games. `turned` is a new season, where Competitive starts over.
pub fn doubtful(old: &Modes, new: &Modes, turned: bool) -> bool {
    let time = |stats: &ModeStats| {
        stats
            .heroes
            .values()
            .copied()
            .fold(0i64, i64::saturating_add)
    };
    for (mode, was) in old.iter().filter(|(_, was)| was.games.played > 0) {
        let Some(now) = new.get(mode) else {
            return true;
        };
        if now.games.played == 0 && now.games.won > 0 {
            return true;
        }
        if turned && mode == COMPETITIVE {
            continue;
        }
        if now.games.played < was.games.played || time(now) < time(was) {
            return true;
        }
    }
    false
}

/// `/heroes`: each hero's name, portrait and role, by OverFast's key.
pub fn heroes(data: &[u8]) -> Option<Heroes> {
    let json: Value = serde_json::from_slice(unmarked(data)).ok()?;
    let mut heroes = Heroes::new();
    for entry in objects(Some(&json))? {
        let (Some(key), Some(name)) = (string(entry.get("key")), string(entry.get("name"))) else {
            continue;
        };
        let hero = CareerHero {
            name: name.to_string(),
            portrait: secure(entry.get("portrait")),
            role: string(entry.get("role")).and_then(Role::from_raw),
        };
        heroes.insert(key.to_string(), hero);
    }
    Some(heroes)
}

/// OverFast's own "Player not found" (a JSON error body), and when it will look again: its `next_check_at`, its
/// `retry_after`, or in ten minutes. None for any other 404 (a proxy, a moved server).
pub fn not_found(data: &[u8], now: Millis) -> Option<Millis> {
    let json = object(data)?;
    let error = json.get("error")?;
    let info = error.as_object().unwrap_or(&json);
    let millis = |seconds: f64| (seconds * 1000.0).round() as Millis;
    if let Some(at) = double(info.get("next_check_at")).filter(|at| millis(*at) > now) {
        return Some(millis(at));
    }
    if let Some(after) = double(info.get("retry_after")).filter(|after| *after > 0.0) {
        return Some(now.saturating_add(millis(after)));
    }
    Some(now.saturating_add(10 * 60 * 1000))
}

/// A player OverFast's name search lists: Blizzard's id (with its "|", as `summary_url` takes it), the name, and
/// when the profile last changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub updated: Option<i64>,
}

/// `/players?name=`: everyone with that name (no numbers, Blizzard's search doesn't give them). An id that isn't
/// Blizzard's shape (hex|hex) is dropped, so nothing odd ever goes into a path.
pub fn players(data: &[u8]) -> Vec<Found> {
    let json = object(data);
    let listed = json.as_ref().and_then(|json| objects(json.get("results")));
    let found = listed.into_iter().flatten().filter_map(|entry| {
        let id = unescaped(string(entry.get("player_id"))?).filter(|id| is_blizzard_id(id))?;
        let name = string(entry.get("name"))?.to_string();
        let updated = int(entry.get("last_updated_at"));
        Some(Found { id, name, updated })
    });
    found.collect()
}

/// Which of the players with this name is this computer's: the one whose profile changed while (or just after) the
/// game ran here in the last two weeks, and only one. Two or none: nobody is guessed; the next session tells.
/// `runs` are the game's runs here, each its start and end.
pub fn pick<'a>(
    found: &'a [Found],
    name: &str,
    runs: impl IntoIterator<Item = (Millis, Millis)>,
    now: Millis,
) -> Option<&'a str> {
    const TWO_WEEKS: Millis = 14 * 86_400_000;
    let lately = runs
        .into_iter()
        .filter(|(_, end)| now.saturating_sub(*end) < TWO_WEEKS);
    let recent: Vec<(Millis, Millis)> = lately.collect();
    let mut played = found.iter().filter(|player| {
        let Some(updated) = player.updated.filter(|_| same_name(&player.name, name)) else {
            return false;
        };
        let at = updated.saturating_mul(1000);
        recent.iter().any(|(start, end)| {
            at >= start.saturating_sub(60_000) && at <= end.saturating_add(3 * 3_600_000)
        })
    });
    let only = played.next()?;
    played.next().is_none().then_some(only.id.as_str())
}

/// A self-hosted OverFast: https, or http on this computer only, so the BattleTag never travels unencrypted. The
/// address as typed, without its outer spaces.
pub fn server(text: &str) -> Option<String> {
    let typed = text.trim_matches(is_blank);
    let parts = http::parts(typed)?;
    if parts.rest.contains(['?', '#']) {
        return None;
    }
    http::travels_safely(typed).then(|| typed.to_string())
}

/// Where a player's summary is asked: `address` is the BattleTag as `player_id` gives it, or Blizzard's id.
pub fn summary_url(base: &str, address: &str) -> String {
    under(base, &format!("players/{}/summary", escaped(address)))
}

/// Where the whole profile is asked.
pub fn profile_url(base: &str, address: &str) -> String {
    under(base, &format!("players/{}", escaped(address)))
}

pub fn heroes_url(base: &str) -> String {
    under(base, "heroes")
}

/// Where everyone with a name is asked (the BattleTag's, without its number).
pub fn search_url(base: &str, name: &str) -> String {
    under(base, &format!("players?name={}", escaped(name)))
}

/// The player's career page on Blizzard's site, for the card's button.
pub fn career_page(address: &str) -> String {
    format!(
        "https://overwatch.blizzard.com/en-us/career/{}/",
        escaped(address)
    )
}

/// How long an answer is waited for: 15 seconds for a summary, 30 for anything larger.
pub fn patience(url: &str) -> Duration {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    Duration::from_secs(if path.ends_with("/summary") { 15 } else { 30 })
}

/// Swift: appendingPathComponent, which joins with one "/".
fn under(base: &str, path: &str) -> String {
    let slash = if base.ends_with('/') { "" } else { "/" };
    format!("{base}{slash}{path}")
}

/// A path's part or a query's value: all but ASCII letters, digits and "-._~" escaped, so "|" is "%7C".
/// Swift: URL leaves a few more signs as they are; none of them is ever in a BattleTag or an id.
fn escaped(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut written = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            written.push(byte as char);
        } else {
            written.push('%');
            written.push(HEX[usize::from(byte >> 4)] as char);
            written.push(HEX[usize::from(byte & 15)] as char);
        }
    }
    written
}

/// Swift: removingPercentEncoding. None when a "%" isn't followed by two hex digits, or what comes out isn't text.
fn unescaped(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        if byte != b'%' {
            bytes.push(byte);
            rest = after;
            continue;
        }
        let (high, low) = (hex(*after.first()?)?, hex(*after.get(1)?)?);
        bytes.push(high << 4 | low);
        rest = &after[2..];
    }
    String::from_utf8(bytes).ok()
}

fn hex(digit: u8) -> Option<u8> {
    (digit as char).to_digit(16).map(|value| value as u8)
}

/// Blizzard's id: 8 to 64 hex digits, "|", and 8 to 64 more.
/// Swift: its pattern's "$" also takes a line break at the end; here the id ends at its last digit.
fn is_blizzard_id(id: &str) -> bool {
    let half =
        |part: &str| (8..=64).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_hexdigit());
    id.split_once('|')
        .is_some_and(|(one, other)| half(one) && half(other))
}

/// Swift: caseInsensitiveCompare. Here: the same letters whatever their case, composed or not.
fn same_name(one: &str, other: &str) -> bool {
    fn folded(name: &str) -> impl Iterator<Item = char> + '_ {
        name.nfd().flat_map(char::to_lowercase)
    }
    folded(one).eq(folded(other))
}

/// Images go to Discord only as https links.
/// Swift: any https URL its URL(string:) takes; here a plain one (`http::parts`).
fn secure(value: Option<&Value>) -> Option<String> {
    let link = string(value)?;
    let parts = http::parts(link)?;
    (parts.scheme == "https").then(|| link.to_string())
}

// JSON as Swift's JSONSerialization and its casts read it.

/// The answer when it is a JSON object.
fn object(data: &[u8]) -> Option<Object> {
    match serde_json::from_slice(unmarked(data)).ok()? {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

/// Without the byte-order mark JSONSerialization reads past.
fn unmarked(data: &[u8]) -> &[u8] {
    data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data)
}

fn string(value: Option<&Value>) -> Option<&str> {
    value?.as_str()
}

/// Swift's `as? [[String:Any]]`: a list whose every entry is an object, or nothing.
fn objects<'a>(value: Option<&'a Value>) -> Option<impl Iterator<Item = &'a Object> + 'a> {
    let list = value?.as_array()?;
    let all = list.iter().all(Value::is_object);
    all.then(|| list.iter().filter_map(Value::as_object))
}

/// Swift's `as? Int`: a whole number that fits, however it is written (5.0, or true as 1), else nothing.
fn int(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Bool(flag) => Some(i64::from(*flag)),
        Value::Number(number) => number.as_i64().or_else(|| {
            let real = number.as_f64().filter(|_| number.is_f64())?;
            let fits = real.fract() == 0.0 && (-(2f64.powi(63))..2f64.powi(63)).contains(&real);
            fits.then_some(real as i64)
        }),
        _ => None,
    }
}

/// Swift's `as? Double`: a number that is exactly one, else nothing.
fn double(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Bool(flag) => Some(f64::from(u8::from(*flag))),
        Value::Number(number) => {
            let real = number.as_f64()?;
            let exact = match (number.as_i64(), number.as_u64()) {
                (Some(whole), _) => real as i64 == whole && real < 2f64.powi(63),
                (None, Some(large)) => real as u64 == large && real < 2f64.powi(64),
                (None, None) => true,
            };
            exact.then_some(real)
        }
        _ => None,
    }
}

/// Swift's `(… as? NSNumber)?.intValue`: any number, cut to a whole one.
fn number(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Bool(flag) => Some(i64::from(*flag)),
        Value::Number(number) => Some(match (number.as_i64(), number.as_u64()) {
            (Some(whole), _) => whole,
            (None, Some(large)) => large as i64,
            (None, None) => number.as_f64().unwrap_or(0.0) as i64,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::broken::{self, Dice, Maker};
    use super::*;
    use serde_json::json;

    fn bytes(value: Value) -> Vec<u8> {
        serde_json::to_vec(&value).unwrap()
    }

    /// A summary shaped like OverFast's own, with a made-up player (Swift's test `summary`).
    fn summary_of(updated: i64, season: i64, ranks: [Option<(&str, i64)>; 3]) -> Value {
        let mut pc = json!({"season": season, "damage": null});
        for (role, rank) in ["tank", "support", "open"].into_iter().zip(ranks) {
            pc[role] = rank.map_or(Value::Null, |(division, tier)| {
                json!({
                    "division": division, "tier": tier,
                    "rank_icon": format!("https://static.playoverwatch.com/rank/{division}.png"),
                    "role_icon": format!("https://x/{role}.svg")
                })
            });
        }
        json!({
            "username": "Player", "avatar": "https://x/avatar.png", "namecard": "https://x/card.png",
            "title": "Shieldbreaker", "endorsement": {"level": 4, "frame": "https://x/4.svg"},
            "competitive": {"pc": pc, "console": null}, "last_updated_at": updated
        })
    }
    const USUAL: [Option<(&str, i64)>; 3] = [Some(("emerald", 1)), None, Some(("gold", 2))];

    /// One mode's career stats, as OverFast nests them (Swift's test `Mode` and `career`).
    #[derive(Default)]
    struct Mode {
        played: i64,
        won: i64,
        lost: i64,
        elims: i64,
        deaths: i64,
        damage: i64,
        healing: i64,
        bests: Vec<(&'static str, i64)>,
        heroes: Vec<(&'static str, i64)>,
    }
    fn category(name: &str, values: &[(&str, i64)]) -> Value {
        let stats: Vec<Value> = values
            .iter()
            .map(|(key, value)| json!({"key": key, "label": key, "value": value}))
            .collect();
        json!({"category": name, "stats": stats})
    }
    fn career(mode: &Mode) -> Value {
        // Swift adds each hero's time up, which overflows there only in a test that never reads it.
        let time = mode
            .heroes
            .iter()
            .fold(0i64, |sum, (_, time)| sum.saturating_add(*time));
        let game = [
            ("games_played", mode.played),
            ("games_won", mode.won),
            ("games_lost", mode.lost),
            ("time_played", time),
        ];
        let combat = [
            ("eliminations", mode.elims),
            ("deaths", mode.deaths),
            ("hero_damage_done", mode.damage),
            ("damage_done", mode.damage),
        ];
        let mut stats = json!({"all-heroes": [
            category("game", &game),
            category("combat", &combat),
            category("assists", &[("healing_done", mode.healing)]),
            category("best", &mode.bests),
        ]});
        for (hero, time) in &mode.heroes {
            stats[hero] = json!([category(
                "game",
                &[("time_played", *time), ("games_played", 1)]
            )]);
        }
        json!({"career_stats": stats, "heroes_comparisons": {}})
    }
    fn whole_profile(competitive: &Mode, quickplay: &Mode) -> Vec<u8> {
        bytes(json!({
            "summary": {},
            "stats": {"pc": {"competitive": career(competitive), "quickplay": career(quickplay)}, "console": null}
        }))
    }
    fn hero_list() -> Vec<u8> {
        bytes(json!([
            {"key": "ana", "name": "Ana", "portrait": "https://x/ana.png", "role": "support"},
            {"key": "reinhardt", "name": "Reinhardt", "portrait": "https://x/rein.png", "role": "tank"},
            {"key": "juno", "name": "Juno", "portrait": "https://x/juno.png", "role": "support"}
        ]))
    }
    fn times(entries: &[(&str, i64)]) -> BTreeMap<String, i64> {
        let named = entries.iter().map(|(key, value)| (key.to_string(), *value));
        named.collect()
    }

    // Swift: CareerProfileTests.answers.

    #[test]
    fn a_summary_read() {
        let ranks = [
            Some(("emerald", 1)),
            Some(("champion", 3)),
            Some(("gold", 2)),
        ];
        let read = summary(&bytes(summary_of(1_792_941_113, 25, ranks))).unwrap();
        assert_eq!((read.updated, read.season), (Some(1_792_941_113), Some(25)));
        let roles: Vec<Role> = read.ranks.iter().map(|rank| rank.role).collect();
        assert_eq!(roles, [Role::Tank, Role::Support, Role::Open]);
        let emerald = "https://static.playoverwatch.com/rank/emerald.png";
        assert_eq!(
            read.ranks[0],
            CareerRank::new(Role::Tank, "emerald", 1, emerald)
        );
        let identity = CareerIdentity {
            name: "Player".into(),
            title: Some("Shieldbreaker".into()),
            endorsement: Some(4),
            avatar: Some("https://x/avatar.png".into()),
            namecard: Some("https://x/card.png".into()),
        };
        assert_eq!(read.identity, Some(identity));
    }

    #[test]
    fn no_rank_without_all_of_it() {
        // A profile with no competitive rank, or a rank whose icon isn't https, shows none.
        let none = summary(&bytes(json!({"competitive": null, "last_updated_at": 5}))).unwrap();
        assert!(none.ranks.is_empty() && none.identity.is_none());
        let mut plain = summary_of(5, 25, USUAL);
        plain["competitive"]["pc"]["tank"]["rank_icon"] = json!("http://example.com/rank.png");
        plain["avatar"] = json!("http://x/a.png");
        plain["namecard"] = json!("http://x/c.png");
        let insecure = summary(&bytes(plain)).unwrap();
        let roles: Vec<Role> = insecure.ranks.iter().map(|rank| rank.role).collect();
        assert_eq!(roles, [Role::Open]);
        let identity = insecure.identity.unwrap();
        assert_eq!((identity.avatar, identity.namecard), (None, None));
        assert_eq!(summary(&bytes(json!({"error": "Player not found"}))), None);
        assert_eq!(summary(b"<html>"), None);
        assert_eq!(summary(b"[]"), None);
        assert_eq!(summary(b""), None);
    }

    #[test]
    fn stats_out_of_all_reason_are_held_to_a_most() {
        // A self-hosted OverFast can say anything; nothing adding them up overflows.
        let competitive = Mode {
            played: i64::MAX,
            elims: -5,
            heroes: vec![("ana", i64::MAX)],
            ..Mode::default()
        };
        let quickplay = Mode {
            heroes: vec![("juno", i64::MAX)],
            ..Mode::default()
        };
        let wild = profile(&whole_profile(&competitive, &quickplay)).unwrap();
        assert_eq!(wild[COMPETITIVE].heroes["ana"], MOST);
        assert_eq!(wild[COMPETITIVE].games.played, MOST);
        assert_eq!(wild[COMPETITIVE].eliminations, 0);
        assert_eq!(wild[QUICKPLAY].heroes["juno"], MOST);
        // Written in ways no profile is: larger than any whole number, with a fraction, as a flag.
        let odd = json!({"stats": {"pc": {"quickplay": {"career_stats": {"all-heroes": [{"category": "game", "stats": [
            {"key": "games_played", "value": 18446744073709551615u64},
            {"key": "games_won", "value": 1e30},
            {"key": "games_lost", "value": 7.9},
            {"key": "time_played", "value": true}
        ]}]}}}}});
        let read = profile(&bytes(odd)).unwrap();
        assert_eq!(read[QUICKPLAY].games, Tally::new(0, MOST, 7));
        assert_eq!(read[COMPETITIVE], ModeStats::default());
    }

    #[test]
    fn the_whole_profile_read() {
        // Each mode's totals, records and heroes' time.
        let competitive = Mode {
            played: 98,
            won: 45,
            lost: 52,
            elims: 1760,
            deaths: 588,
            damage: 739_031,
            healing: 594_755,
            bests: vec![("eliminations_most_in_game", 46)],
            heroes: vec![("ana", 10615), ("juno", 12822)],
        };
        let quickplay = Mode {
            played: 578,
            won: 297,
            lost: 281,
            heroes: vec![("juno", 42800)],
            ..Mode::default()
        };
        let modes = profile(&whole_profile(&competitive, &quickplay)).unwrap();
        let once = Tally::new(1, 0, 0);
        let expected = ModeStats {
            games: Tally::new(98, 45, 52),
            heroes: times(&[("ana", 10615), ("juno", 12822)]),
            eliminations: 1760,
            deaths: 588,
            damage: 739_031,
            healing: 594_755,
            bests: times(&[("eliminations_most_in_game", 46)]),
            hero_games: Some(BTreeMap::from([
                ("ana".to_string(), once),
                ("juno".to_string(), once),
            ])),
            hero_damage: None,
            hero_healing: None,
        };
        assert_eq!(modes[COMPETITIVE], expected);
        let quick = &modes[QUICKPLAY];
        assert_eq!(quick.games, Tally::new(578, 297, 281));
        assert_eq!(quick.heroes, times(&[("juno", 42800)]));
        assert_eq!(
            quick.hero_games,
            Some(BTreeMap::from([("juno".to_string(), once)]))
        );
        assert_eq!(profile(&bytes(json!({"summary": {}, "stats": null}))), None);
        assert_eq!(profile(b"not json"), None);
    }

    #[test]
    fn each_heros_own_stats() {
        let stat = |key: &str, value: i64| json!({"key": key, "value": value});
        let stats = json!({"stats": {"pc": {"competitive": {"career_stats": {
            "all-heroes": [
                {"category": "game", "stats": [stat("games_played", 3), stat("games_played", 9), stat("games_won", 2)]},
                {"category": "game", "stats": [stat("games_lost", 1)]},
                {"category": "combat", "stats": [{"key": "deaths", "value": "many"}, stat("deaths", 4)]}
            ],
            "mccree": [
                {"category": "game", "stats": [
                    stat("time_played", 600), stat("games_played", 2), stat("games_won", 1), stat("games_lost", 1)
                ]},
                {"category": "combat", "stats": [stat("hero_damage_done", 9000)]}
            ],
            "ana": [
                {"category": "game", "stats": [stat("time_played", 0), stat("games_played", 0)]},
                {"category": "assists", "stats": [stat("healing_done", 7000)]}
            ],
            "juno": [{"category": "game", "stats": [stat("time_played", 60)]}, "not a category"],
            "soldier-76": [{"category": "game", "stats": [stat("time_played", 30)]}],
            "mercy": {"category": "game"}
        }}, "quickplay": null}}});
        let read = profile(&bytes(stats)).unwrap();
        let competitive = &read[COMPETITIVE];
        // The first of each key, in the first category of the name; a value that is no number doesn't count.
        assert_eq!(competitive.games, Tally::new(3, 2, 0));
        assert_eq!(competitive.deaths, 4);
        // A renamed hero reads as its new name; a hero with no time or games has none; a list with something
        // that isn't a category is no list.
        let heroes = times(&[("cassidy", 600), ("soldier-76", 30)]);
        assert_eq!(competitive.heroes, heroes);
        // Under both its old key and its new, the new one's are the hero's.
        let both = json!({"stats": {"pc": {"competitive": {"career_stats": {
            "mccree": [{"category": "game", "stats": [stat("time_played", 5)]}],
            "cassidy": [{"category": "game", "stats": [stat("time_played", 900)]}]
        }}}}});
        let read_both = profile(&bytes(both)).unwrap();
        assert_eq!(read_both[COMPETITIVE].heroes, times(&[("cassidy", 900)]));
        let games = BTreeMap::from([("cassidy".to_string(), Tally::new(2, 1, 1))]);
        assert_eq!(competitive.hero_games, Some(games));
        // Damage or healing for one hero keeps both lists.
        assert_eq!(competitive.hero_damage, Some(times(&[("cassidy", 9000)])));
        assert_eq!(competitive.hero_healing, Some(times(&[("ana", 7000)])));
        assert_eq!(read[QUICKPLAY], ModeStats::default());
    }

    #[test]
    fn the_hero_list_read() {
        let heroes = heroes(&hero_list()).unwrap();
        let ana = CareerHero {
            name: "Ana".into(),
            portrait: Some("https://x/ana.png".into()),
            role: Some(Role::Support),
        };
        assert_eq!((heroes.get("ana"), heroes.len()), (Some(&ana), 3));
        let odd = bytes(json!([
            {"key": "new", "name": "New", "portrait": "http://x/new.png", "role": "flex"},
            {"key": "nameless"}, {"name": "Keyless"}
        ]));
        let read = super::heroes(&odd).unwrap();
        let new = CareerHero {
            name: "New".into(),
            portrait: None,
            role: None,
        };
        assert_eq!((read.get("new"), read.len()), (Some(&new), 1));
        assert_eq!(super::heroes(b"[]"), Some(Heroes::new()));
        assert_eq!(
            super::heroes(&bytes(json!([{"key": "ana", "name": "Ana"}, 5]))),
            None
        );
        assert_eq!(super::heroes(&bytes(json!({"key": "ana"}))), None);
        assert_eq!(super::heroes(b"<html>"), None);
    }

    #[test]
    fn the_wait_for_a_player_not_found() {
        // OverFast's own wait (flat, or inside "error"): its next check, its retry, or ten minutes. A 404 that isn't
        // OverFast's own says nothing.
        let now: Millis = 1_800_000_000_000;
        let flat = json!({"error": "Player not found", "next_check_at": 1_800_005_400, "retry_after": 5400});
        assert_eq!(not_found(&bytes(flat), now), Some(1_800_005_400_000));
        let inside =
            json!({"error": {"error": "Player not found", "retry_after": 600, "next_check_at": 1}});
        assert_eq!(not_found(&bytes(inside), now), Some(now + 600_000));
        let bare = json!({"error": "Player not found"});
        assert_eq!(not_found(&bytes(bare), now), Some(now + 600_000));
        assert_eq!(not_found(b"<html>Not Found</html>", now), None);
        assert_eq!(not_found(&bytes(json!({"detail": "x"})), now), None);
        // An error that is null is still OverFast's; a wait that is no number, or none, is ten minutes.
        let odd = json!({"error": null, "retry_after": "soon", "next_check_at": -5});
        assert_eq!(not_found(&bytes(odd), now), Some(now + 600_000));
        let part = json!({"error": "x", "retry_after": 90.5});
        assert_eq!(not_found(&bytes(part), now), Some(now + 90_500));
    }

    #[test]
    fn ranks_and_seasons_that_are_none() {
        // Champion comes as "ultimate"; a division or tier that isn't known is no rank; season 0 is none.
        let ranked = |division: &str, tier: Value, season: i64| {
            let tank = json!({"division": division, "tier": tier, "rank_icon": "https://x/r.png"});
            let pc = json!({"season": season, "tank": tank});
            summary(&bytes(
                json!({"username": "P", "last_updated_at": 1, "competitive": {"pc": pc}}),
            ))
            .unwrap()
        };
        assert_eq!(
            ranked("ultimate", json!(3), 25).ranks[0].division,
            "champion"
        );
        assert!(ranked("mythic", json!(3), 25).ranks.is_empty());
        assert!(ranked("gold", json!(0), 25).ranks.is_empty());
        assert!(ranked("gold", json!(6), 25).ranks.is_empty());
        assert_eq!(ranked("gold", json!(2), 0).season, None);
        assert_eq!(ranked("gold", json!(2), -3).season, None);
        // A tier outside a division's five is no rank (Swift: lastSession's last case).
        assert!(ranked("gold", json!(i64::MIN), 25).ranks.is_empty());
        // Swift's casts: a whole number written with a fraction is one, anything else isn't.
        assert_eq!(ranked("gold", json!(2.0), 25).ranks[0].tier, 2);
        assert!(ranked("gold", json!(2.5), 25).ranks.is_empty());
        assert!(ranked("gold", json!("2"), 25).ranks.is_empty());
        // A private profile: OverFast answers with no time of its last update.
        let private = summary(&bytes(json!({"username": "P", "last_updated_at": null}))).unwrap();
        assert_eq!(private.updated, None);
        assert_eq!(
            private.identity.map(|identity| identity.name).as_deref(),
            Some("P")
        );
        // An empty title is none, and an endorsement outside its five.
        let bare = json!({"username": "P", "title": "", "endorsement": {"level": 9}});
        let identity = summary(&bytes(bare)).unwrap().identity.unwrap();
        assert_eq!((identity.title, identity.endorsement), (None, None));
    }

    // Swift: CareerProfileTests.doubtfulReads rests on `doubtful`, told here on its own.

    #[test]
    fn a_profile_that_looks_wrong_next_to_the_last() {
        let stats = |played: i64, won: i64, time: i64| ModeStats {
            games: Tally::new(played, won, 0),
            heroes: times(&[("ana", time)]),
            ..ModeStats::default()
        };
        let both = |competitive: ModeStats, quickplay: ModeStats| {
            Modes::from([
                (COMPETITIVE.to_string(), competitive),
                (QUICKPLAY.to_string(), quickplay),
            ])
        };
        let old = both(stats(20, 10, 12000), stats(10, 5, 6000));
        assert!(!doubtful(&old, &old, false));
        assert!(!doubtful(
            &old,
            &both(stats(21, 11, 12600), stats(10, 5, 6000)),
            false
        ));
        // A mode with games gone, or emptied.
        let mut gone = old.clone();
        gone.remove(QUICKPLAY);
        assert!(doubtful(&old, &gone, false));
        assert!(doubtful(
            &old,
            &both(stats(20, 10, 12000), ModeStats::default()),
            false
        ));
        // Games or time going down, or wins with no games.
        assert!(doubtful(
            &old,
            &both(stats(19, 10, 12000), stats(10, 5, 6000)),
            false
        ));
        assert!(doubtful(
            &old,
            &both(stats(20, 10, 11999), stats(10, 5, 6000)),
            false
        ));
        assert!(doubtful(
            &old,
            &both(stats(0, 3, 0), stats(10, 5, 6000)),
            true
        ));
        // A new season starts Competitive over, and only Competitive.
        assert!(!doubtful(
            &old,
            &both(stats(2, 1, 1200), stats(10, 5, 6000)),
            true
        ));
        assert!(doubtful(
            &old,
            &both(stats(2, 1, 1200), stats(9, 5, 6000)),
            true
        ));
        // A mode that had no games tells nothing.
        let empty = both(ModeStats::default(), stats(10, 5, 6000));
        assert!(!doubtful(
            &empty,
            &both(ModeStats::default(), stats(10, 5, 6000)),
            false
        ));
        assert!(!doubtful(&Modes::new(), &old, false));
    }

    // Swift: CareerProfileTests.sameName (the part that needs no lookups).

    const MINE: &str = "d152a59a|1db8f872";
    const THEIRS: &str = "d152a59b|15138297";
    const T0: Millis = 1_800_000_000_000;
    fn at(minutes: i64) -> Millis {
        T0 + minutes * 60_000
    }

    #[test]
    fn everyone_with_the_name() {
        let listed = bytes(json!({"total": 2, "results": [
            {"player_id": "d152a59a%7C1db8f872", "name": "Twin", "last_updated_at": 1_800_000_000, "is_public": true},
            {"player_id": "d152a59b%7C15138297", "name": "Twin", "last_updated_at": 1_790_000_000, "is_public": true},
            {"player_id": "../../heroes", "name": "Twin", "last_updated_at": 1_800_000_000}
        ]}));
        let found = players(&listed);
        let ids: Vec<&str> = found.iter().map(|player| &*player.id).collect();
        assert_eq!(
            ids,
            [MINE, THEIRS],
            "an id that isn't Blizzard's never goes into a path"
        );
        assert_eq!(
            (found[0].name.as_str(), found[0].updated),
            ("Twin", Some(1_800_000_000))
        );
        // What isn't a list of players is nobody.
        assert_eq!(
            players(&bytes(
                json!({"results": [{"player_id": MINE, "name": "Twin"}, 5]})
            )),
            []
        );
        assert_eq!(players(&bytes(json!({"results": null}))), []);
        assert_eq!(players(b"<html>"), []);
        let odd = bytes(json!({"results": [
            {"player_id": "d152a59a|1db8f872", "name": "Bare"},
            {"player_id": "d152a59a%7C1db8f872%0A", "name": "Break"},
            {"player_id": "d152a59a%7C1db8f8", "name": "Short"},
            {"player_id": "d152a59a%7g1db8f872", "name": "Escape"},
            {"player_id": "d152a59a%7C1db8f872%", "name": "Cut"},
            {"player_id": "d152a59a%FF1db8f872", "name": "Bytes"},
            {"player_id": "d152a59a%7C1db8f872"},
            {"player_id": 5, "name": "Number"}
        ]}));
        let names: Vec<String> = players(&odd)
            .into_iter()
            .map(|player| player.name)
            .collect();
        assert_eq!(names, ["Bare"]);
        assert_eq!(players(&odd)[0].updated, None);
    }

    #[test]
    fn the_one_who_played_here() {
        // Both changed while the game ran: nobody is guessed.
        let run = [(at(5), at(60))];
        let found = |id: &str, name: &str, minutes: i64| Found {
            id: id.to_string(),
            name: name.to_string(),
            updated: Some(at(minutes) / 1000),
        };
        let both = [found(MINE, "Twin", 30), found(THEIRS, "twin", 70)];
        assert_eq!(pick(&both, "Twin", run, at(80)), None);
        assert_eq!(pick(&both[..1], "Twin", run, at(80)), Some(MINE));
        // A run older than two weeks, or another name, tells nothing.
        assert_eq!(pick(&both[..1], "Twin", run, at(15 * 24 * 60)), None);
        assert_eq!(pick(&both[..1], "Other", run, at(80)), None);
        // From a minute before the game opened to three hours after it closed.
        let changed = |minutes: i64| [found(MINE, "Twin", minutes)];
        assert_eq!(pick(&changed(4), "Twin", run, at(80)), Some(MINE));
        assert_eq!(pick(&changed(3), "Twin", run, at(80)), None);
        assert_eq!(pick(&changed(60 + 180), "Twin", run, at(300)), Some(MINE));
        assert_eq!(pick(&changed(60 + 181), "Twin", run, at(300)), None);
        // Nobody without a time, or without a run.
        let unknown = [Found {
            updated: None,
            ..found(MINE, "Twin", 30)
        }];
        assert_eq!(pick(&unknown, "Twin", run, at(80)), None);
        assert_eq!(pick(&both[..1], "Twin", [], at(80)), None);
        assert_eq!(pick(&[], "Twin", run, at(80)), None);
        // The same name whatever its capitals, composed or not.
        let accented = [found(MINE, "AME\u{301}LIE", 30)];
        assert_eq!(pick(&accented, "Amélie", run, at(80)), Some(MINE));
    }

    // Swift: CareerProfileTests.servers.

    #[test]
    fn a_server_of_ones_own() {
        assert_eq!(
            server("https://overfast.example.com").as_deref(),
            Some("https://overfast.example.com")
        );
        let home = server(" http://localhost:8000/ ").unwrap();
        assert_eq!(
            http::parts(&home).map(|parts| parts.host),
            Some("localhost")
        );
        assert_eq!(home, "http://localhost:8000/");
        assert!(server("http://127.0.0.1:8080").is_some());
        assert!(server("http://[::1]:8080").is_some());
        // The BattleTag never travels unencrypted to another machine, nor to something that isn't a server.
        for bad in [
            "http://overfast.example.com",
            "ftp://x",
            "overfast.example.com",
            "https://x/?q=1",
            "",
            "https://",
        ] {
            assert_eq!(server(bad), None, "{bad}");
        }
        for bad in [
            "https://x/#top",
            "https://x?",
            "http://localhost.example.com",
            "https://x/a b",
        ] {
            assert_eq!(server(bad), None, "{bad}");
        }
    }

    #[test]
    fn where_overfast_is_asked() {
        let base = STANDARD;
        assert_eq!(
            summary_url(base, "Player-1234"),
            "https://overfast-api.tekrop.fr/players/Player-1234/summary"
        );
        assert_eq!(
            profile_url(base, "Player-1234"),
            "https://overfast-api.tekrop.fr/players/Player-1234"
        );
        assert_eq!(heroes_url(base), "https://overfast-api.tekrop.fr/heroes");
        assert_eq!(
            search_url(base, "Twin"),
            "https://overfast-api.tekrop.fr/players?name=Twin"
        );
        // Blizzard's id with its "|" escaped, a name of another script as bytes.
        assert_eq!(
            summary_url(base, MINE),
            "https://overfast-api.tekrop.fr/players/d152a59a%7C1db8f872/summary"
        );
        assert_eq!(
            search_url(base, "Jöhn"),
            "https://overfast-api.tekrop.fr/players?name=J%C3%B6hn"
        );
        assert_eq!(
            profile_url(base, "../heroes?x#"),
            "https://overfast-api.tekrop.fr/players/..%2Fheroes%3Fx%23"
        );
        // A server of one's own, with or without its last "/", or under a path.
        assert_eq!(
            heroes_url("http://localhost:8000/"),
            "http://localhost:8000/heroes"
        );
        assert_eq!(heroes_url("https://x/api"), "https://x/api/heroes");
        // The career page, as the card's button links it.
        assert_eq!(
            career_page("Player-1234"),
            "https://overwatch.blizzard.com/en-us/career/Player-1234/"
        );
        assert_eq!(
            career_page(MINE),
            "https://overwatch.blizzard.com/en-us/career/d152a59a%7C1db8f872/"
        );
        // 15 seconds for a summary, 30 for the whole profile and the lists.
        assert_eq!(
            patience(&summary_url(base, "Player-1234")),
            Duration::from_secs(15)
        );
        for larger in [
            profile_url(base, "Player-1234"),
            heroes_url(base),
            search_url(base, "summary"),
            format!("{base}/x?y=/summary"),
        ] {
            assert_eq!(patience(&larger), Duration::from_secs(30), "{larger}");
        }
    }

    #[test]
    fn numbers_as_swift_casts_them() {
        let int = |value: Value| int(Some(&value));
        assert_eq!(int(json!(5)), Some(5));
        assert_eq!(int(json!(5.0)), Some(5));
        assert_eq!(int(json!(-1e3)), Some(-1000));
        assert_eq!(int(json!(true)), Some(1));
        assert_eq!(int(json!(5.5)), None);
        assert_eq!(int(json!(1e30)), None);
        assert_eq!(int(json!(u64::MAX)), None);
        assert_eq!(int(json!("5")), None);
        assert_eq!(int(json!(null)), None);
        assert_eq!(super::int(None), None);
        let double = |value: Value| double(Some(&value));
        assert_eq!(double(json!(600)), Some(600.0));
        assert_eq!(double(json!(0.5)), Some(0.5));
        assert_eq!(double(json!(false)), Some(0.0));
        assert_eq!(
            double(json!(9_007_199_254_740_993i64)),
            None,
            "not exactly a Double"
        );
        assert_eq!(double(json!("600")), None);
        let number = |value: Value| number(Some(&value));
        assert_eq!(number(json!(7.9)), Some(7));
        assert_eq!(number(json!(-7.9)), Some(-7));
        assert_eq!(number(json!(u64::MAX)), Some(-1));
        assert_eq!(number(json!(1e30)), Some(i64::MAX));
        assert_eq!(number(json!(true)), Some(1));
        assert_eq!(number(json!("7")), None);
    }

    #[test]
    fn an_answer_with_a_byte_order_mark() {
        let mut marked = b"\xEF\xBB\xBF".to_vec();
        marked.extend(bytes(json!({"error": "Player not found"})));
        assert_eq!(not_found(&marked, 0), Some(600_000));
    }
    // The one-pass reading of a whole profile, held against the reading it replaced (`whole::profile`).

    /// Both readings of one answer, which have to agree; what they read.
    fn both(data: &[u8], case: &str) -> Option<Modes> {
        let (one_pass, whole) = (profile(data), whole::profile(data));
        if one_pass != whole {
            let shown = String::from_utf8_lossy(&data[..data.len().min(2000)]);
            panic!("{case}: read in one pass {one_pass:?}\nread whole {whole:?}\nfrom {shown}");
        }
        one_pass
    }

    /// The answers the tests above read, a summary, a hero list and a player search among them: what isn't a
    /// profile has to be none to both readings.
    fn sample_answers() -> Vec<Vec<u8>> {
        let stat = |key: &str, value: i64| json!({"key": key, "value": value});
        let told = Mode {
            played: 98,
            won: 45,
            lost: 52,
            elims: 1760,
            deaths: 588,
            damage: 739_031,
            healing: 594_755,
            bests: vec![("eliminations_most_in_game", 46)],
            heroes: vec![("ana", 10615), ("juno", 12822), ("mccree", 77)],
        };
        let quick = Mode {
            played: 578,
            won: 297,
            lost: 281,
            heroes: vec![("juno", 42800), ("cassidy", 5), ("soldier-76", 9)],
            ..Mode::default()
        };
        let wild = Mode {
            played: i64::MAX,
            elims: -5,
            heroes: vec![("ana", i64::MAX)],
            ..Mode::default()
        };
        let each = json!({"stats": {"pc": {"competitive": {"career_stats": {
            "all-heroes": [
                {"category": "game", "stats": [stat("games_played", 3), stat("games_played", 9), stat("games_won", 2)]},
                {"category": "game", "stats": [stat("games_lost", 1)]},
                {"category": "combat", "stats": [{"key": "deaths", "value": "many"}, stat("deaths", 4)]}
            ],
            "mccree": [
                {"category": "game", "stats": [
                    stat("time_played", 600), stat("games_played", 2), stat("games_won", 1), stat("games_lost", 1)
                ]},
                {"category": "combat", "stats": [stat("hero_damage_done", 9000)]}
            ],
            "ana": [
                {"category": "game", "stats": [stat("time_played", 0), stat("games_played", 0)]},
                {"category": "assists", "stats": [stat("healing_done", 7000)]}
            ],
            "juno": [{"category": "game", "stats": [stat("time_played", 60)]}, "not a category"],
            "soldier-76": [{"category": "game", "stats": [stat("time_played", 30)]}],
            "mercy": {"category": "game"}
        }}, "quickplay": null}}});
        let odd = json!({"stats": {"pc": {"quickplay": {"career_stats": {"all-heroes": [{"category": "game", "stats": [
            {"key": "games_played", "value": 18446744073709551615u64},
            {"key": "games_won", "value": 1e30},
            {"key": "games_lost", "value": 7.9},
            {"key": "time_played", "value": true}
        ]}]}}}}});
        let found = json!({"total": 1, "results": [
            {"player_id": "d152a59a%7C1db8f872", "name": "Twin", "last_updated_at": 1_800_000_000}
        ]});
        vec![
            whole_profile(&told, &quick),
            whole_profile(&wild, &Mode::default()),
            bytes(each),
            bytes(odd),
            bytes(summary_of(1_792_941_113, 25, USUAL)),
            hero_list(),
            bytes(found),
            bytes(json!({"error": "Player not found"})),
        ]
    }

    /// A whole profile of a real one's size (some 300 kB): every hero in both modes, each with its eight categories.
    fn full_size_profile(dice: &mut Dice) -> Vec<u8> {
        const CATEGORIES: [&str; 8] = [
            "assists",
            "average",
            "best",
            "combat",
            "game",
            "hero_specific",
            "match_awards",
            "miscellaneous",
        ];
        const KEYS: [&str; 12] = [
            "games_played",
            "games_won",
            "games_lost",
            "time_played",
            "eliminations",
            "deaths",
            "hero_damage_done",
            "healing_done",
            "eliminations_most_in_game",
            "objective_time",
            "final_blows",
            "solo_kills",
        ];
        let mut career = |heroes: usize| {
            let mut stats = Map::new();
            let named = (0..heroes).map(|hero| match hero {
                0 => ALL.to_string(),
                1 => "mccree".to_string(),
                2 => "soldier-76".to_string(),
                hero => format!("hero-{hero:02}"),
            });
            for hero in named {
                let categories = CATEGORIES.map(|category| {
                    let stats: Vec<Value> = KEYS
                        .iter()
                        .map(|key| json!({"key": key, "label": key.replace('_', " "), "value": dice.below(90_000)}))
                        .collect();
                    json!({"category": category, "label": category, "stats": stats})
                });
                stats.insert(hero, json!(categories));
            }
            json!({"career_stats": stats, "heroes_comparisons": {"time_played": {"label": "Time Played", "values": []}}})
        };
        let (competitive, quickplay) = (career(45), career(45));
        bytes(json!({
            "summary": summary_of(1_792_941_113, 25, USUAL),
            "stats": {"pc": {"quickplay": quickplay, "competitive": competitive}, "console": null}
        }))
    }

    // Answers shaped like a whole profile, written with what no real one has (`broken::Maker`).

    const HEROES: [&str; 8] = [
        ALL,
        "ana",
        "mccree",
        "cassidy",
        "soldier-76",
        "juno",
        "mercy",
        "all-heroes ",
    ];
    const CATEGORIES: [&str; 6] = ["game", "combat", "assists", "best", "average", "Game"];
    const KEYS: [&str; 10] = [
        "games_played",
        "games_won",
        "games_lost",
        "time_played",
        "eliminations",
        "deaths",
        "hero_damage_done",
        "healing_done",
        "eliminations_most_in_game",
        "kills_streak_best",
    ];
    /// The names a member is now and then given in place of its own.
    const NAMES: [&str; 12] = [
        "stats",
        "pc",
        COMPETITIVE,
        QUICKPLAY,
        "career_stats",
        ALL,
        "category",
        "key",
        "value",
        "console",
        "summary",
        "",
    ];

    fn odd_stat(maker: &mut Maker) {
        let key = *maker.dice.pick(&KEYS);
        maker.object(&|maker| {
            maker.member("key", &|maker| maker.text(key));
            maker.member("label", &|maker| maker.text(key));
            maker.member("value", &Maker::number);
        });
    }

    fn odd_category(maker: &mut Maker) {
        let name = *maker.dice.pick(&CATEGORIES);
        maker.object(&|maker| {
            maker.member("category", &|maker| maker.text(name));
            let count = maker.dice.below(7);
            maker.member("stats", &|maker| maker.list(count, &odd_stat));
        });
    }

    fn odd_career(maker: &mut Maker) {
        maker.object(&|maker| {
            for hero in HEROES {
                if maker.dice.below(3) > 0 {
                    let count = maker.dice.below(6);
                    maker.member(hero, &|maker| maker.list(count, &odd_category));
                }
            }
        });
    }

    fn odd_mode(maker: &mut Maker) {
        maker.object(&|maker| {
            maker.member("career_stats", &odd_career);
            maker.member("heroes_comparisons", &|maker| maker.any(2));
        });
    }

    /// One answer; with `faulty`, what isn't JSON at all is written too.
    fn odd_answer(dice: &mut Dice, faulty: bool) -> Vec<u8> {
        Maker::write(dice, faulty, &NAMES, &|maker| {
            maker.object(&|maker| {
                maker.member("summary", &|maker| maker.any(2));
                maker.member("stats", &|maker| {
                    maker.object(&|maker| {
                        maker.member("pc", &|maker| {
                            maker.object(&|maker| {
                                maker.member(COMPETITIVE, &odd_mode);
                                maker.member(QUICKPLAY, &odd_mode);
                            });
                        });
                        maker.member("console", &|maker| maker.any(1));
                    });
                });
            });
        })
    }

    #[test]
    fn one_pass_reads_the_answers_no_real_profile_is() {
        // Written by hand: each step of the way missing, of another kind, or twice; what the reading itself
        // refuses; the depth past which nothing is read, on the way and off it.
        let on_the_way = |career: &str| {
            format!(r#"{{"stats":{{"pc":{{"competitive":{{"career_stats":{career}}}}}}}}}"#)
        };
        let game = r#"[{"category":"game","stats":[{"key":"time_played","value":5},{"key":"games_played","value":2}]}]"#;
        let mut cases: Vec<Vec<u8>> = [
            "",
            " ",
            "{}",
            "[]",
            "null",
            "7",
            "\"stats\"",
            r#"{"stats":null}"#,
            r#"{"stats":[]}"#,
            r#"{"stats":{}}"#,
            r#"{"stats":{"pc":3}}"#,
            r#"{"stats":{"pc":{}}}"#,
            r#"{"stats":{"pc":{"competitive":7,"quickplay":[]}}}"#,
            r#"{"stats":{"pc":{"competitive":{"career_stats":[]},"quickplay":{"career_stats":"x"}}}}"#,
            r#"{"stats":{"pc":{"competitive":{},"quickplay":{"career_stats":{}}}}}"#,
            // Twice: the last counts, whatever the first was.
            r#"{"stats":{"pc":{}},"stats":4}"#,
            r#"{"stats":4,"stats":{"pc":{}}}"#,
            r#"{"stats":{"pc":4,"pc":{}}}"#,
            r#"{"stats":{"pc":{},"pc":4}}"#,
            r#"{"stats":{"pc":{"quickplay":{"career_stats":{"ana":[]}},"quickplay":5}}}"#,
            r#"{"stats":{"pc":{"quickplay":{"career_stats":3,"career_stats":{"ana":[]}}}}}"#,
            r#"{"stats":{"pc":{"quickplay":{"career_stats":{"ana":[]},"career_stats":null}}}}"#,
            // What the reading refuses anywhere refuses the answer: on the way, off it, before and after.
            r#"{"a":1e999,"stats":{"pc":{}}}"#,
            r#"{"stats":{"pc":{}},"a":1e999}"#,
            r#"{"stats":{"pc":{},"console":-1e999}}"#,
            r#"{"a":"\ud800","stats":{"pc":{}}}"#,
            r#"{"\ud800":1,"stats":{"pc":{}}}"#,
            r#"{"stats":{"pc":{}}} x"#,
            r#"{"stats":{"pc":{}}}{}"#,
            r#"{"stats":{"pc":{}},}"#,
            r#"{"stats":{"pc":{},}}"#,
            r#"{"stats":{"pc":{}}"#,
            r#"{"stats":{"pc":{}}}}"#,
            r#"{1:2,"stats":{"pc":{}}}"#,
            r#"{"stats":{"pc":{}},"a"}"#,
            r#"{"stats":{"pc":{}},"a":}"#,
            r#"{"stats":{"pc":{}},"a":[1,]}"#,
            r#"{"stats":{"pc":{}},"a":tru}"#,
            r#"{"stats":{"pc":{}},"a":01}"#,
            // What it takes: numbers too long for any, a name that is empty, spaces.
            r#"{"a":123456789012345678901234567890,"stats":{"pc":{}}}"#,
            r#"{"":{"":[{}]},"stats":{"pc":{}}}"#,
            " {\r\n\t\"stats\" : { \"pc\" : { } } } \n",
            "\u{feff}{\"stats\":{\"pc\":{}}}",
            "\u{feff}\u{feff}{\"stats\":{\"pc\":{}}}",
        ]
        .into_iter()
        .map(|case| case.as_bytes().to_vec())
        .collect();
        for career in [
            format!(r#"{{"ana":{game}}}"#),
            format!(r#"{{"ana":{game},"ana":[]}}"#),
            format!(r#"{{"ana":[],"ana":{game}}}"#),
            format!(r#"{{"mccree":{game},"cassidy":[]}}"#),
            format!(r#"{{"cassidy":{game},"mccree":{game}}}"#),
            format!(r#"{{"mccree":{game}}}"#),
            format!(r#"{{"all-heroes":{game},"all-heroes":7}}"#),
            format!(r#"{{"all-heroes":7,"all-heroes":{game}}}"#),
            format!(r#"{{"ana":{{"x":{game}}}}}"#),
            format!(r#"{{"ana":[{game}]}}"#),
            r#"{"ana":[{"category":"game","stats":[{"key":"time_played","value":1e999}]}]}"#.to_string(),
            r#"{"ana":[{"category":"game","stats":[{"key":"time_played","value":"\ud800"}]}]}"#.to_string(),
            r#"{"ana":[{"category":"game","category":"best","stats":[{"key":"time_played","value":3}]}]}"#
                .to_string(),
            r#"{"ana":[{"category":"game","stats":[{"key":"time_played","value":3,"value":"x"}]}]}"#.to_string(),
            r#"{"ana":[{"category":"game","stats":[{"key":"time_played","value":-3},{"key":"time_played","value":4}]}]}"#
                .to_string(),
        ] {
            cases.push(on_the_way(&career).into_bytes());
        }
        // Text that isn't: in a value and in a name, on the way and off it.
        cases.push(b"{\"a\":\"\xff\",\"stats\":{\"pc\":{}}}".to_vec());
        cases.push(b"{\"\xff\":1,\"stats\":{\"pc\":{}}}".to_vec());
        cases.push(b"{\"stats\":{\"pc\":{\"\xc3\":1}}}".to_vec());
        let mut no_text = on_the_way(r#"{"ana":"?"}"#).into_bytes();
        let at = no_text.iter().position(|byte| *byte == b'?').unwrap();
        no_text[at] = 0xFF;
        cases.push(no_text);
        // Lists in lists: read down to a depth and no further, wherever they are.
        for deep in [
            1, 2, 100, 119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 130, 200, 5000,
        ] {
            let nest = "[".repeat(deep) + &"]".repeat(deep);
            let objects = "{\"a\":".repeat(deep) + "1" + &"}".repeat(deep);
            for inside in [nest, objects] {
                cases.push(format!(r#"{{"a":{inside},"stats":{{"pc":{{}}}}}}"#).into_bytes());
                cases.push(format!(r#"{{"stats":{{"pc":{{"x":{inside}}}}}}}"#).into_bytes());
                cases.push(on_the_way(&inside).into_bytes());
                cases.push(on_the_way(&format!(r#"{{"ana":{inside}}}"#)).into_bytes());
                cases.push(inside.into_bytes());
            }
        }
        let read = cases
            .iter()
            .filter(|case| both(case, "by hand").is_some())
            .count();
        assert!(
            read > 40 && read < cases.len() - 40,
            "{read} of {} read",
            cases.len()
        );
        // The one-pass reading by itself, where the answer is known.
        let ana = profile(on_the_way(&format!(r#"{{"ana":[],"ana":{game}}}"#)).as_bytes()).unwrap();
        assert_eq!(ana[COMPETITIVE].heroes, times(&[("ana", 5)]));
        assert_eq!(ana[QUICKPLAY], ModeStats::default());
        assert_eq!(profile(br#"{"stats":{"pc":{}},"stats":4}"#), None);
        assert_eq!(profile(br#"{"stats":{"pc":{}},"a":1e999}"#), None);
        let nest = |deep: usize| {
            let nest = "[".repeat(deep) + &"]".repeat(deep);
            profile(format!(r#"{{"stats":{{"pc":{{"x":{nest}}}}}}}"#).as_bytes()).is_some()
        };
        assert!(nest(100) && !nest(200));
    }

    /// How many answers both readings were given, and how many of them they read.
    #[derive(Default)]
    struct Compared {
        all: usize,
        read: usize,
    }

    impl Compared {
        fn check(&mut self, data: &[u8], case: &str) {
            self.all += 1;
            self.read += usize::from(both(data, case).is_some());
        }

        /// Enough of both kinds for the comparison to mean something.
        fn both_kinds(&self, least: usize) -> bool {
            self.read >= least && self.all - self.read >= least
        }
    }

    #[test]
    fn one_pass_reads_as_the_whole_answer_was_read() {
        // The same inputs on every run and every system: the dice start where they are told to.
        let mut dice = Dice::new(0x0F0E_55A1_2026);
        let samples = sample_answers();
        // Each sample broken: cut, doubled, a byte or a bit changed, a member gone or twice, a value of another
        // kind; once, or a few times over.
        let mut broken = Compared::default();
        for (at, sample) in samples.iter().enumerate() {
            broken.check(sample, "a sample answer");
            // What is no profile to begin with has less to tell.
            let rounds = if profile(sample).is_some() { 3000 } else { 100 };
            for round in 0..rounds {
                let mut answer = sample.clone();
                for _ in 0..1 + dice.below(3) {
                    broken::once(&mut dice, &mut answer);
                }
                broken.check(&answer, &format!("sample {at}, broken {round}"));
            }
        }
        assert!(
            broken.all > 12_000 && broken.both_kinds(1000),
            "{} of {}",
            broken.read,
            broken.all
        );
        // Answers written wrong from the start: half of them still JSON, with kinds, names and numbers no profile
        // has; half with what isn't JSON too.
        let mut written = Compared::default();
        for round in 0..6000 {
            let mut answer = odd_answer(&mut dice, round % 2 == 1);
            written.check(&answer, &format!("written {round}"));
            if round % 4 == 0 {
                broken::once(&mut dice, &mut answer);
                written.check(&answer, &format!("written {round}, broken"));
            }
        }
        assert!(
            written.all == 7500 && written.both_kinds(2000),
            "{} of {}",
            written.read,
            written.all
        );
        // One of a real profile's size, whole and broken.
        let full = full_size_profile(&mut dice);
        assert!(full.len() > 250_000, "{}", full.len());
        let whole = both(&full, "full size").expect("a whole profile");
        assert_eq!(whole[COMPETITIVE].heroes.len(), 44);
        assert!(whole[COMPETITIVE].heroes.contains_key("cassidy"));
        let mut large = Compared::default();
        for round in 0..24 {
            let mut answer = full.clone();
            broken::once(&mut dice, &mut answer);
            large.check(&answer, &format!("full size, broken {round}"));
        }
        assert!(large.both_kinds(5), "{} of {}", large.read, large.all);
    }
}

/// The reading `profile` replaced: the whole answer as values, then what is used picked out of them. Here as it
/// was, for the tests to hold the one-pass reading against.
#[cfg(test)]
mod whole {
    use super::{
        number, object, objects, string, CareerHero, ModeStats, Modes, Object, Tally, COMPETITIVE,
        MOST, QUICKPLAY,
    };
    use serde_json::Value;
    use std::collections::BTreeMap;

    /// `/players/{id}`: the PC totals of Quick Play and Competitive, from the career stats.
    pub fn profile(data: &[u8]) -> Option<Modes> {
        let json = object(data)?;
        let pc = json.get("stats")?.as_object()?.get("pc")?.as_object()?;
        let mut modes = Modes::new();
        for mode in [COMPETITIVE, QUICKPLAY] {
            let played = pc.get(mode).and_then(Value::as_object);
            let career = played.and_then(|mode| mode.get("career_stats")?.as_object());
            modes.insert(mode.to_string(), mode_stats(career));
        }
        Some(modes)
    }

    /// One mode's totals from its career stats; all empty when the answer has none.
    fn mode_stats(career: Option<&Object>) -> ModeStats {
        const ALL: &str = "all-heroes";
        let Some(career) = career else {
            return ModeStats::default();
        };
        let game = values(career, ALL, "game");
        let all = |category: &str, key: &str| value(career, ALL, category, key).unwrap_or(0);
        let mut stats = ModeStats {
            games: games(&game),
            eliminations: all("combat", "eliminations"),
            deaths: all("combat", "deaths"),
            damage: all("combat", "hero_damage_done"),
            healing: all("assists", "healing_done"),
            bests: owned(values(career, ALL, "best")),
            ..ModeStats::default()
        };
        let (mut hero_games, mut damage, mut healing) =
            (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        for key in career.keys().filter(|key| key.as_str() != ALL) {
            let hero = CareerHero::current(key);
            // Swift: with a hero under both its old key and its new, whichever its dictionary gives last. Here the new.
            if hero != key && career.contains_key(hero) {
                continue;
            }
            let game = values(career, key, "game");
            let more = |found: Option<i64>| found.filter(|count| *count > 0);
            if let Some(time) = more(game.get("time_played").copied()) {
                stats.heroes.insert(hero.to_string(), time);
            }
            if more(game.get("games_played").copied()).is_some() {
                hero_games.insert(hero.to_string(), games(&game));
            }
            if let Some(done) = more(value(career, key, "combat", "hero_damage_done")) {
                damage.insert(hero.to_string(), done);
            }
            if let Some(done) = more(value(career, key, "assists", "healing_done")) {
                healing.insert(hero.to_string(), done);
            }
        }
        if !hero_games.is_empty() {
            stats.hero_games = Some(hero_games);
        }
        if !damage.is_empty() || !healing.is_empty() {
            stats.hero_damage = Some(damage);
            stats.hero_healing = Some(healing);
        }
        stats
    }

    fn games(game: &BTreeMap<&str, i64>) -> Tally {
        let count = |key: &str| game.get(key).copied().unwrap_or(0);
        Tally::new(
            count("games_played"),
            count("games_won"),
            count("games_lost"),
        )
    }

    fn owned(values: BTreeMap<&str, i64>) -> BTreeMap<String, i64> {
        let named = values
            .into_iter()
            .map(|(key, value)| (key.to_string(), value));
        named.collect()
    }

    /// A hero's (or all heroes') stats in one category, as OverFast lists them: the first category of that name.
    fn listed<'a>(
        career: &'a Object,
        hero: &str,
        category: &str,
    ) -> impl Iterator<Item = &'a Object> {
        let categories = objects(career.get(hero));
        let named = categories
            .into_iter()
            .flatten()
            .find(|entry| string(entry.get("category")) == Some(category));
        let stats = named.and_then(|entry| objects(entry.get("stats")));
        stats.into_iter().flatten()
    }

    /// A hero's (or all heroes') values in one category, the first of each key, none below 0 or above `MOST`.
    fn values<'a>(career: &'a Object, hero: &str, category: &str) -> BTreeMap<&'a str, i64> {
        let mut found = BTreeMap::new();
        for stat in listed(career, hero, category) {
            let (Some(key), Some(value)) = (string(stat.get("key")), number(stat.get("value")))
            else {
                continue;
            };
            found.entry(key).or_insert(value.clamp(0, MOST));
        }
        found
    }

    /// One of those values.
    fn value(career: &Object, hero: &str, category: &str, key: &str) -> Option<i64> {
        let mut stats = listed(career, hero, category);
        let named = stats.find_map(|stat| {
            let found = string(stat.get("key")) == Some(key);
            number(stat.get("value")).filter(|_| found)
        });
        named.map(|value| value.clamp(0, MOST))
    }
}

/// What the tests break and miswrite JSON with (an answer here, the history's file in history_store.rs), and
/// their dice.
#[cfg(test)]
pub(crate) mod broken {
    /// Numbers that are the same on every run and on every system: no clock, no outside file, no setting.
    #[derive(Clone, Copy)]
    pub struct Dice(u64);

    impl Dice {
        pub fn new(start: u64) -> Self {
            Self(start | 1)
        }

        pub fn roll(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16
        }

        /// A number under `count` (which is more than 0).
        pub fn below(&mut self, count: usize) -> usize {
            (self.roll() % count as u64) as usize
        }

        pub fn one_in(&mut self, count: usize) -> bool {
            self.below(count) == 0
        }

        pub fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
            &of[self.below(of.len())]
        }
    }

    /// Writes JSON with what nothing real has: a value of another kind, a name twice or changed for another, a
    /// number or a text that is none, lists in lists. What it is the JSON of is the caller's to say, part by part.
    pub struct Maker {
        pub dice: Dice,
        out: Vec<u8>,
        /// What isn't JSON at all is written too.
        faulty: bool,
        /// The names a member is now and then given in place of its own.
        names: &'static [&'static str],
    }

    pub type Part<'a> = &'a dyn Fn(&mut Maker);

    impl Maker {
        const NUMBERS: [&'static str; 26] = [
            "0",
            "-0",
            "1",
            "-1",
            "5.0",
            "7.9",
            "-7.9",
            "1e3",
            "1E3",
            "0.1e1",
            "1e30",
            "-1e30",
            "1e308",
            "1e-999",
            "999999999",
            "1000000000",
            "1000000001",
            "9223372036854775807",
            "9223372036854775808",
            "-9223372036854775808",
            "-9223372036854775809",
            "18446744073709551615",
            "18446744073709551616",
            "123456789012345678901234567890",
            "4.9e-324",
            "2.5",
        ];
        /// Numbers JSON, or this program's reading of it, has none of.
        const NO_NUMBERS: [&'static str; 10] = [
            "1e999", "-1e400", "1e309", "01", "1.", ".5", "+1", "0x10", "NaN", "-",
        ];

        /// One whole text of JSON, its outermost value written by `value`: now and then after a byte-order mark,
        /// and (when `faulty`) with something more after its end.
        pub fn write(
            dice: &mut Dice,
            faulty: bool,
            names: &'static [&'static str],
            value: Part,
        ) -> Vec<u8> {
            let mut maker = Maker {
                dice: *dice,
                out: Vec::new(),
                faulty,
                names,
            };
            if maker.dice.one_in(20) {
                maker.out.extend_from_slice(b"\xEF\xBB\xBF");
            }
            maker.space();
            value(&mut maker);
            maker.space();
            if maker.faulty && maker.dice.one_in(40) {
                let more = *maker.dice.pick(&["x", "{}", ",", "]", "\0", "null"]);
                maker.put(more);
            }
            *dice = maker.dice;
            maker.out
        }

        pub fn put(&mut self, text: &str) {
            self.out.extend_from_slice(text.as_bytes());
        }

        fn space(&mut self) {
            if self.dice.one_in(25) {
                let space = *self.dice.pick(&[" ", "\n", "\t", "\r\n  "]);
                self.put(space);
            }
        }

        /// A text: `usual`, or now and then one with what a text can have, or (when `faulty`) can't.
        pub fn text(&mut self, usual: &str) {
            self.out.push(b'"');
            match self.dice.below(80) {
                0 => self.put(r"\u00e9"),
                1 => self.put(r"\ud83d\ude00"),
                2 => self.put("é"),
                3 => self.put(r"\u0000\n\t\\\/"),
                4 => {}
                // A half of a pair, a byte that is no text, an escape that is none, a line break as it is.
                5 if self.faulty => self.put(r"\ud800"),
                6 if self.faulty => self.put(r"\udc00\ud800"),
                7 if self.faulty => self.out.push(0xFF),
                8 if self.faulty => self.out.push(0xC3),
                9 if self.faulty => self.put(r"\x"),
                10 if self.faulty => self.out.push(b'\n'),
                _ => self.put(usual),
            }
            self.out.push(b'"');
        }

        /// A number: a small whole one, or now and then one at an edge, or (when `faulty`) one that is none.
        pub fn number(&mut self) {
            match self.dice.below(12) {
                0..=2 => {
                    let number = *self.dice.pick(&Self::NUMBERS);
                    self.put(number);
                }
                3 if self.faulty && self.dice.one_in(6) => {
                    let none = *self.dice.pick(&Self::NO_NUMBERS);
                    self.put(none);
                }
                _ => {
                    let small = self.dice.below(5000).to_string();
                    self.put(&small);
                }
            }
        }

        /// A value of any kind, `depth` values deep at most.
        pub fn any(&mut self, depth: usize) {
            match self.dice.below(if depth == 0 { 7 } else { 11 }) {
                0 => self.put("null"),
                1 => self.put("true"),
                2 => self.put("false"),
                3 | 4 => self.number(),
                5 | 6 => {
                    let name = *self.dice.pick(self.names);
                    self.text(name);
                }
                7 | 8 => {
                    let count = self.dice.below(4);
                    self.list(count, &|maker| maker.any(depth - 1));
                }
                9 => self.object(&|maker| {
                    for _ in 0..maker.dice.below(4) {
                        let name = *maker.dice.pick(maker.names);
                        maker.member(name, &|maker| maker.any(depth - 1));
                    }
                }),
                // Lists in lists, around the depth past which no JSON is read (128).
                _ => {
                    let depths: &[usize] = if self.faulty {
                        &[
                            1, 3, 60, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 300,
                        ]
                    } else {
                        &[1, 2, 3, 40, 100]
                    };
                    let deep = *self.dice.pick(depths);
                    self.out.extend(std::iter::repeat_n(b'[', deep));
                    self.out.extend(std::iter::repeat_n(b']', deep));
                }
            }
        }

        /// A name and its value inside an object: now and then twice, under another name, or with a value of any
        /// kind.
        pub fn member(&mut self, name: &str, value: Part) {
            let times = if self.dice.one_in(10) { 2 } else { 1 };
            for _ in 0..times {
                if self.out.last() != Some(&b'{') {
                    self.out.push(b',');
                }
                self.space();
                let other = *self.dice.pick(self.names);
                let named = if self.dice.one_in(30) { other } else { name };
                self.text(named);
                self.space();
                self.out.push(b':');
                self.space();
                if self.dice.one_in(14) {
                    self.any(2);
                } else {
                    value(self);
                }
            }
        }

        pub fn object(&mut self, members: Part) {
            self.out.push(b'{');
            members(self);
            if self.faulty && self.dice.one_in(300) {
                self.out.push(b',');
            }
            self.space();
            self.out.push(b'}');
        }

        /// A list of so many entries, now and then one of them of any kind.
        pub fn list(&mut self, count: usize, entry: Part) {
            self.out.push(b'[');
            for at in 0..count {
                if at > 0 {
                    self.out.push(b',');
                }
                self.space();
                if self.dice.one_in(16) {
                    self.any(1);
                } else {
                    entry(self);
                }
            }
            self.out.push(b']');
        }
    }

    /// Bytes that mean something to JSON, and some that are no text at all.
    const SIGNS: &[u8] = b"{}[]\",:0123456789.-+eE tfnu\\/\xff\xc3\x00\na";
    /// A value of each kind, and some that are none.
    const KINDS: [&str; 16] = [
        "null",
        "true",
        "7",
        "-3",
        "2.5",
        "1e3",
        "1e999",
        "18446744073709551616",
        "\"x\"",
        "\"\"",
        "\"\\ud800\"",
        "[]",
        "{}",
        "[{}]",
        "{\"a\":[]}",
        "",
    ];

    /// Breaks JSON once, in one of the ways a file or an answer gets broken: a byte or a bit changed, a piece cut
    /// out or doubled, the end cut off, a digit or a letter changed for another, a member (or an entry) gone or
    /// twice, a value changed for one of another kind.
    pub fn once(dice: &mut Dice, text: &mut Vec<u8>) {
        if text.is_empty() {
            return;
        }
        let at = dice.below(text.len());
        // From `at`, the next of these signs.
        let next = |text: &[u8], from: usize, signs: &[u8]| {
            let found = text[from..].iter().position(|byte| signs.contains(byte));
            found.map(|found| from + found)
        };
        match dice.below(12) {
            0 => text[at] = *dice.pick(SIGNS),
            1 => text[at] ^= 1 << dice.below(8),
            2 => {
                let end = (at + 1 + dice.below(200)).min(text.len());
                text.drain(at..end);
            }
            3 => {
                let end = (at + 1 + dice.below(400)).min(text.len());
                let piece = text[at..end].to_vec();
                text.splice(at..at, piece);
            }
            4 => text.truncate(at),
            // The next digit changed for another digit, or the next small letter for another: a number or a name
            // that is another one, and JSON as before more often than not.
            8 | 9 => {
                let digit = dice.one_in(2);
                let of_a_kind = |byte: &u8| {
                    if digit {
                        byte.is_ascii_digit()
                    } else {
                        byte.is_ascii_lowercase()
                    }
                };
                if let Some(found) = text[at..].iter().position(of_a_kind) {
                    let others: &[u8] = if digit {
                        b"0123456789"
                    } else {
                        b"abcdefghijklmnopqrstuvwxyz"
                    };
                    text[at + found] = *dice.pick(others);
                }
            }
            // From one comma to the next: gone, or there twice.
            way @ 5..=7 => {
                let Some(from) = next(text, at, b",") else {
                    return;
                };
                let Some(to) = next(text, from + 1, b",") else {
                    return;
                };
                if way == 5 {
                    text.drain(from..to);
                } else {
                    let piece = text[from..to].to_vec();
                    text.splice(to..to, piece);
                }
            }
            // What follows a colon, up to where a plain value ends.
            _ => {
                let Some(from) = next(text, at, b":") else {
                    return;
                };
                let to = next(text, from + 1, b",}]").unwrap_or(text.len());
                let kind = dice.pick(&KINDS).as_bytes().to_vec();
                text.splice(from + 1..to, kind);
            }
        }
    }
}
