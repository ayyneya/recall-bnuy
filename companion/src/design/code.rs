//! A card as a short code to share ("D7KQ-2M9X"): the code is the card, so nothing is stored anywhere (Swift:
//! DiscordCardCode.swift).
//!
//! Each choice is a small number, the bits go five to a character (Crockford's Base32), and a check character ends
//! the code. Codes in friends' hands can't be called back: the format and the lists it indexes only ever grow.

use super::template::{
    BestLine, CardArt, CardBadge, CardLine, CardMoment, CardPicture, CardPiece, CardTimer,
    CareerPeriod, DiscordCardDesign, HeroLine, LineOne, LinePhrase, MoreLine, PartyChoice,
    PhraseBlank, PhraseWords, RankChoice, RankLine, RecordMode, SecondButton, TitleLine,
    TonightLine,
};
use crate::career::model::Role;
use unicode_normalization::UnicodeNormalization;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
use unicode_segmentation::UnicodeSegmentation;

pub const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// OverFast's hero keys in a frozen order (codes index it). A later hero is spelt out, never appended.
pub const HEROES: [&str; 54] = [
    "ana",
    "anran",
    "ashe",
    "baptiste",
    "bastion",
    "brigitte",
    "cassidy",
    "dmon",
    "doctrine",
    "domina",
    "doomfist",
    "dva",
    "echo",
    "emre",
    "freja",
    "genji",
    "hanzo",
    "hazard",
    "illari",
    "jetpack-cat",
    "junker-queen",
    "junkrat",
    "juno",
    "kiriko",
    "lifeweaver",
    "lucio",
    "mauga",
    "mei",
    "mercy",
    "mizuki",
    "moira",
    "orisa",
    "pharah",
    "ramattra",
    "reaper",
    "reinhardt",
    "roadhog",
    "shion",
    "sierra",
    "sigma",
    "sojourn",
    "soldier-76",
    "sombra",
    "symmetra",
    "torbjorn",
    "tracer",
    "vendetta",
    "venture",
    "widowmaker",
    "winston",
    "wrecking-ball",
    "wuyang",
    "zarya",
    "zenyatta",
];

/// Lists hold seven items at most in a code (Customize stops at six), and a name 63 characters (Unicode scalars).
pub const LONGEST_LIST: usize = 7;
pub const LONGEST_NAME: usize = 63;

/// The letters a hero key the list doesn't have is spelt in, and the punctuation a name can have at five bits.
const KEY_LETTERS: &[u8; 37] = b"abcdefghijklmnopqrstuvwxyz0123456789-";
const PUNCTUATION: &[u8; 16] = b"-'.,!?&:()/+#*_~";
/// 0 was the preview builds' format; 1 leaves room for a later version's parts (skipped, not refused); 2 and 3 are
/// newer.
const VERSION: usize = 1;
const RANKS: [RankChoice; 6] = [
    RankChoice::Role(Role::Tank),
    RankChoice::Role(Role::Damage),
    RankChoice::Role(Role::Support),
    RankChoice::Role(Role::Open),
    RankChoice::Highest,
    RankChoice::LastPlayed,
];
const BUTTONS: [Option<SecondButton>; 4] = [
    None,
    Some(SecondButton::CareerProfile),
    Some(SecondButton::HeroPage),
    Some(SecondButton::PatchNotes),
];
const PARTIES: [PartyChoice; 3] = [
    PartyChoice::SayVoice,
    PartyChoice::AddCount,
    PartyChoice::NoCount,
];
/// The timer, the second button, the group's voice, the pace and the rank, as Default has them.
const STANDARD_REST: [usize; 5] = [0, 1, 0, 1, 5];
/// The pictures a code numbers 0 to 6; 7 is a hero's.
const PICTURES: [CardPicture; 7] = [
    CardPicture::PlayerIcon,
    CardPicture::LastHero,
    CardPicture::Overwatch,
    CardPicture::RankEmblem,
    CardPicture::Recall,
    CardPicture::RoleMain,
    CardPicture::TopHeroes,
];
/// The divisions, lowest first (Swift: CareerRank.divisions).
// Swift: lives with the profile. Kept here until career::model has it; a phrase's rank is its place in this list.
const DIVISIONS: [&str; 9] = [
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
const DASHES: [char; 9] = ['-', '‐', '‑', '‒', '–', '—', '―', '−', '_'];
const QUOTES: [char; 7] = ['`', '\'', '"', '“', '”', '‘', '’'];

fn place<T: PartialEq>(list: &[T], item: &T) -> usize {
    list.iter().position(|one| one == item).unwrap_or(0)
}

/// Whether every part of a design fits in a code as it is (Customize keeps to this).
pub fn fits(design: &DiscordCardDesign) -> bool {
    let pictures = design.pictures.as_ref().map_or(0, Vec::len);
    [design.line_one.len(), design.line_two.len(), pictures]
        .iter()
        .all(|count| *count <= LONGEST_LIST)
        && design.badges.len() <= 3
        && design.name.chars().count() <= LONGEST_NAME
        && (0..=511).contains(&design.pace)
}

/// The code for a design, grouped in fours for reading out ("D7KQ-2M9X").
pub fn encode(design: &DiscordCardDesign) -> String {
    let mut bits = Bits::default();
    bits.put(VERSION, 2);
    // Line 2: each line, whether it shows in a match, and its second piece.
    let lines = first(&design.line_two, LONGEST_LIST);
    bits.put(lines.len(), 3);
    for line in lines {
        put_piece(&line.piece, &mut bits);
        bits.put(usize::from(line.in_match), 1);
        bits.put(usize::from(line.second.is_some()), 1);
        if let Some(second) = &line.second {
            put_piece(second, &mut bits);
        }
    }
    let standard = DiscordCardDesign::standard();
    // Line 1, the pictures and the badges: one bit when they're Default's, else the list.
    let own_ones = design.line_one != standard.line_one;
    bits.put(usize::from(own_ones), 1);
    if own_ones {
        let ones = first(&design.line_one, LONGEST_LIST);
        bits.put(ones.len(), 3);
        for one in ones {
            bits.put(one.index(), 3);
        }
    }
    bits.put(usize::from(design.pictures.is_some()), 1);
    if let Some(pictures) = &design.pictures {
        let list = first(pictures, LONGEST_LIST);
        bits.put(list.len(), 3);
        for picture in list {
            put_picture(picture, &mut bits);
        }
    }
    let own_badges = design.badges != standard.badges;
    bits.put(usize::from(own_badges), 1);
    if own_badges {
        let badges = first(&design.badges, 3);
        bits.put(badges.len(), 2);
        for badge in badges {
            bits.put(badge.index(), 2);
        }
    }
    // The rest: the timer, the second button, the group's voice, the pace (any other is spelt out) and the rank.
    let paces = DiscordCardDesign::PACES;
    let pace = paces.iter().position(|one| *one == design.pace);
    let pace = pace.unwrap_or(7);
    let rest = [
        usize::from(design.timer == CardTimer::Session),
        place(&BUTTONS, &design.button),
        place(&PARTIES, &design.party),
        pace,
        place(&RANKS, &design.rank),
    ];
    bits.put(usize::from(rest != STANDARD_REST), 1);
    if rest != STANDARD_REST {
        for (value, width) in rest.into_iter().zip([1, 2, 2, 3, 3]) {
            bits.put(value, width);
        }
        if pace == 7 {
            bits.put(design.pace.clamp(0, 511) as usize, 9);
        }
    }
    // The name, last.
    bits.put(design.name.chars().take(LONGEST_NAME).count(), 6);
    for scalar in design.name.chars().take(LONGEST_NAME) {
        put_scalar(scalar, &mut bits);
    }
    // After the name, records (format 1): Line 1's phrase is record 1.
    if let Some(phrase) = design
        .phrase
        .as_ref()
        .filter(|_| design.line_one.contains(&LineOne::Phrase))
    {
        let mut payload = Bits::default();
        put_phrase(phrase, &mut payload);
        // A hero spelt out too long for a record: its blank is Auto in the code.
        if payload.len() > 63 {
            payload = Bits::default();
            put_phrase(&LinePhrase::new(phrase.words), &mut payload);
        }
        bits.put(1, 4);
        bits.put(payload.len(), 6);
        bits.append(&payload);
    }
    let mut symbols = bits.symbols();
    symbols.push(check(&symbols));
    let characters: String = symbols
        .iter()
        .map(|symbol| char::from(ALPHABET[*symbol]))
        .collect();
    group(&characters)
}

fn first<T>(list: &[T], most: usize) -> &[T] {
    &list[..list.len().min(most)]
}

/// What a pasted code is: a card (a new one, with its own id), one a newer version made, or not a code.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    Card(Box<DiscordCardDesign>),
    Newer,
    Invalid,
}

/// The design a code stands for; none for anything that isn't a whole, correct code this version reads.
pub fn decode(text: &str) -> Option<DiscordCardDesign> {
    match read(text) {
        Read::Card(design) => Some(*design),
        _ => None,
    }
}

/// A code as people paste it: from a message, with spaces, dashes of any kind, quotes or full-width letters.
pub fn read(text: &str) -> Read {
    let plain = text.nfkc().collect::<String>().to_uppercase();
    // The whole text, then each run of code characters in it, longest first.
    let mut candidates = vec![plain.as_str()];
    let mut start = None;
    let mut run = |from: Option<usize>, to: usize| {
        let Some(from) = from else { return };
        let run = &plain[from..to];
        candidates.push(run);
        if run.contains(' ') {
            candidates.extend(run.split(' ').filter(|part| !part.is_empty()));
        }
    };
    for (at, character) in plain.grapheme_indices(true) {
        if in_a_code(character) {
            start = start.or(Some(at));
        } else {
            run(start.take(), at);
        }
    }
    run(start, plain.len());
    candidates[1..].sort_by_key(|run| std::cmp::Reverse(run.chars().count()));
    let mut newer = false;
    for candidate in candidates {
        match read_one(candidate) {
            Read::Card(design) => return Read::Card(design),
            Read::Newer => newer = true,
            Read::Invalid => {}
        }
    }
    if newer {
        Read::Newer
    } else {
        Read::Invalid
    }
}

/// The one scalar a character is, when it is only one.
// Swift: compares whole Characters. A character of several scalars (a letter with a mark Unicode has no single form
// for) equals none of the code's own, so it reads as one that isn't.
fn single(character: &str) -> Option<char> {
    let mut scalars = character.chars();
    scalars.next().filter(|_| scalars.next().is_none())
}

/// A character a run of code can have: the code's own, the letters read as digits, a dash or a space.
fn in_a_code(character: &str) -> bool {
    single(character).is_some_and(|one| {
        symbol(one).is_some() || "OIL".contains(one) || DASHES.contains(&one) || one == ' '
    })
}

fn symbol(character: char) -> Option<usize> {
    ALPHABET
        .iter()
        .position(|letter| char::from(*letter) == character)
}

fn read_one(text: &str) -> Read {
    let mut symbols = Vec::with_capacity(text.len());
    for character in text.graphemes(true) {
        let one = single(character);
        let space = character.chars().next().is_some_and(char::is_whitespace);
        if space || one.is_some_and(|one| DASHES.contains(&one) || QUOTES.contains(&one)) {
            continue;
        }
        let read = one.map(|one| match one {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        });
        match read.and_then(symbol) {
            Some(value) => symbols.push(value),
            None => return Read::Invalid,
        }
    }
    let Some((last, body)) = symbols.split_last().filter(|(_, body)| !body.is_empty()) else {
        return Read::Invalid;
    };
    if check(body) != *last {
        return Read::Invalid;
    }
    let mut bits = Bits::from_symbols(body);
    let Some(format) = bits.take(2) else {
        return Read::Invalid;
    };
    if format > VERSION {
        return Read::Newer;
    }
    match design(&mut bits, format) {
        Some(design) => Read::Card(Box::new(design)),
        None => Read::Invalid,
    }
}

/// A part a later version made is left out and the rest read; none when the bits don't add up.
fn design(bits: &mut Bits, format: usize) -> Option<DiscordCardDesign> {
    let standard = DiscordCardDesign::standard();
    let count = bits.take(3)?;
    // Swift: UUID().uuidString, which is in capitals.
    let mut design = DiscordCardDesign::new(crate::random_id().to_uppercase(), "");
    design.line_two.clear();
    for _ in 0..count {
        let piece = piece(bits, format)?;
        let in_match = bits.take(1)?;
        let second = match bits.take(1)? {
            1 => Some(self::piece(bits, format)?),
            _ => None,
        };
        // A line this version doesn't know is left out; a second piece it doesn't know leaves the line on its own.
        let Part::Known(piece) = piece else { continue };
        design.line_two.push(CardLine {
            piece,
            second: second.and_then(Part::known),
            in_match: in_match == 1,
        });
    }
    if design.line_two.is_empty() && count > 0 {
        design.line_two = standard.line_two.clone();
    }
    if bits.take(1)? == 1 {
        let count = bits.take(3)?;
        let mut ones = Vec::with_capacity(count);
        for _ in 0..count {
            let kind = bits.take(3)?;
            if let Some(one) = LineOne::ALL.get(kind) {
                ones.push(*one);
            } else if kind == 7 && format >= 1 {
                skip(bits)?;
            }
        }
        design.line_one = if ones.is_empty() && count > 0 {
            standard.line_one.clone()
        } else {
            ones
        };
    }
    if bits.take(1)? == 1 {
        let count = bits.take(3)?;
        let mut pictures = Vec::with_capacity(count);
        for _ in 0..count {
            pictures.extend(picture(bits, format)?.known());
        }
        design.pictures = (!pictures.is_empty() || count == 0).then_some(pictures);
    }
    if bits.take(1)? == 1 {
        let count = bits.take(2)?;
        let mut badges = Vec::with_capacity(count);
        for _ in 0..count {
            let badge = bits.take(2)?;
            if let Some(badge) = CardBadge::ALL.get(badge) {
                badges.push(*badge);
            } else if format >= 1 {
                skip(bits)?;
            }
        }
        design.badges = if badges.is_empty() && count > 0 {
            standard.badges.clone()
        } else {
            badges
        };
    }
    if bits.take(1)? == 1 {
        let timer = bits.take(1)?;
        let button = bits.take(2)?;
        let party = bits.take(2)?;
        let pace = bits.take(3)?;
        let rank = bits.take(3)?;
        design.timer = if timer == 1 {
            CardTimer::Session
        } else {
            CardTimer::Match
        };
        design.button = BUTTONS[button];
        if let Some(party) = PARTIES.get(party) {
            design.party = *party;
        }
        if let Some(rank) = RANKS.get(rank) {
            design.rank = *rank;
        }
        if pace == 7 {
            design.pace = bits.take(9)? as i64;
        } else if let Some(pace) = DiscordCardDesign::PACES.get(pace) {
            design.pace = *pace;
        }
    }
    let length = bits.take(6)?;
    for _ in 0..length {
        let scalar = scalar(bits)?;
        // Direction and invisible marks are left out: a shared name can't read as something else. Emoji keep their
        // joiner.
        if scalar.general_category() != GeneralCategory::Format || scalar == '\u{200D}' {
            design.name.push(scalar);
        }
    }
    // After the name: records (format 1; Line 1's phrase is 1), a later version's skipped. Anything left is padding.
    if format >= 1 {
        while bits.rest() >= 5 && !bits.rest_is_zero() {
            let id = bits.take(4)?;
            let length = bits.take(6)?;
            let mut payload = bits.slice(length)?;
            if id == 1 {
                design.phrase = phrase(&mut payload);
            }
        }
    }
    if design.phrase.is_none() {
        design.line_one.retain(|one| *one != LineOne::Phrase);
    }
    (bits.rest() < 5 && bits.rest_is_zero()).then_some(design)
}

/// The phrase: its words (5 bits), the blank's kind (2: Auto, hero, rank, role) and the blank.
fn put_phrase(phrase: &LinePhrase, bits: &mut Bits) {
    bits.put(phrase.words.index(), 5);
    match &phrase.blank {
        PhraseBlank::Auto => bits.put(0, 2),
        PhraseBlank::Hero(key) => {
            bits.put(1, 2);
            put_hero(Some(key), bits);
        }
        PhraseBlank::Rank(division) => {
            bits.put(2, 2);
            bits.put(place(&DIVISIONS, &division.as_str()), 4);
        }
        PhraseBlank::Role(role) => {
            bits.put(3, 2);
            bits.put(place(&Role::ALL, role), 2);
        }
    }
}

fn phrase(bits: &mut Bits) -> Option<LinePhrase> {
    let words = bits.take(5)?;
    let mut phrase = LinePhrase::new(*PhraseWords::ALL.get(words)?);
    let blank = match bits.take(2)? {
        1 => hero(bits).flatten().map(PhraseBlank::Hero),
        2 => bits
            .take(4)
            .and_then(|place| DIVISIONS.get(place))
            .map(|division| PhraseBlank::Rank((*division).into())),
        3 => bits.take(2).map(|role| PhraseBlank::Role(Role::ALL[role])),
        _ => None,
    };
    if let Some(blank) = blank {
        phrase.blank = blank;
    }
    Some(phrase)
}

/// A later version's part: 4 bits naming it, 6 for its length in bits, then those bits, read past whole.
fn skip(bits: &mut Bits) -> Option<()> {
    bits.take(4)?;
    let length = bits.take(6)?;
    bits.slice(length).map(|_| ())
}

/// An item read: one this version knows, or a later version's it reads past.
enum Part<T> {
    Known(T),
    Unknown,
}

impl<T> Part<T> {
    fn known(self) -> Option<T> {
        match self {
            Part::Known(value) => Some(value),
            Part::Unknown => None,
        }
    }

    fn map<U>(self, make: impl FnOnce(T) -> U) -> Part<U> {
        match self {
            Part::Known(value) => Part::Known(make(value)),
            Part::Unknown => Part::Unknown,
        }
    }
}

// The name.

/// 0 a space, 1–26 a to z, 27 a capital, 28 a digit, 29 punctuation, 30 any other character (its 21 bits).
fn put_scalar(scalar: char, bits: &mut Bits) {
    let value = scalar as usize;
    match scalar {
        ' ' => bits.put(0, 5),
        'a'..='z' => bits.put(value - 96, 5),
        'A'..='Z' => {
            bits.put(27, 5);
            bits.put(value - 64, 5);
        }
        '0'..='9' => {
            bits.put(28, 5);
            bits.put(value - 48, 4);
        }
        _ => match PUNCTUATION
            .iter()
            .position(|mark| char::from(*mark) == scalar)
        {
            Some(mark) => {
                bits.put(29, 5);
                bits.put(mark, 4);
            }
            None => {
                bits.put(30, 5);
                bits.put(value, 21);
            }
        },
    }
}

fn scalar(bits: &mut Bits) -> Option<char> {
    let ascii = |code: usize| char::from(code as u8);
    match bits.take(5)? {
        0 => Some(' '),
        kind @ 1..=26 => Some(ascii(96 + kind)),
        27 => bits
            .take(5)
            .filter(|letter| (1..=26).contains(letter))
            .map(|letter| ascii(64 + letter)),
        28 => bits
            .take(4)
            .filter(|digit| *digit < 10)
            .map(|digit| ascii(48 + digit)),
        29 => bits
            .take(4)
            .and_then(|mark| PUNCTUATION.get(mark))
            .map(|mark| char::from(*mark)),
        30 => bits.take(21).and_then(|value| char::from_u32(value as u32)),
        _ => None,
    }
}

// The pieces.

fn put_piece(piece: &CardPiece, bits: &mut Bits) {
    match piece {
        CardPiece::Highlights => bits.put(0, 3),
        CardPiece::Moment(moment) => {
            bits.put(1, 3);
            bits.put(moment.index(), 3);
        }
        CardPiece::Rank(line) => {
            bits.put(2, 3);
            bits.put(line.index(), 3);
        }
        CardPiece::Record {
            period,
            mode,
            win_rate,
        } => {
            bits.put(3, 3);
            bits.put(period.index(), 3);
            bits.put(mode.index(), 2);
            bits.put(usize::from(*win_rate), 1);
        }
        CardPiece::Hero(key, line) => {
            bits.put(4, 3);
            bits.put(line.index(), 2);
            put_hero(key.as_deref(), bits);
        }
        CardPiece::Best(line) => {
            bits.put(5, 3);
            bits.put(line.index(), 3);
        }
        CardPiece::Tonight(line) => {
            bits.put(6, 3);
            bits.put(line.index(), 2);
        }
        // Topic 7 is a title, or (after a 1) a later version's piece: skip().
        CardPiece::Title(line) => {
            bits.put(7, 3);
            bits.put(0, 1);
            bits.put(line.index(), 3);
        }
        // A later line: topic 7, a 1, then a part an older version reads past (part 1, five bits: which MoreLine).
        CardPiece::More(line) => {
            bits.put(7, 3);
            bits.put(1, 1);
            bits.put(1, 4);
            bits.put(5, 6);
            bits.put(line.index(), 5);
        }
    }
}

/// A value past the list's end is a later version's: read past, the line left out.
fn one<T: Copy>(bits: &mut Bits, cases: &[T], width: u32) -> Option<Part<T>> {
    let index = bits.take(width)?;
    Some(
        cases
            .get(index)
            .map_or(Part::Unknown, |case| Part::Known(*case)),
    )
}

fn piece(bits: &mut Bits, format: usize) -> Option<Part<CardPiece>> {
    Some(match bits.take(3)? {
        0 => Part::Known(CardPiece::Highlights),
        1 => one(bits, CardMoment::ALL, 3)?.map(CardPiece::Moment),
        2 => one(bits, RankLine::ALL, 3)?.map(CardPiece::Rank),
        3 => {
            let period = one(bits, CareerPeriod::ALL, 3)?;
            let mode = one(bits, RecordMode::ALL, 2)?;
            let win_rate = bits.take(1)? == 1;
            match (period, mode) {
                (Part::Known(period), Part::Known(mode)) => Part::Known(CardPiece::Record {
                    period,
                    mode,
                    win_rate,
                }),
                _ => Part::Unknown,
            }
        }
        4 => {
            let line = one(bits, HeroLine::ALL, 2)?;
            let key = hero(bits)?;
            line.map(|line| CardPiece::Hero(key, line))
        }
        5 => one(bits, BestLine::ALL, 3)?.map(CardPiece::Best),
        6 => one(bits, TonightLine::ALL, 2)?.map(CardPiece::Tonight),
        _ => {
            if format >= 1 && bits.take(1)? == 1 {
                // Part 1 is a MoreLine; any other part (or a line past the list's end) is a later version's.
                let part = bits.take(4)?;
                let length = bits.take(6)?;
                let mut payload = bits.slice(length)?;
                let line = payload.take(5).filter(|_| part == 1);
                let line = line.and_then(|index| MoreLine::ALL.get(index));
                return Some(
                    line.map_or(Part::Unknown, |line| Part::Known(CardPiece::More(*line))),
                );
            }
            one(bits, TitleLine::ALL, 3)?.map(CardPiece::Title)
        }
    })
}

fn put_picture(picture: &CardPicture, bits: &mut Bits) {
    match picture {
        CardPicture::Hero(key) => {
            bits.put(7, 3);
            put_hero(Some(key), bits);
        }
        // An Extra picture goes as a hero spelt out, "-" and its letter (an older version drops it as an unknown
        // hero).
        CardPicture::Art(art) => {
            bits.put(7, 3);
            put_hero(Some(&art_key(*art)), bits);
        }
        plain => bits.put(place(&PICTURES, plain), 3),
    }
}

fn art_key(art: CardArt) -> String {
    format!("-{}", art.letter())
}

fn picture(bits: &mut Bits, format: usize) -> Option<Part<CardPicture>> {
    let kind = bits.take(3)?;
    if let Some(plain) = PICTURES.get(kind) {
        return Some(Part::Known(plain.clone()));
    }
    // No hero (the most-played's number) is a later version's picture (format 1).
    let Some(key) = hero(bits)? else {
        return (format >= 1 && skip(bits).is_some()).then_some(Part::Unknown);
    };
    let art = CardArt::ALL.iter().find(|art| art_key(**art) == key);
    Some(Part::Known(match art {
        Some(art) => CardPicture::Art(*art),
        None => CardPicture::Hero(key),
    }))
}

/// 0 is the most-played hero, 1–62 the list's, 63 a key spelt out (its length, then its letters: 32 at most).
fn put_hero(key: Option<&str>, bits: &mut Bits) {
    let Some(key) = key else {
        bits.put(0, 6);
        return;
    };
    if let Some(index) = HEROES
        .iter()
        .position(|hero| *hero == key)
        .filter(|index| *index < 62)
    {
        bits.put(index + 1, 6);
        return;
    }
    // Swift: filters whole Characters, so a letter with a mark on it is no letter of the key's.
    let lowered = key.to_lowercase();
    let letters = lowered
        .graphemes(true)
        .filter_map(|character| key_letter(single(character)?));
    let letters: Vec<usize> = letters.take(32).collect();
    bits.put(63, 6);
    bits.put(letters.len().max(1) - 1, 5);
    for letter in if letters.is_empty() {
        &[0][..]
    } else {
        &letters[..]
    } {
        bits.put(*letter, 6);
    }
}

fn key_letter(character: char) -> Option<usize> {
    KEY_LETTERS
        .iter()
        .position(|letter| char::from(*letter) == character)
}

/// The hero: none inside is the most-played; none outside, a code that isn't one.
fn hero(bits: &mut Bits) -> Option<Option<String>> {
    let index = bits.take(6)?;
    if index == 0 {
        return Some(None);
    }
    if index < 63 {
        return HEROES.get(index - 1).map(|hero| Some((*hero).into()));
    }
    let length = bits.take(5)?;
    let mut key = String::with_capacity(length + 1);
    for _ in 0..=length {
        key.push(char::from(*KEY_LETTERS.get(bits.take(6)?)?));
    }
    Some(Some(key))
}

// The characters.

/// Luhn mod N over the code's characters: catches any one character mistyped, and most pairs swapped.
pub fn check(symbols: &[usize]) -> usize {
    let n = ALPHABET.len();
    let mut factor = 2;
    let mut sum = 0;
    for symbol in symbols.iter().rev() {
        let addend = factor * symbol;
        sum += addend / n + addend % n;
        factor = if factor == 2 { 1 } else { 2 };
    }
    (n - sum % n) % n
}

/// Fours, with a last single character kept with the group before it ("D7KQ-2M9X4").
pub fn group(text: &str) -> String {
    let count = text.chars().count();
    let mut grouped = String::with_capacity(text.len() + count / 4);
    for (at, character) in text.chars().enumerate() {
        if at > 0 && at % 4 == 0 && at + 1 < count {
            grouped.push('-');
        }
        grouped.push(character);
    }
    grouped
}

/// Bits, most significant first, and the 5-bit symbols they make.
#[derive(Clone, Default)]
struct Bits {
    bits: Vec<bool>,
    at: usize,
}

impl Bits {
    fn from_symbols(symbols: &[usize]) -> Self {
        let mut bits = Self::default();
        for symbol in symbols {
            bits.put(*symbol, 5);
        }
        bits
    }

    fn put(&mut self, value: usize, width: u32) {
        self.bits
            .extend((0..width).rev().map(|shift| value >> shift & 1 == 1));
    }

    fn append(&mut self, other: &Bits) {
        self.bits.extend_from_slice(&other.bits);
    }

    fn len(&self) -> usize {
        self.bits.len()
    }

    /// The next `width` bits as bits of their own.
    fn slice(&mut self, width: usize) -> Option<Bits> {
        let part = self.bits.get(self.at..self.at + width)?;
        self.at += width;
        Some(Bits {
            bits: part.to_vec(),
            at: 0,
        })
    }

    fn take(&mut self, width: u32) -> Option<usize> {
        let part = self.bits.get(self.at..self.at + width as usize)?;
        self.at += width as usize;
        Some(
            part.iter()
                .fold(0, |value, bit| value << 1 | usize::from(*bit)),
        )
    }

    fn rest(&self) -> usize {
        self.bits.len() - self.at
    }

    fn rest_is_zero(&self) -> bool {
        !self.bits[self.at..].contains(&true)
    }

    fn symbols(&self) -> Vec<usize> {
        self.bits
            .chunks(5)
            .map(|five| {
                let value = five
                    .iter()
                    .fold(0, |value, bit| value << 1 | usize::from(*bit));
                value << (5 - five.len())
            })
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A seeded generator, so a failing card can be found again (Swift: DiscordCardTests.Dice).
    pub(crate) struct Dice {
        pub seed: u64,
    }

    impl Dice {
        pub fn next(&mut self) -> u64 {
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 7;
            self.seed ^= self.seed << 17;
            self.seed
        }
        pub fn int(&mut self, count: usize) -> usize {
            (self.next() % count as u64) as usize
        }
        pub fn coin(&mut self) -> bool {
            self.int(2) == 1
        }
        pub fn pick<T: Clone>(&mut self, list: &[T]) -> T {
            list[self.int(list.len())].clone()
        }
    }

    fn random_hero(dice: &mut Dice) -> Option<String> {
        match dice.int(4) {
            0 => None,
            1 => Some(format!("new-hero-{}", dice.int(99))),
            _ => Some(dice.pick(&HEROES).into()),
        }
    }

    fn random_piece(dice: &mut Dice) -> CardPiece {
        match dice.int(8) {
            0 => CardPiece::Highlights,
            1 => CardPiece::Moment(dice.pick(CardMoment::ALL)),
            2 => CardPiece::Rank(dice.pick(RankLine::ALL)),
            3 => CardPiece::Record {
                period: dice.pick(CareerPeriod::ALL),
                mode: dice.pick(RecordMode::ALL),
                win_rate: dice.coin(),
            },
            4 => {
                let key = random_hero(dice);
                CardPiece::Hero(key, dice.pick(HeroLine::ALL))
            }
            5 => CardPiece::Best(dice.pick(BestLine::ALL)),
            6 => CardPiece::Tonight(dice.pick(TonightLine::ALL)),
            _ => CardPiece::Title(dice.pick(TitleLine::ALL)),
        }
    }

    /// A card made at random, every part of it one a code can carry (Swift: DiscordCardTests.randomDesign).
    pub(crate) fn random_design(dice: &mut Dice) -> DiscordCardDesign {
        let names = [
            "",
            "Late nights",
            "Climber 2",
            "Über ✨ card",
            "한국어 카드",
            "a-b'c.d,e!f?g&h:i(j)k/l+m#n*o_p~",
            "🔥🔥🔥",
            "Tank & Spank",
            "x",
            "ALL CAPS 99",
        ];
        let mut design = DiscordCardDesign::new("x", dice.pick(&names));
        design.line_one = (0..dice.int(6)).map(|_| dice.pick(LineOne::ALL)).collect();
        if design.line_one.contains(&LineOne::Phrase) {
            let mut phrase = LinePhrase::new(dice.pick(PhraseWords::ALL));
            match dice.int(4) {
                1 => phrase.blank = PhraseBlank::Hero(random_hero(dice).unwrap_or("juno".into())),
                2 => phrase.blank = PhraseBlank::Rank(dice.pick(&DIVISIONS).into()),
                3 => phrase.blank = PhraseBlank::Role(dice.pick(&Role::ALL)),
                _ => {}
            }
            // A hero spelt out too long for its record travels as Auto.
            if matches!(&phrase.blank, PhraseBlank::Hero(key) if !HEROES.contains(&key.as_str()) && key.len() > 7)
            {
                phrase.blank = PhraseBlank::Auto;
            }
            design.phrase = Some(phrase);
        }
        design.line_two = (0..dice.int(8))
            .map(|_| CardLine {
                piece: random_piece(dice),
                second: dice.coin().then(|| random_piece(dice)),
                in_match: dice.coin(),
            })
            .collect();
        if dice.coin() {
            let pictures = (0..dice.int(8)).map(|_| {
                if dice.int(8) == 7 {
                    if dice.int(3) == 0 {
                        CardPicture::Art(dice.pick(CardArt::ALL))
                    } else {
                        CardPicture::Hero(random_hero(dice).unwrap_or("ana".into()))
                    }
                } else {
                    dice.pick(&PICTURES)
                }
            });
            design.pictures = Some(pictures.collect());
        }
        design.badges = (0..dice.int(4))
            .map(|_| dice.pick(CardBadge::ALL))
            .collect();
        design.timer = if dice.coin() {
            CardTimer::Session
        } else {
            CardTimer::Match
        };
        design.button = dice.pick(&BUTTONS);
        design.party = dice.pick(&PARTIES);
        design.pace = if dice.coin() {
            dice.pick(&DiscordCardDesign::PACES)
        } else {
            20 + dice.int(480) as i64
        };
        design.rank = dice.pick(&RANKS);
        design
    }

    /// The design a code gives, under the id of the one it was made from.
    fn read_as(code: &str, design: &DiscordCardDesign) -> Option<DiscordCardDesign> {
        decode(code).map(|mut read| {
            read.id = design.id.clone();
            read
        })
    }
    fn back(design: &DiscordCardDesign) -> Option<DiscordCardDesign> {
        read_as(&encode(design), design)
    }
    fn letters(design: &DiscordCardDesign) -> usize {
        encode(design).chars().filter(|c| *c != '-').count()
    }
    fn lines<const N: usize>(pieces: [CardPiece; N]) -> Vec<CardLine> {
        pieces.into_iter().map(CardLine::new).collect()
    }
    fn standard() -> DiscordCardDesign {
        DiscordCardDesign::standard().clone()
    }
    fn grinder() -> DiscordCardDesign {
        DiscordCardDesign::ready_made()[3].clone()
    }

    /// A code made by hand, bit by bit, as a later version would (no dashes).
    fn code(parts: &[(usize, u32)]) -> String {
        let mut bits = Bits::default();
        for (value, width) in parts {
            bits.put(*value, *width);
        }
        let mut symbols = bits.symbols();
        symbols.push(check(&symbols));
        symbols.iter().map(|s| char::from(ALPHABET[*s])).collect()
    }

    #[test]
    fn every_choice_comes_back() {
        // Every choice and the name come back exactly, for thousands of cards made at random (and the ready-made
        // ones).
        let mut dice = Dice {
            seed: 0x9E37_79B9_7F4A_7C15,
        };
        let mut designs = DiscordCardDesign::ready_made().to_vec();
        designs.extend((0..5000).map(|_| random_design(&mut dice)));
        for design in designs {
            assert!(fits(&design), "{design:?}");
            assert_eq!(back(&design).as_ref(), Some(&design), "{}", encode(&design));
        }
    }

    #[test]
    fn a_shared_name_keeps_no_hidden_marks() {
        // No direction or invisible marks (it can't read as another), and emoji keep their joiner.
        let marked = DiscordCardDesign::new("m", "evil\u{202E}cod\u{200B}e 👩\u{200D}💻");
        assert_eq!(
            decode(&encode(&marked)).map(|read| read.name).as_deref(),
            Some("evilcode 👩\u{200D}💻")
        );
    }

    #[test]
    fn codes_are_short_and_read_as_typed() {
        // Short: Default is five characters; a card with three lines and a short name about fifteen.
        assert_eq!(encode(DiscordCardDesign::standard()).chars().count(), 5);
        let mut grinder = grinder();
        grinder.name = "Grind".into();
        let code = encode(&grinder);
        assert!(letters(&grinder) <= 15, "{code}");
        assert!(
            code.bytes().all(|c| ALPHABET.contains(&c) || c == b'-'),
            "{code}"
        );
        // Read the way people type: any case, without the dashes or with spaces, O for 0 and I or L for 1.
        let plain = code.replace('-', "");
        let sloppy = plain.to_lowercase().replace('0', "o").replace('1', "l");
        let typed = decode(&sloppy).unwrap_or(standard());
        assert_eq!(
            back(&typed).map(|read| read.line_two),
            Some(grinder.line_two.clone())
        );
        let spaced: Vec<String> = plain.chars().map(String::from).collect();
        assert!(decode(&spaced.join(" ")).is_some());
        // A mistyped character is refused, wherever it is and whatever it became: never another card.
        for position in 0..plain.len() {
            for other in ALPHABET
                .iter()
                .filter(|c| **c != plain.as_bytes()[position])
            {
                let mut typo = plain.clone().into_bytes();
                typo[position] = *other;
                let typo = String::from_utf8(typo).unwrap();
                assert_eq!(decode(&typo), None, "{plain} → {typo}");
            }
        }
        // A character missing or one too many: refused.
        assert_eq!(decode(&plain[..plain.len() - 1]), None);
        assert_eq!(decode(&plain[1..]), None);
        for bad in ["", "U", "hello world", "0", &format!("{plain}Z")] {
            assert_eq!(decode(bad), None, "{bad}");
        }
        assert_eq!(group("ABCDEFGHJ"), "ABCD-EFGHJ");
        assert_eq!(group("ABCDEFGH"), "ABCD-EFGH");
        assert_eq!(group("ABC"), "ABC");
    }

    #[test]
    fn pictures_and_titles_come_back() {
        // The Extra pictures come back as themselves, a few characters each; a hero whose key starts with a dash
        // (none does) reads as a hero.
        let mut extra = standard();
        extra.pictures = Some(
            CardArt::ALL
                .iter()
                .map(|art| CardPicture::Art(*art))
                .collect(),
        );
        assert_eq!(back(&extra).as_ref(), Some(&extra));
        assert!(
            letters(&extra) - letters(DiscordCardDesign::standard()) <= 18,
            "{}",
            encode(&extra)
        );
        // Every title, the newest included, in its three bits.
        let mut titled = standard();
        let titles = TitleLine::ALL.iter().take(6);
        titled.line_two = titles
            .map(|title| CardLine::new(CardPiece::Title(*title)))
            .collect();
        assert_eq!(back(&titled).as_ref(), Some(&titled));
        titled.line_two = lines([CardPiece::Title(TitleLine::CardboardSupport)]);
        assert_eq!(back(&titled).as_ref(), Some(&titled));
        assert!(TitleLine::ALL.len() <= 8);
        let mut odd = standard();
        odd.pictures = Some(vec![CardPicture::Hero("-x".into())]);
        assert_eq!(
            back(&odd).and_then(|read| read.pictures),
            Some(vec![CardPicture::Hero("-x".into())])
        );
    }

    /// Codes in friends' hands can't be called back: the format and its tables only ever grow.
    #[test]
    fn frozen_codes() {
        let same =
            |code: &str, design: &DiscordCardDesign| read_as(code, design).as_ref() == Some(design);
        let mut odd = DiscordCardDesign::new("x", "Late nights ✨");
        odd.line_one = vec![LineOne::Rank, LineOne::Main];
        odd.line_two = vec![
            CardLine {
                piece: CardPiece::Hero(Some("juno".into()), HeroLine::Hours),
                second: Some(CardPiece::Record {
                    period: CareerPeriod::Week,
                    mode: RecordMode::Competitive,
                    win_rate: true,
                }),
                in_match: false,
            },
            CardLine::new(CardPiece::Title(TitleLine::CardboardSupport)),
        ];
        odd.pictures = Some(vec![
            CardPicture::Art(CardArt::JetpackCat),
            CardPicture::Hero("ana".into()),
            CardPicture::RankEmblem,
        ]);
        odd.badges = vec![CardBadge::Mac, CardBadge::Recall];
        odd.timer = CardTimer::Session;
        odd.button = Some(SecondButton::HeroPage);
        odd.party = PartyChoice::NoCount;
        odd.pace = 33;
        odd.rank = RankChoice::Role(Role::Support);
        let mut cards = DiscordCardDesign::ready_made()[..5].to_vec();
        cards.push(odd);
        // The preview builds' codes (format 0), and today's.
        let preview = [
            "1200V",
            "3893-4M00H",
            "3G0A-4190-450T-0Y",
            "3D1C-B600K",
            "3MAK-AM00G",
            "2HBN-MFTM-TQZW-682W-2YDT-X116-XP0T-2G74-KMA9-GF02-EA09",
        ];
        let today = [
            "9200K",
            "B893-4M009",
            "BG0A-4190-450T-0E",
            "BD1C-B600B",
            "BMAK-AM008",
            "AHBN-MFDA-DBZY-341E-1F6X-EGGK-EV0D-183J-9T54-R7G1-750H",
        ];
        for (index, card) in cards.iter().enumerate() {
            assert!(
                same(preview[index], card),
                "{}: {}",
                card.id,
                preview[index]
            );
            assert!(same(today[index], card), "{}: {}", card.id, today[index]);
            assert_eq!(encode(card), today[index], "{}", card.id);
        }
        // The ready-made cards are frozen: each one's code is pinned (Private profile came with format 1).
        let ids: Vec<&str> = DiscordCardDesign::ready_made()
            .iter()
            .map(|d| d.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["default", "climber", "main", "grinder", "showoff", "private"]
        );
        assert_eq!(
            encode(DiscordCardDesign::private_profile()),
            "BRPD-N2P0-D004"
        );
        assert!(same("BRPD-N2P0-D004", DiscordCardDesign::private_profile()));
        // The tables a code indexes: new values only at the end, the hero list never (a new hero is spelt out).
        {
            use LineOne::*;
            assert_eq!(
                LineOne::ALL,
                [Name, NameAndTitle, Main, Rank, PlaceOnly, Phrase]
            );
        }
        assert_eq!(PhraseWords::ALL.len(), 26);
        assert_eq!(
            CardBadge::ALL,
            [CardBadge::Rank, CardBadge::Mac, CardBadge::Recall]
        );
        {
            use CardMoment::*;
            assert_eq!(
                CardMoment::ALL,
                [RankChange, NewBest, SeasonHigh, Milestone, Comeback, NewSeason]
            );
        }
        {
            use RankLine::*;
            assert_eq!(RankLine::ALL, [Current, Climb, Peak, All, Change]);
        }
        {
            use RecordMode::*;
            assert_eq!(RecordMode::ALL, [Competitive, QuickPlay, Both]);
        }
        {
            use HeroLine::*;
            assert_eq!(HeroLine::ALL, [Main, Hours, Role, WinRate]);
        }
        {
            use TonightLine::*;
            assert_eq!(TonightLine::ALL, [Matches, Nights, Week]);
        }
        {
            use BestLine::*;
            assert_eq!(
                BestLine::ALL,
                [Eliminations, Damage, Healing, KillStreak, Multikill, New]
            );
        }
        {
            use CareerPeriod::*;
            assert_eq!(CareerPeriod::ALL, [Last, Today, Week, Season, All]);
        }
        {
            use TitleLine::*;
            assert_eq!(
                TitleLine::ALL,
                [
                    Endorsement,
                    Hours,
                    RoleMain,
                    Flex,
                    OneTrick,
                    Century,
                    CardboardSupport
                ]
            );
        }
        {
            use SecondButton::*;
            assert_eq!(SecondButton::ALL, [CareerProfile, HeroPage, PatchNotes]);
        }
        assert_eq!(DiscordCardDesign::PACES, [20, 45, 60, 120, 300]);
        let art: Vec<char> = CardArt::ALL.iter().map(|art| art.letter()).collect();
        assert_eq!(art, ['j', 'w', 'c']);
        assert_eq!(
            HEROES.join(","),
            "ana,anran,ashe,baptiste,bastion,brigitte,cassidy,dmon,doctrine,domina,doomfist,dva,echo,emre,freja,genji,hanzo,hazard,illari,jetpack-cat,junker-queen,junkrat,juno,kiriko,lifeweaver,lucio,mauga,mei,mercy,mizuki,moira,orisa,pharah,ramattra,reaper,reinhardt,roadhog,shion,sierra,sigma,sojourn,soldier-76,sombra,symmetra,torbjorn,tracer,vendetta,venture,widowmaker,winston,wrecking-ball,wuyang,zarya,zenyatta"
        );
        let none = [(0, 1), (0, 1), (0, 1), (0, 1), (0, 6)];
        // A newer format: told as such, not as no card.
        assert_eq!(
            read(&code(&[&[(2, 2), (0, 3)][..], &none[..]].concat())),
            Read::Newer
        );
        assert_eq!(read(&code(&[(3, 2), (5, 7)])), Read::Newer);
        // Parts a later version adds are read past, the rest kept: a piece (topic 7, then 1), a Line 1 kind (7), a
        // picture (a hero numbered 0), a badge (3), a value past a list's end, and records after the name.
        #[rustfmt::skip]
        let later = code(&[
            (1, 2), (3, 3),
            (7, 3), (1, 1), (3, 4), (5, 6), (0b10101, 5), (1, 1), (0, 1),
            (2, 3), (7, 3), (1, 1), (0, 1),
            (2, 3), (2, 3), (1, 1), (1, 1), (7, 3), (1, 1), (2, 4), (0, 6),
            (1, 1), (2, 3), (7, 3), (1, 4), (0, 6), (3, 3),
            (1, 1), (1, 3), (7, 3), (0, 6), (2, 4), (3, 6), (0b111, 3),
            (1, 1), (2, 2), (3, 2), (1, 4), (0, 6), (1, 2),
            (0, 1), (0, 6), (5, 4), (8, 6), (0xAB, 8),
        ]);
        let Read::Card(card) = read(&later) else {
            panic!("{later}")
        };
        assert_eq!(card.line_two, lines([CardPiece::Rank(RankLine::Peak)]));
        assert_eq!(card.line_one, [LineOne::Rank]);
        assert_eq!(card.pictures, None);
        assert_eq!(card.badges, [CardBadge::Mac]);
        // Pasted the way messages carry it: in a sentence, any dash, quotes, a line break, full-width letters.
        let grinder = today[3];
        let wide = |c: char| match c {
            '-' => '－',
            c => char::from_u32(c as u32 + 0xFEE0).unwrap(),
        };
        for pasted in [
            format!("Here’s my card: `{grinder}` :)"),
            format!("{}\n–{}", &grinder[..4], &grinder[5..]),
            format!("\"{}\"", grinder.replace('-', "—")),
            grinder.chars().map(wide).collect(),
        ] {
            assert!(
                same(&pasted, &DiscordCardDesign::ready_made()[3]),
                "{pasted}"
            );
        }
    }

    #[test]
    fn a_phrase_and_its_blank_come_back() {
        let mut design = DiscordCardDesign::new("p", "");
        design.line_one = vec![LineOne::Phrase];
        for (words, hero) in [
            (PhraseWords::Practicing, "wrecking-ball"),
            (PhraseWords::FearMy, "wrecking-ball"),
        ] {
            design.phrase = Some(LinePhrase {
                words,
                blank: PhraseBlank::Hero(hero.into()),
            });
            let back = decode(&encode(&design)).unwrap();
            assert_eq!(back.phrase, design.phrase);
            assert_eq!(back.line_one, [LineOne::Phrase]);
        }
    }

    #[test]
    fn the_later_lines_come_back() {
        // In a share code: a later part (part 1) that an older version reads past.
        let mut card = DiscordCardDesign::new("m", "Fun");
        let more = MoreLine::ALL.iter().take(7);
        card.line_two = more
            .map(|line| CardLine::new(CardPiece::More(*line)))
            .collect();
        assert_eq!(
            decode(&encode(&card)).map(|read| read.line_two),
            Some(card.line_two.clone())
        );
        card.line_two = vec![CardLine {
            second: Some(CardPiece::Hero(None, HeroLine::Main)),
            ..CardLine::new(CardPiece::More(MoreLine::SeasonEnds))
        }];
        assert_eq!(
            decode(&encode(&card)).map(|read| read.line_two),
            Some(card.line_two.clone())
        );
        use MoreLine::*;
        assert_eq!(
            MoreLine::ALL,
            [
                WeekHero,
                ComfortPick,
                CursedOn,
                NextMilestone,
                TonightPick,
                Cheating,
                Duo,
                SeasonEnds
            ]
        );
    }

    // What follows is not in Swift's tests.

    /// The encoder against the format written out by hand: a later line, and Line 1's phrase as record 1.
    #[test]
    fn a_code_is_the_bits_the_format_says() {
        let mut design = DiscordCardDesign::new("m", "Hi 5!é");
        design.line_one = vec![LineOne::Phrase];
        design.phrase = Some(LinePhrase {
            words: PhraseWords::FearMy,
            blank: PhraseBlank::Hero("juno".into()),
        });
        design.line_two = lines([CardPiece::More(MoreLine::Duo)]);
        design.pace = 33;
        #[rustfmt::skip]
        let by_hand = code(&[
            (1, 2),
            (1, 3), (7, 3), (1, 1), (1, 4), (5, 6), (6, 5), (1, 1), (0, 1),
            (1, 1), (1, 3), (5, 3),
            (0, 1),
            (0, 1),
            (1, 1), (0, 1), (1, 2), (0, 2), (7, 3), (5, 3), (33, 9),
            (6, 6), (27, 5), (8, 5), (9, 5), (0, 5), (28, 5), (5, 4), (29, 5), (4, 4), (30, 5), (0xE9, 21),
            (1, 4), (13, 6), (24, 5), (1, 2), (23, 6),
        ]);
        assert_eq!(encode(&design).replace('-', ""), by_hand);
        assert_eq!(read_as(&by_hand, &design), Some(design));
    }

    #[test]
    fn what_does_not_fit_is_cut_not_refused() {
        let mut long = standard();
        long.name = "é".repeat(70);
        long.line_two = lines(std::array::from_fn::<_, 9, _>(|_| CardPiece::Highlights));
        long.line_one = vec![LineOne::Main; 9];
        long.badges = vec![CardBadge::Mac; 5];
        long.pace = 4000;
        assert!(!fits(&long));
        let read = decode(&encode(&long)).unwrap();
        assert_eq!(read.name, "é".repeat(63));
        assert_eq!(
            (read.line_two.len(), read.line_one.len(), read.badges.len()),
            (7, 7, 3)
        );
        assert_eq!(read.pace, 511);
        long.pace = -5;
        assert_eq!(decode(&encode(&long)).map(|read| read.pace), Some(0));
        // A hero's key spelt out keeps its letters only, 32 at most; one with none left is "a".
        let key = |key: &str| {
            let mut design = standard();
            design.pictures = Some(vec![CardPicture::Hero(key.into())]);
            decode(&encode(&design)).and_then(|read| read.pictures)
        };
        assert_eq!(
            key("New Hero_2!"),
            Some(vec![CardPicture::Hero("newhero2".into())])
        );
        assert_eq!(key("ÉÉ"), Some(vec![CardPicture::Hero("a".into())]));
        assert_eq!(
            key(&"z".repeat(40)),
            Some(vec![CardPicture::Hero("z".repeat(32))])
        );
        // A letter with a mark on it is one character, and not a letter of the key's.
        assert_eq!(key("a\u{301}b"), Some(vec![CardPicture::Hero("b".into())]));
        // A phrase whose hero is too long for its record travels as Auto; without a phrase, Line 1 loses the word.
        let mut phrased = DiscordCardDesign::new("p", "");
        phrased.line_one = vec![LineOne::Name, LineOne::Phrase];
        phrased.phrase = Some(LinePhrase {
            words: PhraseWords::Learning,
            blank: PhraseBlank::Hero("a-hero-of-later".into()),
        });
        let read = decode(&encode(&phrased)).unwrap();
        assert_eq!(read.phrase, Some(LinePhrase::new(PhraseWords::Learning)));
        phrased.phrase = None;
        assert_eq!(
            decode(&encode(&phrased)).map(|read| read.line_one),
            Some(vec![LineOne::Name])
        );
    }

    /// Whatever the characters, a code is a card or it isn't: nothing read from one can stop the program.
    #[test]
    fn any_characters_are_safe_to_read() {
        let mut dice = Dice { seed: 0xC0DE };
        let mut cards = 0;
        for round in 0..20_000 {
            let mut symbols: Vec<usize> = (0..1 + dice.int(40)).map(|_| dice.int(32)).collect();
            // Most as formats this version reads (the first two bits).
            if round % 4 != 0 {
                symbols[0] %= 16;
            }
            symbols.push(check(&symbols));
            let text: String = symbols.iter().map(|s| char::from(ALPHABET[*s])).collect();
            if let Read::Card(card) = read(&text) {
                assert!(fits(&card), "{text}");
                assert_eq!(
                    decode(&encode(&card)).map(|again| again.line_two),
                    Some(card.line_two)
                );
                cards += 1;
            }
        }
        assert!(cards > 0);
        for odd in [
            "\u{301}",
            "ǰ",
            "ß",
            "A\u{301}A",
            "９２００Ｋ",
            "9200\u{0}K",
            "🔥9200K",
            "----",
            "   ",
        ] {
            let _ = read(odd);
        }
        assert_eq!(read_as("９２００Ｋ", &standard()), Some(standard()));
        assert!(matches!(read("ı２00K 9200k"), Read::Card(_)));
    }
}
