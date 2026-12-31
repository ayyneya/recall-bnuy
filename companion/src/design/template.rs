//! A card's design, part by part, and the player's shelf of them (Swift: DiscordCardTemplate.swift).
//!
//! Line 1, Line 2, the large picture and the badge each hold a list, and a longer list takes turns on one clock.
//! Full is Default; Custom is the player's own. Saved cards keep the shape Swift's Codable gave them, so a shelf goes
//! between the two apps both ways: what's missing takes today's default, and what this version doesn't know is
//! skipped but written back. A field added later must be optional.
//!
//! Not here: what a design shows from the player's data (design/activity.rs and design/catalog.rs).

use crate::career::model::Role;
use crate::Millis;
use serde_json::{json, Map};
use std::sync::LazyLock;

/// Any JSON, kept as it was read (Swift: JSONValue).
// Swift: JSONValue holds every number as a Double; here a number stays as it was written.
pub type JsonValue = serde_json::Value;

/// A type kept in a file, in Swift's JSON shape. `read` is none where Swift's decoding throws.
pub trait Saved: Sized {
    fn read(json: &JsonValue) -> Option<Self>;
    fn write(&self) -> JsonValue;
}

/// serde's traits through `Saved`, so a card can sit inside another saved type.
macro_rules! serde_through_saved {
    ($($name:ty),+ $(,)?) => {$(
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.write().serialize(serializer)
            }
        }
        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let json = <JsonValue as serde::Deserialize>::deserialize(deserializer)?;
                Self::read(&json)
                    .ok_or_else(|| serde::de::Error::custom(concat!("not a ", stringify!($name))))
            }
        }
    )+};
}

/// A plain choice, kept by its name (Swift: a String enum that is CaseIterable). Share codes index `ALL`: only ever
/// add at the end.
macro_rules! named_choices {
    ($(#[$about:meta])* $name:ident { $($(#[$about_case:meta])* $case:ident = $raw:literal),+ $(,)? }) => {
        $(#[$about])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $($(#[$about_case])* $case),+ }

        impl $name {
            /// Swift's `allCases`, in its order.
            pub const ALL: &'static [$name] = &[$($name::$case),+];

            /// The name it is kept by (Swift's raw value).
            pub const fn raw(self) -> &'static str {
                match self { $($name::$case => $raw),+ }
            }

            pub fn from_raw(raw: &str) -> Option<Self> {
                match raw { $($raw => Some($name::$case),)+ _ => None }
            }

            /// Its place in `ALL`.
            pub const fn index(self) -> usize {
                self as usize
            }
        }

        impl Saved for $name {
            fn read(json: &JsonValue) -> Option<Self> {
                Self::from_raw(json.as_str()?)
            }
            fn write(&self) -> JsonValue {
                JsonValue::from(self.raw())
            }
        }

        serde_through_saved!($name);
    };
}

named_choices! {
    /// What goes before where the player is, on line 1 ("pyxee · In Menus"); `Phrase` is the card's own
    /// (LinePhrase).
    LineOne { Name = "name", NameAndTitle = "nameAndTitle", Main = "main", Rank = "rank", PlaceOnly = "placeOnly", Phrase = "phrase" }
}

named_choices! {
    /// Line 1's words, in a fixed order (Swift: LinePhrase.Words).
    PhraseWords {
        RoadTo = "roadTo", GrindingTo = "grindingTo", Learning = "learning", Maining = "maining",
        Practicing = "practicing", RolePlayer = "rolePlayer", ClimbingIn = "climbingIn", OffRole = "offRole",
        Flexing = "flexing", ChillNight = "chillNight", Tryhard = "tryhard", WarmingUp = "warmingUp",
        OneMore = "oneMore", LastGame = "lastGame", WithFriends = "withFriends", SoloQueue = "soloQueue",
        /// Fun words (the app's own, never typed): plain, then with a hero blank.
        HealBot = "healBot", PocketMercy = "pocketMercy", EloHell = "eloHell", Hardstuck = "hardstuck",
        Feeder = "feeder", Enjoyer = "enjoyer", Apologist = "apologist", OrNothing = "orNothing", FearMy = "fearMy",
        BannedFrom = "bannedFrom",
    }
}

/// What fills a phrase's blank (Swift: LinePhrase.Words.Kind).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlankKind {
    None,
    Hero,
    Rank,
    Role,
}

impl PhraseWords {
    pub fn kind(self) -> BlankKind {
        use PhraseWords::*;
        match self {
            RoadTo | GrindingTo => BlankKind::Rank,
            Learning | Maining | Practicing | Enjoyer | Apologist | OrNothing | FearMy
            | BannedFrom => BlankKind::Hero,
            RolePlayer | ClimbingIn | OffRole => BlankKind::Role,
            _ => BlankKind::None,
        }
    }

    /// About tonight only: it comes off the card when the game closes.
    pub fn tonight(self) -> bool {
        use PhraseWords::*;
        matches!(
            self,
            OffRole
                | ChillNight
                | Tryhard
                | WarmingUp
                | OneMore
                | LastGame
                | WithFriends
                | SoloQueue
        )
    }

    /// Kept for older cards and codes, never offered: Practicing reads as Learning, One more game and Last game as
    /// the name (they stayed up for hours).
    pub fn retired(self) -> bool {
        use PhraseWords::*;
        matches!(self, Practicing | OneMore | LastGame)
    }

    /// Shown under Fun words in the picker.
    pub fn fun(self) -> bool {
        self.index() >= PhraseWords::HealBot.index()
    }

    /// The words a retired one reads as, for the picker's choice.
    pub fn current(self) -> PhraseWords {
        if self == PhraseWords::Practicing {
            PhraseWords::Learning
        } else {
            self
        }
    }
}

/// The blank's filling; `Auto` fills it from the player's data (Swift: LinePhrase.Blank).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum PhraseBlank {
    #[default]
    Auto,
    /// A hero by OverFast's key.
    Hero(String),
    /// A division by OverFast's name ("champion").
    Rank(String),
    Role(Role),
}

/// Line 1's phrase: the app's own words with one blank filled from a list, never typed.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LinePhrase {
    pub words: PhraseWords,
    pub blank: PhraseBlank,
}

impl LinePhrase {
    /// The words with the blank on Auto.
    pub fn new(words: PhraseWords) -> Self {
        Self {
            words,
            blank: PhraseBlank::Auto,
        }
    }
}

named_choices! { CardMoment { RankChange = "rankChange", NewBest = "newBest", SeasonHigh = "seasonHigh", Milestone = "milestone", Comeback = "comeback", NewSeason = "newSeason" } }
named_choices! { RankLine { Current = "current", Climb = "climb", Peak = "peak", All = "all", Change = "change" } }
named_choices! { RecordMode { Competitive = "competitive", QuickPlay = "quickPlay", Both = "both" } }
named_choices! { HeroLine { Main = "main", Hours = "hours", Role = "role", WinRate = "winRate" } }
named_choices! { BestLine { Eliminations = "eliminations", Damage = "damage", Healing = "healing", KillStreak = "killStreak", Multikill = "multikill", New = "new" } }
named_choices! { TonightLine { Matches = "matches", Nights = "nights", Week = "week" } }
named_choices! { TitleLine { Endorsement = "endorsement", Hours = "hours", RoleMain = "roleMain", Flex = "flex", OneTrick = "oneTrick", Century = "century", CardboardSupport = "cardboardSupport" } }
named_choices! {
    /// Lines added later, each a hero's or the season's (a share code carries them as a later part, which an older
    /// version reads past).
    MoreLine { WeekHero = "weekHero", ComfortPick = "comfortPick", CursedOn = "cursedOn", NextMilestone = "nextMilestone", TonightPick = "tonightPick", Cheating = "cheating", Duo = "duo", SeasonEnds = "seasonEnds" }
}
named_choices! {
    /// The time a record covers (Swift: CareerPeriod, in CareerHistory.swift).
    // Swift: lives with the history. Defined here with the other choices a share code counts; career::history
    // gives it out too.
    CareerPeriod { Last = "last", Today = "today", Week = "week", Season = "season", All = "all" }
}

/// One thing Line 2 can say (design/catalog.rs has the words).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CardPiece {
    /// The first that applies: something that just happened, the last session, the first look, tonight.
    Highlights,
    /// Only when something happened, the first time the player plays after it.
    Moment(CardMoment),
    Rank(RankLine),
    Record {
        period: CareerPeriod,
        mode: RecordMode,
        win_rate: bool,
    },
    /// A hero by OverFast's key; none is the player's most-played.
    Hero(Option<String>, HeroLine),
    Best(BestLine),
    Tonight(TonightLine),
    /// Titles earned from the profile's hours.
    Title(TitleLine),
    /// The later lines (MoreLine).
    More(MoreLine),
}

/// A Line 2 line: a piece, maybe a second ("Week · Comp 12–9 · Juno · 15h"), and whether it shows in a match.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CardLine {
    pub piece: CardPiece,
    pub second: Option<CardPiece>,
    pub in_match: bool,
}

impl CardLine {
    /// The piece alone, shown in a match too.
    pub fn new(piece: CardPiece) -> Self {
        Self {
            piece,
            second: None,
            in_match: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CardPicture {
    PlayerIcon,
    LastHero,
    Overwatch,
    RankEmblem,
    Recall,
    RoleMain,
    TopHeroes,
    /// A hero by OverFast's key.
    Hero(String),
    Art(CardArt),
}

named_choices! {
    /// The large image's Extra pictures, bundled (app/Resources/Discord): Juno, a Winston plush, and Jetpack Cat (a
    /// GIF).
    CardArt { Juno = "juno", Winston = "winston", JetpackCat = "jetpackCat" }
}

impl CardArt {
    pub fn file(self) -> &'static str {
        match self {
            CardArt::Juno => "Juno.png",
            CardArt::Winston => "WinstonPlush.png",
            CardArt::JetpackCat => "JetpackCat.gif",
        }
    }

    /// Its name, as heroes' names are shown (the game's own, in English everywhere).
    pub fn name(self) -> &'static str {
        match self {
            CardArt::Juno => "Juno",
            CardArt::Winston => "Winston",
            CardArt::JetpackCat => "Jetpack Cat",
        }
    }

    /// Its letter in a card's code (design/code.rs), after a dash in a hero key's place.
    pub fn letter(self) -> char {
        match self {
            CardArt::Juno => 'j',
            CardArt::Winston => 'w',
            CardArt::JetpackCat => 'c',
        }
    }
}

named_choices! { CardBadge { Rank = "rank", Mac = "mac", Recall = "recall" } }
named_choices! {
    /// The timer counts from when the game opened, or starts over with each match.
    CardTimer { Session = "session", Match = "match" }
}
named_choices! {
    /// The button after the app's own.
    SecondButton { CareerProfile = "careerProfile", HeroPage = "heroPage", PatchNotes = "patchNotes" }
}
named_choices! {
    /// In the group's voice chat: say so on Line 2 with the count, keep Line 2 and add the count, or keep Line 2
    /// alone.
    PartyChoice { SayVoice = "sayVoice", AddCount = "addCount", NoCount = "noCount" }
}

/// The rank every rank line and the badge show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RankChoice {
    Role(Role),
    Highest,
    LastPlayed,
}

/// A card's design.
#[derive(Clone, Debug, PartialEq)]
pub struct DiscordCardDesign {
    /// The ready-made designs' own ids ("default"); a UUID for the player's.
    pub id: String,
    /// The player's own name for it (a ready-made design's is its id's: `shown_name`).
    pub name: String,
    pub line_one: Vec<LineOne>,
    pub line_two: Vec<CardLine>,
    /// The large picture's own list; none follows Line 2 (each line brings its own picture).
    pub pictures: Option<Vec<CardPicture>>,
    pub badges: Vec<CardBadge>,
    pub timer: CardTimer,
    pub button: Option<SecondButton>,
    pub party: PartyChoice,
    /// Seconds each turn lasts.
    pub pace: i64,
    pub rank: RankChoice,
    /// Line 1's phrase, when the list has one.
    pub phrase: Option<LinePhrase>,
    /// What a newer version kept on this card that this one doesn't know, written back as it was.
    pub extra: Map<String, JsonValue>,
    pub kept: Option<Kept>,
}

/// A card read with something skipped: the whole of it as it was, and what this version made of it.
// Swift: `read` is optional there, for an encoding that throws; this one can't.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub whole: JsonValue,
    pub read: JsonValue,
}

/// The ids of the ready-made designs, in their order.
const READY_MADE: [&str; 6] = [
    "default", "climber", "main", "grinder", "showoff", "private",
];

static READY_MADE_DESIGNS: LazyLock<[DiscordCardDesign; 6]> = LazyLock::new(|| {
    use CardPiece::*;
    let made = |id: &str, pieces: [CardPiece; 3]| DiscordCardDesign {
        line_two: pieces.into_iter().map(CardLine::new).collect(),
        ..DiscordCardDesign::new(id, "")
    };
    [
        DiscordCardDesign::new(READY_MADE[0], ""),
        made(
            READY_MADE[1],
            [
                Rank(RankLine::Current),
                Rank(RankLine::Climb),
                Rank(RankLine::Peak),
            ],
        ),
        DiscordCardDesign {
            button: Some(SecondButton::HeroPage),
            ..made(
                READY_MADE[2],
                [
                    Hero(None, HeroLine::Main),
                    Hero(None, HeroLine::Hours),
                    Hero(None, HeroLine::Role),
                ],
            )
        },
        made(
            READY_MADE[3],
            [
                Record {
                    period: CareerPeriod::Week,
                    mode: RecordMode::Competitive,
                    win_rate: false,
                },
                Tonight(TonightLine::Matches),
                Tonight(TonightLine::Nights),
            ],
        ),
        made(
            READY_MADE[4],
            [
                Best(BestLine::Eliminations),
                Best(BestLine::Damage),
                Best(BestLine::Healing),
            ],
        ),
        // All from this computer's own play, for a private profile or no BattleTag; no Career Profile button.
        DiscordCardDesign {
            badges: vec![CardBadge::Mac],
            button: None,
            ..made(
                READY_MADE[5],
                [
                    Tonight(TonightLine::Matches),
                    Tonight(TonightLine::Nights),
                    Tonight(TonightLine::Week),
                ],
            )
        },
    ]
});

impl DiscordCardDesign {
    pub const PACES: [i64; 5] = [20, 45, 60, 120, 300];
    /// Discord takes an update every few seconds at most; the editor offers 20 seconds and up.
    pub const SHORTEST_PACE: i64 = 20;

    /// Default's choices under an id and a name.
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            line_one: vec![LineOne::Name],
            line_two: vec![CardLine::new(CardPiece::Highlights)],
            pictures: None,
            badges: vec![CardBadge::Rank],
            timer: CardTimer::Match,
            button: Some(SecondButton::CareerProfile),
            party: PartyChoice::SayVoice,
            pace: 45,
            rank: RankChoice::LastPlayed,
            phrase: None,
            extra: Map::new(),
            kept: None,
        }
    }

    /// Full's card. Frozen, as every ready-made one: changing it would change what friends already see.
    pub fn standard() -> &'static DiscordCardDesign {
        &READY_MADE_DESIGNS[0]
    }

    /// All from this computer's own play: for a private profile, or no BattleTag.
    pub fn private_profile() -> &'static DiscordCardDesign {
        &READY_MADE_DESIGNS[5]
    }

    /// Full's card and the ready-made ones.
    pub fn ready_made() -> &'static [DiscordCardDesign] {
        &READY_MADE_DESIGNS[..]
    }

    pub fn is_ready_made(&self) -> bool {
        READY_MADE.contains(&self.id.as_str())
    }

    /// The name the editor shows: the player's own, or a ready-made design's.
    pub fn shown_name(&self) -> &str {
        match self.id.as_str() {
            "default" => "Default",
            "climber" => "Climber",
            "main" => "Main",
            "grinder" => "Grinder",
            "showoff" => "Show-off",
            "private" => "Private profile",
            _ => &self.name,
        }
    }

    /// The seconds a turn really lasts: the pace, or Discord's shortest.
    pub fn turn_seconds(&self) -> i64 {
        self.pace.max(Self::SHORTEST_PACE)
    }

    /// The turn at a moment: the same for every list, so they change together.
    pub fn turn(&self, now: Millis) -> i64 {
        now.div_euclid(1000).max(0) / self.turn_seconds()
    }

    /// The fields this version knows, as JSON.
    fn known(&self) -> Map<String, JsonValue> {
        let mut json = Map::new();
        json.insert("id".into(), self.id.as_str().into());
        json.insert("name".into(), self.name.as_str().into());
        json.insert("lineOne".into(), write_list(&self.line_one));
        json.insert("lineTwo".into(), write_list(&self.line_two));
        if let Some(pictures) = &self.pictures {
            json.insert("pictures".into(), write_list(pictures));
        }
        json.insert("badges".into(), write_list(&self.badges));
        json.insert("timer".into(), self.timer.write());
        if let Some(button) = self.button {
            json.insert("button".into(), button.write());
        }
        json.insert("party".into(), self.party.write());
        json.insert("pace".into(), self.pace.into());
        json.insert("rank".into(), self.rank.write());
        if let Some(phrase) = &self.phrase {
            json.insert("phrase".into(), phrase.write());
        }
        json
    }
}

/// The keys a card is kept under (Swift: DiscordCardDesign.CodingKeys).
const DESIGN_KEYS: [&str; 12] = [
    "id", "name", "lineOne", "lineTwo", "pictures", "badges", "timer", "button", "party", "pace",
    "rank", "phrase",
];

// Saved cards outlive the version that wrote them, both ways: what's missing takes today's default, and what this
// version doesn't know is skipped but written back.
impl Saved for DiscordCardDesign {
    fn read(json: &JsonValue) -> Option<Self> {
        let whole = json.as_object()?;
        let name = whole.get("name").and_then(JsonValue::as_str).unwrap_or("");
        let mut design = Self::new(whole.get("id")?.as_str()?, name);
        let mut skipped = false;
        if let Some(ones) = list(whole, "lineOne", &mut skipped) {
            design.line_one = ones;
        }
        if let Some(lines) = list(whole, "lineTwo", &mut skipped) {
            design.line_two = lines;
        }
        design.pictures = list(whole, "pictures", &mut skipped);
        if let Some(badges) = list(whole, "badges", &mut skipped) {
            design.badges = badges;
        }
        if let Some(timer) = value(whole, "timer", &mut skipped) {
            design.timer = timer;
        }
        // No second button is kept as no key at all (as no pictures are); one this version doesn't know is none.
        design.button = value(whole, "button", &mut skipped);
        if let Some(party) = value(whole, "party", &mut skipped) {
            design.party = party;
        }
        if let Some(pace) = value(whole, "pace", &mut skipped) {
            design.pace = pace;
        }
        if let Some(rank) = value(whole, "rank", &mut skipped) {
            design.rank = rank;
        }
        design.phrase = value(whole, "phrase", &mut skipped);
        design.extra = whole
            .iter()
            .filter(|(key, _)| !DESIGN_KEYS.contains(&key.as_str()))
            .map(|(key, kept)| (key.clone(), kept.clone()))
            .collect();
        // Something skipped: until the card is changed, it's written back exactly as it was read.
        if skipped {
            design.kept = Some(Kept {
                whole: json.clone(),
                read: JsonValue::Object(design.known()),
            });
        }
        Some(design)
    }

    fn write(&self) -> JsonValue {
        let mut json = self.known();
        if let Some(kept) = &self.kept {
            if kept.read.as_object() == Some(&json) {
                return kept.whole.clone();
            }
        }
        for (key, kept) in &self.extra {
            json.insert(key.clone(), kept.clone());
        }
        JsonValue::Object(json)
    }
}

/// A field that may be missing: none then, and none (and `skipped`) when it's there but can't be read.
fn value<T: Saved>(whole: &Map<String, JsonValue>, key: &str, skipped: &mut bool) -> Option<T> {
    let kept = whole.get(key).filter(|kept| !kept.is_null())?;
    let read = T::read(kept);
    *skipped |= read.is_none();
    read
}

/// A list keeps what it can read; one with nothing readable left counts as not there.
fn list<T: Saved>(whole: &Map<String, JsonValue>, key: &str, skipped: &mut bool) -> Option<Vec<T>> {
    let kept = whole.get(key).filter(|kept| !kept.is_null())?;
    let Some(items) = kept.as_array() else {
        *skipped = true;
        return None;
    };
    let read: Vec<T> = items.iter().filter_map(T::read).collect();
    *skipped |= read.len() < items.len();
    (!read.is_empty() || items.is_empty()).then_some(read)
}

fn write_list<T: Saved>(items: &[T]) -> JsonValue {
    JsonValue::Array(items.iter().map(Saved::write).collect())
}

/// The player's cards: the one in use, and their own designs, kept in the settings.
#[derive(Clone, Debug, PartialEq)]
pub struct DiscordCardShelf {
    pub chosen: String,
    pub mine: Vec<DiscordCardDesign>,
    /// Ready-made cards the player deleted from My cards (Bring back shows them again).
    pub hidden: Vec<String>,
    /// Own cards this version can't read (a newer one made them): written back as they were.
    pub unread: Vec<JsonValue>,
}

impl Default for DiscordCardShelf {
    fn default() -> Self {
        Self {
            chosen: "default".into(),
            mine: Vec::new(),
            hidden: Vec::new(),
            unread: Vec::new(),
        }
    }
}

/// A saved shelf, read (Swift: DiscordCardShelf.load).
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded<'a> {
    pub shelf: DiscordCardShelf,
    /// Not even a shelf: what was saved, for the caller to keep aside before anything is saved over it (Swift keeps
    /// it under "discordCards.unreadable").
    pub unreadable: Option<&'a [u8]>,
}

impl DiscordCardShelf {
    /// The ready-made cards, then the player's own.
    pub fn all(&self) -> impl Iterator<Item = &DiscordCardDesign> {
        DiscordCardDesign::ready_made().iter().chain(&self.mine)
    }

    /// A chosen card this version can't find (a newer one's) falls back to one that shows no profile.
    pub fn in_use(&self) -> &DiscordCardDesign {
        self.all()
            .find(|design| design.id == self.chosen)
            .unwrap_or(DiscordCardDesign::private_profile())
    }

    /// The shelf the settings hold: a new one when nothing was saved yet, or when what was saved isn't a shelf.
    pub fn load(saved: Option<&[u8]>) -> Loaded<'_> {
        let read = saved.map(Self::from_json);
        Loaded {
            unreadable: saved.filter(|_| matches!(read, Some(None))),
            shelf: read.flatten().unwrap_or_default(),
        }
    }

    /// The shelf as the Swift app saves it (JSON); none when it isn't one at all.
    pub fn from_json(saved: &[u8]) -> Option<Self> {
        Self::read(&serde_json::from_slice(saved).ok()?)
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(&self.write()).unwrap_or_default()
    }
}

impl Saved for DiscordCardShelf {
    fn read(json: &JsonValue) -> Option<Self> {
        let kept = json.as_object()?;
        let mut shelf = Self::default();
        if let Some(chosen) = kept.get("chosen").and_then(JsonValue::as_str) {
            shelf.chosen = chosen.into();
        }
        let cards = kept.get("mine").and_then(JsonValue::as_array);
        for card in cards.into_iter().flatten().map(Readable::read) {
            shelf.mine.extend(card.value);
            shelf.unread.extend(card.raw);
        }
        // One name that isn't text, and none is hidden.
        let hidden = kept.get("hidden").and_then(JsonValue::as_array);
        shelf.hidden = hidden
            .and_then(|ids| ids.iter().map(String::read).collect())
            .unwrap_or_default();
        Some(shelf)
    }

    fn write(&self) -> JsonValue {
        let cards = self.mine.iter().map(Saved::write);
        json!({
            "chosen": self.chosen,
            "hidden": self.hidden,
            "mine": cards.chain(self.unread.iter().cloned()).collect::<Vec<_>>(),
        })
    }
}

/// One item of a list read on its own: no value when it can't be, so the rest of the list still reads, with what was
/// there.
#[derive(Clone, Debug, PartialEq)]
pub struct Readable<T> {
    pub value: Option<T>,
    pub raw: Option<JsonValue>,
}

impl<T> Readable<T> {
    /// The item through any reader (the history's entries read through serde).
    pub fn read_with(json: &JsonValue, read: impl FnOnce(&JsonValue) -> Option<T>) -> Self {
        let value = read(json);
        Self {
            raw: value.is_none().then(|| json.clone()),
            value,
        }
    }

    /// The same, counting the item when it had to be skipped (Swift: the decoder's `userInfo[.skipped]`).
    pub fn read_counting(
        json: &JsonValue,
        skipped: &mut Skipped,
        read: impl FnOnce(&JsonValue) -> Option<T>,
    ) -> Self {
        let item = Self::read_with(json, read);
        skipped.count += usize::from(item.value.is_none());
        item
    }
}

impl<T: Saved> Readable<T> {
    pub fn read(json: &JsonValue) -> Self {
        Self::read_with(json, T::read)
    }
}

/// Counts the items a read had to skip (the history keeps a copy of a file that lost some).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    pub count: usize,
}

// Swift's synthesized Codable writes an enum with values as one key, the case's name, over its values: "_0", "_1" for
// those without a label, the label otherwise, and {} for a case with none.

/// The case a saved enum names and what is kept under it. Keys that name no case don't count (Swift only sees its
/// own); none or several that do is not a value. A case with no values reads whatever is kept under its name.
fn one_case<'a>(json: &'a JsonValue, cases: &[&str]) -> Option<(&'a str, &'a JsonValue)> {
    let mut named = json
        .as_object()?
        .iter()
        .filter(|(key, _)| cases.contains(&key.as_str()));
    let (case, values) = named.next()?;
    named.next().is_none().then_some((case.as_str(), values))
}

/// A case's value, which has to be there.
fn held<T: Saved>(values: &JsonValue, key: &str) -> Option<T> {
    T::read(values.as_object()?.get(key)?)
}

fn plain(case: &str) -> JsonValue {
    json!({ case: {} })
}

fn holding(case: &str, value: JsonValue) -> JsonValue {
    json!({ case: { "_0": value } })
}

impl Saved for String {
    fn read(json: &JsonValue) -> Option<Self> {
        json.as_str().map(str::to_owned)
    }
    fn write(&self) -> JsonValue {
        self.as_str().into()
    }
}

impl Saved for bool {
    fn read(json: &JsonValue) -> Option<Self> {
        json.as_bool()
    }
    fn write(&self) -> JsonValue {
        (*self).into()
    }
}

/// A whole number, also when written as "120.0" (Swift's decoder takes that for an Int).
impl Saved for i64 {
    fn read(json: &JsonValue) -> Option<Self> {
        const LIMIT: f64 = 9_223_372_036_854_775_808.0;
        let number = json.as_number()?;
        number.as_i64().or_else(|| {
            let real = number.as_f64()?;
            (real.fract() == 0.0 && (-LIMIT..LIMIT).contains(&real)).then_some(real as i64)
        })
    }
    fn write(&self) -> JsonValue {
        (*self).into()
    }
}

impl Saved for Role {
    fn read(json: &JsonValue) -> Option<Self> {
        match json.as_str()? {
            "tank" => Some(Role::Tank),
            "damage" => Some(Role::Damage),
            "support" => Some(Role::Support),
            "open" => Some(Role::Open),
            _ => None,
        }
    }
    fn write(&self) -> JsonValue {
        match self {
            Role::Tank => "tank",
            Role::Damage => "damage",
            Role::Support => "support",
            Role::Open => "open",
        }
        .into()
    }
}

impl Saved for PhraseBlank {
    fn read(json: &JsonValue) -> Option<Self> {
        let (case, values) = one_case(json, &["auto", "hero", "rank", "role"])?;
        Some(match case {
            "auto" => PhraseBlank::Auto,
            "hero" => PhraseBlank::Hero(held(values, "_0")?),
            "rank" => PhraseBlank::Rank(held(values, "_0")?),
            _ => PhraseBlank::Role(held(values, "_0")?),
        })
    }
    fn write(&self) -> JsonValue {
        match self {
            PhraseBlank::Auto => plain("auto"),
            PhraseBlank::Hero(key) => holding("hero", key.write()),
            PhraseBlank::Rank(division) => holding("rank", division.write()),
            PhraseBlank::Role(role) => holding("role", role.write()),
        }
    }
}

impl Saved for LinePhrase {
    fn read(json: &JsonValue) -> Option<Self> {
        Some(Self {
            words: held(json, "words")?,
            blank: held(json, "blank")?,
        })
    }
    fn write(&self) -> JsonValue {
        json!({"words": self.words.write(), "blank": self.blank.write()})
    }
}

impl Saved for CardPiece {
    fn read(json: &JsonValue) -> Option<Self> {
        const CASES: [&str; 9] = [
            "highlights",
            "moment",
            "rank",
            "record",
            "hero",
            "best",
            "tonight",
            "title",
            "more",
        ];
        let (case, values) = one_case(json, &CASES)?;
        Some(match case {
            "highlights" => CardPiece::Highlights,
            "moment" => CardPiece::Moment(held(values, "_0")?),
            "rank" => CardPiece::Rank(held(values, "_0")?),
            "record" => CardPiece::Record {
                period: held(values, "_0")?,
                mode: held(values, "_1")?,
                win_rate: held(values, "winRate")?,
            },
            "hero" => {
                // No hero is no key (or null); one that isn't text is not a piece.
                let key = values.as_object()?.get("_0").filter(|key| !key.is_null());
                let key = match key {
                    Some(key) => Some(String::read(key)?),
                    None => None,
                };
                CardPiece::Hero(key, held(values, "_1")?)
            }
            "best" => CardPiece::Best(held(values, "_0")?),
            "tonight" => CardPiece::Tonight(held(values, "_0")?),
            "title" => CardPiece::Title(held(values, "_0")?),
            _ => CardPiece::More(held(values, "_0")?),
        })
    }

    fn write(&self) -> JsonValue {
        match self {
            CardPiece::Highlights => plain("highlights"),
            CardPiece::Moment(moment) => holding("moment", moment.write()),
            CardPiece::Rank(line) => holding("rank", line.write()),
            CardPiece::Record {
                period,
                mode,
                win_rate,
            } => json!({"record": {"_0": period.write(), "_1": mode.write(), "winRate": win_rate}}),
            CardPiece::Hero(None, line) => json!({"hero": {"_1": line.write()}}),
            CardPiece::Hero(Some(key), line) => json!({"hero": {"_0": key, "_1": line.write()}}),
            CardPiece::Best(line) => holding("best", line.write()),
            CardPiece::Tonight(line) => holding("tonight", line.write()),
            CardPiece::Title(line) => holding("title", line.write()),
            CardPiece::More(line) => holding("more", line.write()),
        }
    }
}

impl Saved for CardLine {
    /// The piece has to read; a second piece or a flag that doesn't is left at its default.
    fn read(json: &JsonValue) -> Option<Self> {
        let kept = json.as_object()?;
        Some(Self {
            piece: CardPiece::read(kept.get("piece")?)?,
            second: kept.get("second").and_then(CardPiece::read),
            in_match: kept
                .get("inMatch")
                .and_then(JsonValue::as_bool)
                .unwrap_or(true),
        })
    }

    fn write(&self) -> JsonValue {
        let mut json = Map::new();
        json.insert("piece".into(), self.piece.write());
        if let Some(second) = &self.second {
            json.insert("second".into(), second.write());
        }
        json.insert("inMatch".into(), self.in_match.into());
        JsonValue::Object(json)
    }
}

impl Saved for CardPicture {
    fn read(json: &JsonValue) -> Option<Self> {
        const CASES: [&str; 9] = [
            "playerIcon",
            "lastHero",
            "overwatch",
            "rankEmblem",
            "recall",
            "roleMain",
            "topHeroes",
            "hero",
            "art",
        ];
        let (case, values) = one_case(json, &CASES)?;
        Some(match case {
            "playerIcon" => CardPicture::PlayerIcon,
            "lastHero" => CardPicture::LastHero,
            "overwatch" => CardPicture::Overwatch,
            "rankEmblem" => CardPicture::RankEmblem,
            "recall" => CardPicture::Recall,
            "roleMain" => CardPicture::RoleMain,
            "topHeroes" => CardPicture::TopHeroes,
            "hero" => CardPicture::Hero(held(values, "_0")?),
            _ => CardPicture::Art(held(values, "_0")?),
        })
    }

    fn write(&self) -> JsonValue {
        match self {
            CardPicture::PlayerIcon => plain("playerIcon"),
            CardPicture::LastHero => plain("lastHero"),
            CardPicture::Overwatch => plain("overwatch"),
            CardPicture::RankEmblem => plain("rankEmblem"),
            CardPicture::Recall => plain("recall"),
            CardPicture::RoleMain => plain("roleMain"),
            CardPicture::TopHeroes => plain("topHeroes"),
            CardPicture::Hero(key) => holding("hero", key.write()),
            CardPicture::Art(art) => holding("art", art.write()),
        }
    }
}

impl Saved for RankChoice {
    fn read(json: &JsonValue) -> Option<Self> {
        let (case, values) = one_case(json, &["role", "highest", "lastPlayed"])?;
        Some(match case {
            "role" => RankChoice::Role(held(values, "_0")?),
            "highest" => RankChoice::Highest,
            _ => RankChoice::LastPlayed,
        })
    }
    fn write(&self) -> JsonValue {
        match self {
            RankChoice::Role(role) => holding("role", role.write()),
            RankChoice::Highest => plain("highest"),
            RankChoice::LastPlayed => plain("lastPlayed"),
        }
    }
}

serde_through_saved!(
    PhraseBlank,
    LinePhrase,
    CardPiece,
    CardLine,
    CardPicture,
    RankChoice,
    DiscordCardDesign,
    DiscordCardShelf,
);

#[cfg(test)]
mod tests {
    use super::*;

    fn json(text: &str) -> JsonValue {
        serde_json::from_str(text).unwrap()
    }
    fn design(text: &str) -> Option<DiscordCardDesign> {
        DiscordCardDesign::read(&json(text))
    }
    fn standard() -> DiscordCardDesign {
        DiscordCardDesign::standard().clone()
    }
    /// A card of the player's own, nothing in it Default's.
    fn late_nights() -> DiscordCardDesign {
        DiscordCardDesign {
            line_one: vec![LineOne::Name, LineOne::Rank],
            line_two: vec![CardLine {
                piece: CardPiece::Record {
                    period: CareerPeriod::Today,
                    mode: RecordMode::Both,
                    win_rate: true,
                },
                second: Some(CardPiece::Tonight(TonightLine::Nights)),
                in_match: false,
            }],
            pictures: Some(vec![
                CardPicture::TopHeroes,
                CardPicture::Hero("ana".into()),
            ]),
            badges: vec![CardBadge::Recall],
            timer: CardTimer::Session,
            button: None,
            party: PartyChoice::AddCount,
            pace: 120,
            rank: RankChoice::Role(Role::Open),
            ..DiscordCardDesign::new(crate::random_id().to_uppercase(), "Late nights")
        }
    }

    #[test]
    fn the_ready_made_designs() {
        // Full's Default and the five Customize starts from.
        let ids: Vec<&str> = DiscordCardDesign::ready_made()
            .iter()
            .map(|design| design.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["default", "climber", "main", "grinder", "showoff", "private"]
        );
        assert!(DiscordCardDesign::standard().is_ready_made());
        assert_eq!(
            DiscordCardDesign::standard(),
            &DiscordCardDesign::new("default", "")
        );
        let names: Vec<&str> = DiscordCardDesign::ready_made()
            .iter()
            .map(DiscordCardDesign::shown_name)
            .collect();
        assert_eq!(
            names,
            [
                "Default",
                "Climber",
                "Main",
                "Grinder",
                "Show-off",
                "Private profile"
            ]
        );
        let private = DiscordCardDesign::private_profile();
        assert_eq!((private.id.as_str(), private.button), ("private", None));
        assert_eq!(private.badges, [CardBadge::Mac]);
        assert_eq!(
            DiscordCardDesign::ready_made()[2].button,
            Some(SecondButton::HeroPage)
        );
    }

    #[test]
    fn the_lists_turn_on_one_clock() {
        // The turn is the time over the pace.
        let mut design = standard();
        assert_eq!(design.turn(1_792_000_000_999), 1_792_000_000 / 45);
        assert_eq!(design.turn(45_000) - design.turn(44_999), 1);
        // A clock before 1970 never turns a list below its first item.
        assert_eq!(design.turn(-100_000), 0);
        // A pace below Discord's comfort is taken as 20 seconds.
        design.pace = 5;
        assert_eq!(design.turn(100_000), 5);
        assert_eq!(design.turn_seconds(), 20);
        design.pace = -3;
        assert_eq!(design.turn(100_000), 5);
    }

    #[test]
    fn what_the_words_are_about() {
        use PhraseWords::*;
        assert!(ChillNight.tonight() && !RoadTo.tonight());
        assert!(!Learning.tonight() && !Practicing.tonight() && Practicing.retired());
        assert!(Feeder.fun() && !SoloQueue.fun());
        assert_eq!(
            PhraseWords::ALL[16..],
            [
                HealBot,
                PocketMercy,
                EloHell,
                Hardstuck,
                Feeder,
                Enjoyer,
                Apologist,
                OrNothing,
                FearMy,
                BannedFrom
            ]
        );
        // Not in Swift's tests: each word's blank, and what a retired one reads as.
        let of = |kind| {
            PhraseWords::ALL
                .iter()
                .copied()
                .filter(move |words| words.kind() == kind)
        };
        assert!(of(BlankKind::Rank).eq([RoadTo, GrindingTo]));
        assert!(of(BlankKind::Role).eq([RolePlayer, ClimbingIn, OffRole]));
        assert!(of(BlankKind::Hero).eq([
            Learning, Maining, Practicing, Enjoyer, Apologist, OrNothing, FearMy, BannedFrom
        ]));
        assert_eq!(of(BlankKind::None).count(), 13);
        assert_eq!(
            (Practicing.current(), OneMore.current()),
            (Learning, OneMore)
        );
        assert!(PhraseWords::ALL
            .iter()
            .all(|words| words.retired() == [Practicing, OneMore, LastGame].contains(words)));
        assert_eq!(
            PhraseWords::ALL
                .iter()
                .filter(|words| words.tonight())
                .count(),
            8
        );
        assert!(OffRole.tonight() && SoloQueue.tonight() && !Flexing.tonight());
        let art: Vec<_> = CardArt::ALL
            .iter()
            .map(|art| (art.file(), art.name()))
            .collect();
        assert_eq!(
            art,
            [
                ("Juno.png", "Juno"),
                ("WinstonPlush.png", "Winston"),
                ("JetpackCat.gif", "Jetpack Cat")
            ]
        );
    }

    #[test]
    fn the_shelf_is_kept_in_the_settings() {
        // The player's own, and the one in use.
        assert_eq!(
            DiscordCardShelf::load(None).shelf,
            DiscordCardShelf::default()
        );
        assert_eq!(DiscordCardShelf::load(None).unreadable, None);
        assert_eq!(
            DiscordCardShelf::default().in_use(),
            DiscordCardDesign::standard()
        );
        let mine = late_nights();
        let mut shelf = DiscordCardShelf {
            chosen: mine.id.clone(),
            mine: vec![mine.clone()],
            ..DiscordCardShelf::default()
        };
        let saved = shelf.to_json();
        let loaded = DiscordCardShelf::load(Some(&saved));
        assert_eq!(loaded.shelf.in_use(), &mine);
        assert_eq!(
            loaded,
            Loaded {
                shelf: shelf.clone(),
                unreadable: None
            }
        );
        assert!(!mine.is_ready_made());
        assert_eq!(mine.shown_name(), "Late nights");
        assert_eq!(shelf.all().count(), 7);
        // A card this version can't find shows no profile.
        shelf.chosen = "gone".into();
        assert_eq!(shelf.in_use(), DiscordCardDesign::private_profile());
        shelf.chosen = "climber".into();
        assert_eq!(shelf.in_use().id, "climber");
    }

    #[test]
    fn cards_kept_by_another_version_still_read() {
        // What one didn't have takes its default (no second button is no key at all); what this version doesn't know
        // (a line, a field, a whole card) is skipped, and written back as it was until the card is changed.
        let kept = r#"{"chosen":"x","mine":[{"id":"y","name":"Odd","lineTwo":[{"piece":{"nonsense":{}}},{"piece":{"rank":{"_0":"peak"}}}],"later":[1,"two"]},{"id":"x","name":"Old","pace":120},{"name":"No id"}]}"#;
        let read = DiscordCardShelf::from_json(kept.as_bytes()).unwrap();
        assert_eq!((read.chosen.as_str(), read.hidden.len()), ("x", 0));
        assert_eq!((read.mine.len(), read.unread.len()), (2, 1));
        assert_eq!(
            read.mine[0].line_two,
            [CardLine::new(CardPiece::Rank(RankLine::Peak))]
        );
        assert!(read.mine[0].extra.contains_key("later"));
        let old = &read.mine[1];
        assert_eq!(
            (old.name.as_str(), old.pace, old.button),
            ("Old", 120, None)
        );
        assert_eq!(old.line_two, DiscordCardDesign::standard().line_two);
        assert_eq!(old.rank, DiscordCardDesign::standard().rank);
        let whole = json(kept);
        let cards = whole["mine"].as_array().unwrap();
        assert_eq!(read.mine[0].write(), cards[0]);
        let again = DiscordCardShelf::from_json(&read.to_json()).unwrap();
        assert_eq!(again.write(), read.write());
        // Unknown cards and lines go back as they were.
        let written = read.write();
        let back = written["mine"].as_array().unwrap();
        assert_eq!(back.len(), 3);
        assert_eq!((&back[0], &back[2]), (&cards[0], &cards[2]));
        // A changed card keeps the fields it doesn't know.
        let mut changed = read.mine[0].clone();
        changed.pace = 20;
        let edited = changed.write();
        assert_eq!(edited["pace"], json("20"));
        assert_eq!(edited["later"], json(r#"[1,"two"]"#));
        assert_eq!(
            edited["lineTwo"],
            json(r#"[{"piece":{"rank":{"_0":"peak"}},"inMatch":true}]"#)
        );
        // Changed back, it is the card that was read again.
        changed.pace = 45;
        assert_eq!(changed.write(), cards[0]);
        assert_eq!(read.in_use().id, "x");
    }

    #[test]
    fn a_shelf_that_is_not_one_is_kept_aside() {
        for odd in ["[1,2]", "not json", "", "7", "null", "\"default\""] {
            let loaded = DiscordCardShelf::load(Some(odd.as_bytes()));
            assert_eq!(loaded.shelf, DiscordCardShelf::default(), "{odd}");
            assert_eq!(loaded.unreadable, Some(odd.as_bytes()), "{odd}");
        }
    }

    // What follows is not in Swift's tests.

    /// The shapes Swift's Codable writes, which a shelf has to keep for the Swift app to read it back.
    #[test]
    fn saved_in_swifts_shape() {
        let mine = late_nights();
        let shape = format!(
            r#"{{"id":"{}","name":"Late nights","lineOne":["name","rank"],
                "lineTwo":[{{"piece":{{"record":{{"_0":"today","_1":"both","winRate":true}}}},"second":{{"tonight":{{"_0":"nights"}}}},"inMatch":false}}],
                "pictures":[{{"topHeroes":{{}}}},{{"hero":{{"_0":"ana"}}}}],"badges":["recall"],"timer":"session",
                "party":"addCount","pace":120,"rank":{{"role":{{"_0":"open"}}}}}}"#,
            mine.id
        );
        assert_eq!(mine.write(), json(&shape));
        assert_eq!(design(&shape), Some(mine));
        let default = r#"{"id":"default","name":"","lineOne":["name"],"lineTwo":[{"piece":{"highlights":{}},"inMatch":true}],
            "badges":["rank"],"timer":"match","button":"careerProfile","party":"sayVoice","pace":45,"rank":{"lastPlayed":{}}}"#;
        assert_eq!(DiscordCardDesign::standard().write(), json(default));
        assert_eq!(design(default), Some(standard()));
        let mut phrased = standard();
        phrased.line_one = vec![
            LineOne::NameAndTitle,
            LineOne::Main,
            LineOne::PlaceOnly,
            LineOne::Phrase,
        ];
        phrased.rank = RankChoice::Highest;
        phrased.button = Some(SecondButton::PatchNotes);
        phrased.party = PartyChoice::NoCount;
        phrased.pictures = Some(vec![
            CardPicture::PlayerIcon,
            CardPicture::LastHero,
            CardPicture::Overwatch,
            CardPicture::RankEmblem,
            CardPicture::Recall,
            CardPicture::RoleMain,
            CardPicture::Art(CardArt::JetpackCat),
        ]);
        phrased.badges = vec![CardBadge::Rank, CardBadge::Mac];
        phrased.line_two = vec![
            CardLine::new(CardPiece::Moment(CardMoment::NewBest)),
            CardLine::new(CardPiece::Hero(None, HeroLine::WinRate)),
            CardLine::new(CardPiece::Hero(Some("juno".into()), HeroLine::Hours)),
            CardLine::new(CardPiece::Best(BestLine::KillStreak)),
            CardLine::new(CardPiece::Title(TitleLine::OneTrick)),
            CardLine::new(CardPiece::More(MoreLine::SeasonEnds)),
        ];
        let blanks = [
            (PhraseBlank::Auto, r#"{"auto":{}}"#),
            (
                PhraseBlank::Hero("juno".into()),
                r#"{"hero":{"_0":"juno"}}"#,
            ),
            (
                PhraseBlank::Rank("champion".into()),
                r#"{"rank":{"_0":"champion"}}"#,
            ),
            (
                PhraseBlank::Role(Role::Damage),
                r#"{"role":{"_0":"damage"}}"#,
            ),
        ];
        for (blank, kept) in blanks {
            phrased.phrase = Some(LinePhrase {
                words: PhraseWords::GrindingTo,
                blank,
            });
            let shape = format!(
                r#"{{"id":"default","name":"","lineOne":["nameAndTitle","main","placeOnly","phrase"],
                "lineTwo":[{{"piece":{{"moment":{{"_0":"newBest"}}}},"inMatch":true}},{{"piece":{{"hero":{{"_1":"winRate"}}}},"inMatch":true}},
                    {{"piece":{{"hero":{{"_0":"juno","_1":"hours"}}}},"inMatch":true}},{{"piece":{{"best":{{"_0":"killStreak"}}}},"inMatch":true}},
                    {{"piece":{{"title":{{"_0":"oneTrick"}}}},"inMatch":true}},{{"piece":{{"more":{{"_0":"seasonEnds"}}}},"inMatch":true}}],
                "pictures":[{{"playerIcon":{{}}}},{{"lastHero":{{}}}},{{"overwatch":{{}}}},{{"rankEmblem":{{}}}},{{"recall":{{}}}},{{"roleMain":{{}}}},{{"art":{{"_0":"jetpackCat"}}}}],
                "badges":["rank","mac"],"timer":"match","button":"patchNotes","party":"noCount","pace":45,"rank":{{"highest":{{}}}},
                "phrase":{{"words":"grindingTo","blank":{kept}}}}}"#
            );
            assert_eq!(phrased.write(), json(&shape));
            assert_eq!(design(&shape).as_ref(), Some(&phrased));
        }
        let shelf = DiscordCardShelf {
            chosen: "climber".into(),
            hidden: vec!["showoff".into()],
            unread: vec![json(r#"{"name":"No id"}"#)],
            mine: vec![standard()],
        };
        let kept = format!(
            r#"{{"chosen":"climber","hidden":["showoff"],"mine":[{default},{{"name":"No id"}}]}}"#
        );
        assert_eq!(
            serde_json::from_slice::<JsonValue>(&shelf.to_json()).unwrap(),
            json(&kept)
        );
        assert_eq!(DiscordCardShelf::from_json(kept.as_bytes()), Some(shelf));
    }

    /// Every choice by its name and back, each name once.
    #[test]
    fn every_choice_has_its_name() {
        fn check<T: Saved + PartialEq + std::fmt::Debug + Copy>(all: &[T], names: &[&str]) {
            let kept: Vec<JsonValue> = all.iter().map(Saved::write).collect();
            assert_eq!(kept, names);
            for (one, name) in all.iter().zip(&kept) {
                assert_eq!(T::read(name), Some(*one));
            }
            assert_eq!(T::read(&json("\"Name\"")), None);
            assert_eq!(T::read(&json("0")), None);
        }
        check(
            LineOne::ALL,
            &[
                "name",
                "nameAndTitle",
                "main",
                "rank",
                "placeOnly",
                "phrase",
            ],
        );
        check(
            PhraseWords::ALL,
            &[
                "roadTo",
                "grindingTo",
                "learning",
                "maining",
                "practicing",
                "rolePlayer",
                "climbingIn",
                "offRole",
                "flexing",
                "chillNight",
                "tryhard",
                "warmingUp",
                "oneMore",
                "lastGame",
                "withFriends",
                "soloQueue",
                "healBot",
                "pocketMercy",
                "eloHell",
                "hardstuck",
                "feeder",
                "enjoyer",
                "apologist",
                "orNothing",
                "fearMy",
                "bannedFrom",
            ],
        );
        check(
            CardMoment::ALL,
            &[
                "rankChange",
                "newBest",
                "seasonHigh",
                "milestone",
                "comeback",
                "newSeason",
            ],
        );
        check(
            RankLine::ALL,
            &["current", "climb", "peak", "all", "change"],
        );
        check(RecordMode::ALL, &["competitive", "quickPlay", "both"]);
        check(HeroLine::ALL, &["main", "hours", "role", "winRate"]);
        check(
            BestLine::ALL,
            &[
                "eliminations",
                "damage",
                "healing",
                "killStreak",
                "multikill",
                "new",
            ],
        );
        check(TonightLine::ALL, &["matches", "nights", "week"]);
        check(
            TitleLine::ALL,
            &[
                "endorsement",
                "hours",
                "roleMain",
                "flex",
                "oneTrick",
                "century",
                "cardboardSupport",
            ],
        );
        check(
            MoreLine::ALL,
            &[
                "weekHero",
                "comfortPick",
                "cursedOn",
                "nextMilestone",
                "tonightPick",
                "cheating",
                "duo",
                "seasonEnds",
            ],
        );
        check(
            CareerPeriod::ALL,
            &["last", "today", "week", "season", "all"],
        );
        check(CardArt::ALL, &["juno", "winston", "jetpackCat"]);
        check(CardBadge::ALL, &["rank", "mac", "recall"]);
        check(CardTimer::ALL, &["session", "match"]);
        check(
            SecondButton::ALL,
            &["careerProfile", "heroPage", "patchNotes"],
        );
        check(PartyChoice::ALL, &["sayVoice", "addCount", "noCount"]);
        check(&Role::ALL, &["tank", "damage", "support", "open"]);
        assert!(PhraseWords::ALL
            .iter()
            .enumerate()
            .all(|(at, words)| words.index() == at));
        // The same names as the profile's own way of keeping a role.
        for role in Role::ALL {
            assert_eq!(role.write(), serde_json::to_value(role).unwrap());
        }
    }

    #[test]
    fn a_card_reads_what_it_can() {
        // Each part that can't be read takes its default (no button, no pictures, no phrase), and the card is
        // written back as it was.
        for odd in [
            r#""pace":"fast""#,
            r#""pace":45.5"#,
            r#""pace":1e30"#,
            r#""timer":"lap""#,
            r#""party":3"#,
            r#""rank":{"role":{"_0":"flex"}}"#,
            r#""rank":"highest""#,
            r#""button":"store""#,
            r#""lineOne":"name""#,
            r#""lineOne":["nickname"]"#,
            r#""lineTwo":[{"second":{"highlights":{}}}]"#,
            r#""lineTwo":[{"piece":{"best":{"_0":"assists"}}},7]"#,
            r#""pictures":[{"hologram":{}}]"#,
            r#""pictures":{}"#,
            r#""badges":[null]"#,
            r#""phrase":{"words":"roadTo"}"#,
            r#""phrase":{"words":"toTheMoon","blank":{"auto":{}}}"#,
        ] {
            let kept = format!(r#"{{"id":"default","button":"careerProfile",{odd}}}"#);
            let kept = kept.replacen(r#""button":"careerProfile","button""#, r#""button""#, 1);
            let read = design(&kept).unwrap();
            let whole = json(&kept);
            let mut plain = standard();
            if odd.contains("button") {
                plain.button = None;
            }
            assert_eq!(
                read.kept.as_ref().map(|kept| &kept.whole),
                Some(&whole),
                "{odd}"
            );
            assert_eq!(
                DiscordCardDesign {
                    kept: None,
                    ..read.clone()
                },
                plain,
                "{odd}"
            );
            assert_eq!(read.write(), whole, "{odd}");
        }
        // A list keeps what it can read.
        let some = design(r#"{"id":"a","lineOne":["rank","nickname","main"],"badges":["crown","mac"],"pictures":[{"hero":{"_0":"ana"}},{"hero":{}}]}"#).unwrap();
        assert_eq!(some.line_one, [LineOne::Rank, LineOne::Main]);
        assert_eq!(some.badges, [CardBadge::Mac]);
        assert_eq!(some.pictures, Some(vec![CardPicture::Hero("ana".into())]));
        assert!(some.kept.is_some());
        // An empty list is the player's own choice, and null is nothing kept: neither is anything skipped.
        let bare = design(r#"{"id":"a","name":null,"lineOne":[],"lineTwo":[],"pictures":[],"badges":[],"button":null,"pace":null,"phrase":null,"timer":null}"#).unwrap();
        assert!(bare.line_one.is_empty() && bare.line_two.is_empty() && bare.badges.is_empty());
        assert_eq!(
            (bare.pictures.as_deref(), bare.button, bare.pace),
            (Some(&[][..]), None, 45)
        );
        assert_eq!((bare.kept.as_ref(), bare.extra.len()), (None, 0));
        // A name that isn't text is no name (and nothing skipped); a whole number is one however it's written.
        let named = design(r#"{"id":"a","name":7,"pace":120.0}"#).unwrap();
        assert_eq!(
            (named.name.as_str(), named.pace, named.kept.as_ref()),
            ("", 120, None)
        );
        // Without an id it is no card; nor is anything that isn't an object.
        for none in [
            r#"{"name":"No id"}"#,
            r#"{"id":null}"#,
            r#"{"id":7}"#,
            r#"["id"]"#,
            "null",
            "\"default\"",
        ] {
            assert_eq!(design(none), None, "{none}");
        }
        // What this version doesn't know of is kept beside what it does, and written back.
        let newer = design(r#"{"id":"a","glow":{"colour":[1.5,null,true]},"pace":60}"#).unwrap();
        assert_eq!(
            newer.extra.get("glow"),
            Some(&json(r#"{"colour":[1.5,null,true]}"#))
        );
        assert_eq!(newer.kept, None);
        assert_eq!(newer.write()["glow"], json(r#"{"colour":[1.5,null,true]}"#));
        assert_eq!(design(&newer.write().to_string()), Some(newer));
    }

    #[test]
    fn a_line_reads_what_it_can() {
        let line = |text: &str| CardLine::read(&json(text));
        let best = CardPiece::Best(BestLine::Damage);
        // A second piece or a flag that can't be read is left out (and not written back: Swift drops it too).
        assert_eq!(
            line(r#"{"piece":{"best":{"_0":"damage"}},"second":{"future":{}},"inMatch":"yes"}"#),
            Some(CardLine::new(best.clone()))
        );
        assert_eq!(
            line(r#"{"piece":{"best":{"_0":"damage"}},"second":null,"inMatch":null,"more":1}"#),
            Some(CardLine::new(best.clone()))
        );
        assert_eq!(line(r#"{"second":{"highlights":{}}}"#), None);
        assert_eq!(line(r#"{"piece":null}"#), None);
        let piece = |text: &str| CardPiece::read(&json(text));
        // One case, by its name; a key that names none doesn't count, two that do are no piece.
        assert_eq!(piece(r#"{"best":{"_0":"damage"},"glow":true}"#), Some(best));
        assert_eq!(piece(r#"{"best":{"_0":"damage"},"highlights":{}}"#), None);
        assert_eq!(piece(r#"{}"#), None);
        assert_eq!(piece(r#""highlights""#), None);
        assert_eq!(piece(r#"{"best":{}}"#), None);
        assert_eq!(piece(r#"{"best":"damage"}"#), None);
        assert_eq!(piece(r#"{"record":{"_0":"week","_1":"both"}}"#), None);
        assert_eq!(
            piece(r#"{"record":{"_0":"week","_1":"both","winRate":1}}"#),
            None
        );
        assert_eq!(
            piece(r#"{"hero":{"_0":null,"_1":"main","_2":"later"}}"#),
            Some(CardPiece::Hero(None, HeroLine::Main))
        );
        assert_eq!(piece(r#"{"hero":{"_0":7,"_1":"main"}}"#), None);
        assert_eq!(piece(r#"{"hero":{"_0":"ana"}}"#), None);
        assert_eq!(CardPicture::read(&json(r#"{"hero":{}}"#)), None);
        assert_eq!(CardPicture::read(&json(r#"{"art":{"_0":"mercy"}}"#)), None);
        assert_eq!(
            RankChoice::read(&json(r#"{"role":{"_0":"open"}}"#)),
            Some(RankChoice::Role(Role::Open))
        );
        assert_eq!(RankChoice::read(&json(r#"{"role":{}}"#)), None);
    }

    #[test]
    fn a_shelf_reads_what_it_can() {
        let shelf = |text: &str| DiscordCardShelf::from_json(text.as_bytes());
        assert_eq!(shelf("{}"), Some(DiscordCardShelf::default()));
        assert_eq!(
            shelf(r#"{"chosen":7,"mine":{"id":"a"},"hidden":["main",7],"later":true}"#),
            Some(DiscordCardShelf::default())
        );
        let read =
            shelf(r#"{"chosen":"main","mine":[7,{"id":"a"},null],"hidden":["main","showoff"]}"#)
                .unwrap();
        assert_eq!((read.chosen.as_str(), read.hidden.len()), ("main", 2));
        // A card kept without a second button has none.
        let card = DiscordCardDesign {
            button: None,
            ..DiscordCardDesign::new("a", "")
        };
        assert_eq!(read.mine, [card]);
        assert_eq!(read.unread, [json("7"), json("null")]);
        // The cards read first, then those kept as they were.
        assert_eq!(read.write()["mine"].as_array().map(Vec::len), Some(3));
        assert_eq!(read.write()["mine"][1], json("7"));
        assert_eq!(shelf(&read.write().to_string()), Some(read));
    }

    #[test]
    fn through_serde_too() {
        let mine = late_nights();
        let text = serde_json::to_string(&mine).unwrap();
        assert_eq!(
            serde_json::from_str::<JsonValue>(&text).unwrap(),
            mine.write()
        );
        assert_eq!(
            serde_json::from_str::<DiscordCardDesign>(&text).unwrap(),
            mine
        );
        assert!(serde_json::from_str::<DiscordCardDesign>("{}").is_err());
        assert_eq!(
            serde_json::to_string(&CardTimer::Match).unwrap(),
            "\"match\""
        );
        assert_eq!(
            serde_json::from_str::<RankLine>("\"peak\"").unwrap(),
            RankLine::Peak
        );
        assert!(serde_json::from_str::<DiscordCardShelf>("[1,2]").is_err());
        let shelf: DiscordCardShelf = serde_json::from_str(r#"{"chosen":"main"}"#).unwrap();
        assert_eq!(shelf.chosen, "main");
    }

    #[test]
    fn an_item_read_on_its_own() {
        let mut skipped = Skipped::default();
        let items = json(r#"["peak","summit","climb"]"#);
        let read: Vec<Readable<RankLine>> = items
            .as_array()
            .unwrap()
            .iter()
            .map(|item| Readable::read_counting(item, &mut skipped, RankLine::read))
            .collect();
        assert_eq!(skipped.count, 1);
        let values: Vec<_> = read.iter().map(|item| item.value).collect();
        assert_eq!(values, [Some(RankLine::Peak), None, Some(RankLine::Climb)]);
        let raw: Vec<_> = read.iter().map(|item| item.raw.clone()).collect();
        assert_eq!(raw, [None, Some(json("\"summit\"")), None]);
        assert_eq!(
            Readable::<RankLine>::read(&items[0]).value,
            Some(RankLine::Peak)
        );
    }
}
