//! Follows the log's events (Swift: PresenceTracker, PlayedRun). Pure: the clock comes in, so the tests can move it.

use crate::event::{PresenceEvent, VoiceChannel};
use crate::{random_id, Millis};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// A team channel closing sooner was a match loading and backed out of (two to seven seconds). The timer still starts
/// at the join.
pub const HOLD: Millis = 10_000;
/// The team's channel joined again this soon, with no results between, is the same match (a reconnect).
const REJOIN: Millis = 120_000;

/// Where the player is, as far as the log says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresenceState {
    /// No signal (yet): the menus are not reached, or the player has voice chat off, so nothing is claimed.
    #[default]
    Unknown,
    Menu,
    Match {
        since: Millis,
    },
}

/// The group's voice chat: how many are in it (the player included) and its channel. The log never names the group
/// itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupVoice {
    pub count: usize,
    pub channel: String,
    /// Random, made when the game joins the channel: nothing derived from the channel's short id leaves this
    /// computer.
    pub party: String,
}

/// The group's channel, the other players in it, and the random party id the card uses for it.
#[derive(Debug)]
struct Party {
    id: String,
    voices: HashSet<String>,
    card: String,
}

#[derive(Debug)]
pub struct PresenceTracker {
    /// Lines older than this belong to an earlier run of the game (a log not yet started over).
    not_before: Millis,
    voice_ready: bool,
    /// The menus were reached at some point this run (a game that crashed at launch never gets there).
    reached_menus: bool,
    /// Voice chat is on as a whole (Channel Enabled).
    chat_on: bool,
    /// A line of this run was read: a log that says nothing can't count matches.
    heard: bool,
    /// The player was in the group's voice this run, where matches go untold: the count is unknown then.
    grouped: bool,
    channel: Option<VoiceChannel>,
    /// A team channel just left before its results: when it was joined, and left. Joined again within two minutes,
    /// with no result between, it's the same match (a reconnect).
    left: Option<(Millis, Millis)>,
    /// The game asked for the team's channel and no channel line followed: no menus are claimed until one does.
    team_asked: bool,
    /// Another player's voice has joined since the channel before this one closed.
    others: bool,
    /// The match's results are showing (the team's channel stays open a while longer).
    over: bool,
    since: Option<Millis>,
    /// The voice channel last asked for (its kind and id).
    joined: Option<(VoiceChannel, String)>,
    party: Option<Party>,
    /// The group's channel was joined again: the first voice named starts its list over.
    renaming: bool,
    /// The player is moving their own voice to another channel (it goes through none on the way).
    choosing: bool,
    /// The channel is the player's own choice, not where the game put them.
    chosen: bool,
    /// Where the player was when they chose another voice: that moves no one, so a match goes on.
    kept: Option<PresenceState>,
    /// Matches in this run, each counted once.
    played: usize,
    counted: Option<Millis>,
    /// Matches before the computer slept past a night's end: tonight's count starts after them.
    night_base: usize,
    /// Lines of this run read that said something (the support report).
    events: usize,
}

/// Swift: `init(notBefore: .distantPast)`, every line counts.
impl Default for PresenceTracker {
    fn default() -> Self {
        Self::new(Millis::MIN)
    }
}

impl PresenceTracker {
    pub fn new(not_before: Millis) -> Self {
        Self {
            not_before,
            voice_ready: false,
            reached_menus: false,
            chat_on: false,
            heard: false,
            grouped: false,
            channel: None,
            left: None,
            team_asked: false,
            others: false,
            over: false,
            since: None,
            joined: None,
            party: None,
            renaming: false,
            choosing: false,
            chosen: false,
            kept: None,
            played: 0,
            counted: None,
            night_base: 0,
            events: 0,
        }
    }

    pub fn not_before(&self) -> Millis {
        self.not_before
    }
    pub fn voice_ready(&self) -> bool {
        self.voice_ready
    }
    pub fn reached_menus(&self) -> bool {
        self.reached_menus
    }
    /// Whether a line of this run was read at all.
    pub fn heard(&self) -> bool {
        self.heard
    }
    pub fn grouped(&self) -> bool {
        self.grouped
    }
    pub fn channel(&self) -> Option<VoiceChannel> {
        self.channel
    }
    pub fn others(&self) -> bool {
        self.others
    }
    pub fn over(&self) -> bool {
        self.over
    }
    pub fn chosen(&self) -> bool {
        self.chosen
    }
    pub fn played(&self) -> usize {
        self.played
    }
    pub fn events(&self) -> usize {
        self.events
    }

    /// The matches of tonight in this run, the one going on included.
    pub fn tonight(&self, now: Millis) -> usize {
        self.matches(now).saturating_sub(self.night_base)
    }

    /// The computer woke: the match it was in is over, and past a night's end tonight's count starts over.
    pub fn slept(&mut self, time: Millis, new_night: bool) {
        // The match it fell asleep in counts.
        if let Some(since) = self.uncounted(time) {
            self.count(since);
        }
        self.channel = None;
        self.since = None;
        self.others = false;
        self.over = false;
        self.kept = None;
        self.left = None;
        self.team_asked = false;
        self.choosing = false;
        self.chosen = false;
        if new_night {
            self.night_base = self.played;
        }
    }

    /// The matches of this run of the game, the one going on included.
    pub fn matches(&self, now: Millis) -> usize {
        self.played + usize::from(self.uncounted(now).is_some())
    }

    /// The same; none when the log can't tell (nothing read, or the group's voice, where matches go untold).
    pub fn known_matches(&self, now: Millis) -> Option<usize> {
        (self.heard && !self.grouped).then(|| self.matches(now))
    }

    /// The match going on, when it isn't in `played` yet.
    fn uncounted(&self, now: Millis) -> Option<Millis> {
        match self.state(now) {
            PresenceState::Match { since } if Some(since) != self.counted => Some(since),
            _ => None,
        }
    }

    fn count(&mut self, since: Millis) {
        self.played += 1;
        self.counted = Some(since);
    }

    pub fn apply(&mut self, event: &PresenceEvent) {
        use PresenceEvent::*;
        let Some(time) = event.time() else {
            // The log started over: a new run, though the lines told so far stay counted.
            self.forget();
            self.played = 0;
            self.counted = None;
            self.night_base = 0;
            self.heard = false;
            self.grouped = false;
            self.reached_menus = false;
            self.chat_on = false;
            return;
        };
        if time < self.not_before {
            return;
        }
        self.heard = true;
        self.events += 1;
        if let Some(since) = self.uncounted(time) {
            self.count(since);
        }
        match event {
            Reset => {}
            VoiceReady(_) => {
                self.voice_ready = true;
                self.reached_menus = true;
            }
            VoiceOff(_) => self.voice_ready = false,
            // Every flag off while chat stays on is the player's choice, not the game closing: the match goes on.
            VoiceClosed(_) => {
                if self.chat_on && self.channel.is_some() {
                    self.voice_ready = false;
                } else {
                    self.forget();
                }
            }
            ChatEnabled(on, _) => self.chat_on = *on,
            MatchOver(_) => {
                if self.channel == Some(VoiceChannel::Team) {
                    self.over = true;
                    // A match with nobody else in team voice still ends with its results: it counts.
                    if let Some(since) = self.since {
                        if time - since >= HOLD && Some(since) != self.counted {
                            self.count(since);
                        }
                    }
                }
                // A match kept through the player's own voice choice is over too.
                if self.keeps_match() {
                    self.kept = self.voice_ready.then_some(PresenceState::Menu);
                }
            }
            MatchChatClosed(_) => {
                if self.keeps_match() {
                    self.kept = None;
                }
            }
            Switching { by_player, .. } => {
                // Only a match is kept: menus are never claimed from a voice the player chose.
                if *by_player && !self.choosing {
                    let place = self.state(time);
                    self.kept = matches!(place, PresenceState::Match { .. }).then_some(place);
                }
                self.choosing = *by_player;
            }
            Member { channel, who, .. } => {
                // A team's voice: the group's or match-wide channel's players are not one (a custom game talks
                // match-wide).
                let elsewhere = self
                    .joined
                    .as_ref()
                    .is_some_and(|(kind, id)| id == channel && *kind != VoiceChannel::Team);
                if !elsewhere {
                    self.others = true;
                }
                if let Some(party) = self.party.as_mut().filter(|p| p.id == *channel) {
                    if self.renaming {
                        party.voices.clear();
                        self.renaming = false;
                    }
                    party.voices.insert(who.clone());
                }
            }
            MemberLeft { channel, who, .. } => {
                if let Some(party) = self.party.as_mut().filter(|p| p.id == *channel) {
                    party.voices.remove(who);
                }
            }
            // The game leaves every channel before it joins one, and names who is in the new one after.
            Joining { kind, id, .. } => {
                self.joined = Some((*kind, id.clone()));
                if *kind == VoiceChannel::Team {
                    self.team_asked = true;
                }
                if *kind == VoiceChannel::Party {
                    // The same group's channel again keeps its voices until the game names them anew (the first one
                    // it names); another channel starts with none.
                    if self.party.as_ref().is_none_or(|p| p.id != *id) {
                        self.party = Some(Party {
                            id: id.clone(),
                            voices: HashSet::new(),
                            // In capitals, as Swift's UUID().uuidString writes it: Discord gets it as it is.
                            card: random_id().to_uppercase(),
                        });
                    }
                    self.renaming = true;
                }
            }
            Channel(next, _) => self.enter(*next, time),
        }
    }

    fn enter(&mut self, next: Option<VoiceChannel>, time: Millis) {
        // The player's own switch passes through no channel: that is not leaving anything.
        if next.is_none() && self.choosing {
            return;
        }
        if next.is_some() {
            self.team_asked = false;
        }
        if next == Some(VoiceChannel::Party) {
            self.grouped = true;
        }
        // The same channel again keeps its first time; another ends what the results said (a group goes to the team's
        // channel and back).
        if next != self.channel {
            if self.channel == Some(VoiceChannel::Team) {
                // A match left before its results: remembered, so a quick rejoin is the same match.
                self.left = self
                    .since
                    .filter(|since| !self.over && self.others && time - since >= HOLD)
                    .map(|since| (since, time));
            }
            self.channel = next;
            self.since = next.map(|_| time);
            self.over = false;
            if next == Some(VoiceChannel::Team) {
                if let Some((since, at)) = self.left {
                    if time - at < REJOIN {
                        self.since = Some(since);
                    }
                }
            }
            // Only a quick drop through no channel is a rejoin: any other channel ends what was left.
            if next.is_some() {
                self.left = None;
            }
        }
        if next.is_none() {
            self.others = false;
            self.over = false;
        } else {
            self.chosen = self.choosing;
            self.choosing = false;
            // Where the game puts the player is a new place; what they were keeping is over.
            if !self.chosen {
                self.kept = None;
            }
        }
    }

    /// The voice service went down: where the player is goes, what the run has counted stays.
    fn forget(&mut self) {
        self.voice_ready = false;
        self.channel = None;
        self.since = None;
        self.others = false;
        self.over = false;
        self.joined = None;
        self.party = None;
        self.choosing = false;
        self.chosen = false;
        self.kept = None;
        self.left = None;
        self.team_asked = false;
        self.renaming = false;
    }

    fn keeps_match(&self) -> bool {
        matches!(self.kept, Some(PresenceState::Match { .. }))
    }

    pub fn state(&self, now: Millis) -> PresenceState {
        // A match the player was in when they chose their voice goes on, with its own timer.
        if let Some(kept @ PresenceState::Match { .. }) = self.kept {
            return kept;
        }
        let place = self.channel_state(now);
        // In the group's voice a match can begin without a line, so menus are not kept there.
        if matches!(place, PresenceState::Match { .. }) || self.channel == Some(VoiceChannel::Party)
        {
            return place;
        }
        self.kept.unwrap_or(place)
    }

    /// The group's voice chat while the player is in it; nobody else in it is nothing to tell.
    pub fn group_voice(&self) -> Option<GroupVoice> {
        let party = self.party.as_ref()?;
        (self.channel == Some(VoiceChannel::Party) && !party.voices.is_empty()).then(|| {
            GroupVoice {
                count: party.voices.len() + 1,
                channel: party.id.clone(),
                party: party.card.clone(),
            }
        })
    }

    /// Where the channel alone says the player is.
    fn channel_state(&self, now: Millis) -> PresenceState {
        let menu_if = |yes: bool| {
            if yes {
                PresenceState::Menu
            } else {
                PresenceState::Unknown
            }
        };
        match self.channel {
            Some(VoiceChannel::Team) => {
                // The results are showing: the match is over, whatever the channel still says.
                if self.over {
                    return menu_if(self.voice_ready);
                }
                match self.since {
                    // A team channel with nobody else (the Range, bots) claims nothing.
                    Some(since) if now - since >= HOLD => {
                        if self.others {
                            PresenceState::Match { since }
                        } else {
                            PresenceState::Unknown
                        }
                    }
                    // Chosen by the player, it's a game already going on.
                    _ => menu_if(self.voice_ready && !self.chosen),
                }
            }
            // In a group the log says nothing of menus or matches: nothing is claimed.
            Some(VoiceChannel::Party) | Some(VoiceChannel::Other) => PresenceState::Unknown,
            // After a match: back to the menus. Chosen by the player (a custom game's match-wide voice), it says
            // nothing.
            Some(VoiceChannel::Match) => menu_if(self.voice_ready && !self.chosen),
            None => menu_if(self.voice_ready && !self.team_asked),
        }
    }

    /// Time until a team channel that is not held long enough yet counts as a match.
    pub fn next_change(&self, now: Millis) -> Option<Millis> {
        if self.channel != Some(VoiceChannel::Team) {
            return None;
        }
        self.since
            .map(|since| HOLD - (now - since))
            .filter(|rest| *rest > 0)
    }
}

/// One run of the game, as this computer saw it (kept in the history file, in Swift's shape: dates as text, the
/// sleep in seconds).
/// Swift: the sleep is a Double there; here it is whole milliseconds, so a finer fraction is rounded when read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayedRun {
    #[serde(with = "crate::time::iso8601")]
    pub start: Millis,
    #[serde(with = "crate::time::iso8601")]
    pub end: Millis,
    /// The matches the log counted; none when it wasn't followed (Basic).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matches: Option<i64>,
    /// How long the computer slept while the game was open; none when it didn't.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "seconds")]
    pub slept: Option<Millis>,
}

impl PlayedRun {
    /// The same game: within a second (older files keep fractions).
    pub fn same_start(&self, other: &PlayedRun) -> bool {
        (self.start - other.start).abs() < 1_000
    }
}

/// A time that may be missing, kept in the file as Swift's TimeInterval: seconds, with a fraction.
mod seconds {
    use crate::Millis;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        time: &Option<Millis>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match *time {
            // Whole seconds without ".0", as Swift writes them.
            Some(time) if time % 1_000 == 0 => serializer.serialize_i64(time / 1_000),
            Some(time) => serializer.serialize_f64(time as f64 / 1_000.0),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Millis>, D::Error> {
        let seconds = Option::<f64>::deserialize(deserializer)?;
        // A number no time can be (the cast keeps it in range) is still read: the file stays readable.
        Ok(seconds.map(|seconds| (seconds * 1_000.0).round() as Millis))
    }
}

#[cfg(test)]
mod tests {
    use super::PresenceState::{Menu, Unknown};
    use super::VoiceChannel::{Match, Other, Party, Team};
    use super::*;
    use PresenceEvent::*;

    fn after(s: f64) -> Millis {
        1_792_000_000_000 + (s * 1000.0) as Millis
    }
    fn matched(s: f64) -> PresenceState {
        PresenceState::Match { since: after(s) }
    }

    /// The events by seconds, as the Swift tests write them.
    struct Game(PresenceTracker);
    impl Game {
        fn new() -> Self {
            Game(PresenceTracker::default())
        }
        fn ready(s: f64) -> Self {
            let mut game = Self::new();
            game.apply(VoiceReady(after(s)));
            game
        }
        fn apply(&mut self, event: PresenceEvent) -> &mut Self {
            self.0.apply(&event);
            self
        }
        fn channel(&mut self, next: Option<VoiceChannel>, s: f64) -> &mut Self {
            self.apply(Channel(next, after(s)))
        }
        fn member(&mut self, channel: &str, who: &str, s: f64) -> &mut Self {
            self.apply(Member {
                channel: channel.into(),
                who: who.into(),
                time: after(s),
            })
        }
        /// Another player's voice, in a channel no join was seen for.
        fn mate(&mut self, s: f64) -> &mut Self {
            self.member("0", "mate", s)
        }
        fn left(&mut self, channel: &str, who: &str, s: f64) -> &mut Self {
            self.apply(MemberLeft {
                channel: channel.into(),
                who: who.into(),
                time: after(s),
            })
        }
        fn joining(&mut self, kind: VoiceChannel, id: &str, s: f64) -> &mut Self {
            self.apply(Joining {
                kind,
                id: id.into(),
                time: after(s),
            })
        }
        fn switching(&mut self, by_player: bool, s: f64) -> &mut Self {
            self.apply(Switching {
                by_player,
                time: after(s),
            })
        }
        /// The player choosing another voice: through no channel, then the new one.
        fn choose(&mut self, next: VoiceChannel, s: f64) -> &mut Self {
            self.switching(true, s)
                .channel(None, s)
                .channel(Some(next), s + 2.0)
        }
        fn at(&self, s: f64) -> PresenceState {
            self.0.state(after(s))
        }
        fn matches(&self, s: f64) -> usize {
            self.0.matches(after(s))
        }
        fn voices(&self) -> Option<usize> {
            self.0.group_voice().map(|v| v.count)
        }
        fn next(&self, s: f64) -> Option<Millis> {
            self.0.next_change(after(s))
        }
    }

    /// Swift: DiscordPresenceTests.tracker, its long run on one tracker, step for step.
    #[test]
    fn one_evening_on_one_tracker() {
        let mut game = Game::new();
        // Nothing said yet, or voice chat off: nothing is claimed.
        assert_eq!((game.at(500.0), game.next(500.0)), (Unknown, None));
        game.apply(VoiceReady(after(26.0)));
        assert_eq!(game.at(30.0), Menu);
        // A team channel that opens and closes in seconds is a match that was backed out of.
        game.mate(60.0).channel(Some(Team), 60.5);
        assert_eq!((game.at(63.0), game.next(63.0)), (Menu, Some(7_500)));
        game.channel(None, 64.0);
        assert_eq!((game.at(200.0), game.next(200.0)), (Menu, None));
        assert!(!game.0.others());
        // One that holds, with the team's voices in it, is a match, timed from the join.
        game.mate(299.5).channel(Some(Team), 300.0).mate(301.0);
        assert_eq!((game.at(309.0), game.at(310.0)), (Menu, matched(300.0)));
        // The same channel said again keeps the first one's time.
        game.channel(Some(Team), 400.0);
        assert_eq!(game.at(500.0), matched(300.0));
        // The results showing ends the match at once, though the team's channel stays open (an Arcade game kept it
        // 52 s).
        game.apply(MatchOver(after(849.0)))
            .channel(None, 850.0)
            .mate(851.0)
            .channel(Some(Team), 852.0);
        assert_eq!(game.at(870.0), matched(852.0));
        game.apply(MatchOver(after(880.0)));
        assert_eq!((game.at(881.0), game.at(890.0)), (Menu, Menu));
        game.channel(None, 897.0);
        assert_eq!(game.at(898.0), Menu);
        assert!(!game.0.over());
        // The mark means nothing with no team channel open, and is not carried to the next match.
        game.apply(MatchOver(after(899.0)))
            .mate(899.5)
            .channel(Some(Team), 900.0);
        assert_eq!(game.at(911.0), matched(900.0));
        game.channel(None, 920.0);
        // The screen after the match (the voting cards) is the end of it.
        game.channel(None, 900.0).channel(Some(Match), 902.0);
        assert_eq!(game.at(905.0), Menu);
        game.channel(None, 920.0);
        assert_eq!(game.at(921.0), Menu);
        // A team channel with nobody else in it (the Practice Range, a game with bots) claims nothing once it has
        // held.
        game.channel(Some(Team), 1000.0);
        assert_eq!(
            (game.at(1005.0), game.at(1011.0), game.at(5000.0)),
            (Menu, Unknown, Unknown)
        );
        // Another player's voice arriving later makes it a match from the join.
        game.mate(1100.0);
        assert_eq!(game.at(1101.0), matched(1000.0));
        game.channel(None, 1200.0);
        assert_eq!(game.at(1201.0), Menu);
        assert!(!game.0.others());
        // In a group the game keeps only the group's channel and says nothing more: no claim of menus or a match.
        game.channel(Some(Party), 1300.0);
        assert_eq!((game.at(1301.0), game.at(9000.0)), (Unknown, Unknown));
        assert_eq!(game.next(1301.0), None);
        game.channel(None, 1500.0);
        assert_eq!(game.at(1501.0), Menu);
        // A group that moves to the team's channel for a match, and back to the group's after it.
        game.channel(Some(Party), 1600.0)
            .mate(1699.0)
            .channel(Some(Team), 1700.0);
        assert_eq!((game.at(1705.0), game.at(1710.0)), (Menu, matched(1700.0)));
        game.apply(MatchOver(after(2390.0)))
            .channel(Some(Party), 2400.0);
        assert_eq!(game.at(2401.0), Unknown);
        // The group's next match is a match again: what the last one's results said ends with its channel.
        game.channel(Some(Team), 2420.0);
        assert_eq!(game.at(2480.0), matched(2420.0));
        game.apply(MatchOver(after(2490.0)))
            .channel(Some(Match), 2492.0)
            .channel(Some(Team), 2494.0);
        assert_eq!(game.at(2540.0), matched(2494.0));
        game.channel(Some(Party), 2499.0);
        assert_eq!(game.at(2499.5), Unknown);
        // A channel nobody has seen is not guessed at.
        game.channel(Some(Other), 2500.0);
        assert_eq!(game.at(2501.0), Unknown);
        // The voice service going down (the game closing) and the log starting over clear everything.
        game.channel(Some(Team), 2550.0)
            .apply(VoiceClosed(after(2600.0)));
        assert_eq!(game.at(2700.0), Unknown);
        assert!(!game.0.others());
        game.apply(VoiceReady(after(2800.0)))
            .mate(2805.0)
            .channel(Some(Team), 2810.0)
            .apply(Reset);
        assert_eq!(game.at(2900.0), Unknown);
        assert!(!game.0.others());
        // A join with no menu line before it (the line was missed) still counts as a match, with the team in it.
        game.channel(Some(Team), 3000.0).mate(3001.0);
        assert_eq!(game.at(3100.0), matched(3000.0));
    }

    #[test]
    fn nothing_said_then_the_menus() {
        let mut game = Game::new();
        assert_eq!(game.at(500.0), Unknown);
        assert_eq!(game.0.next_change(after(500.0)), None);
        assert!(!game.0.heard());
        game.apply(VoiceReady(after(26.0)));
        assert_eq!(game.at(30.0), Menu);
    }

    #[test]
    fn a_load_backed_out_of_is_no_match() {
        let mut game = Game::ready(26.0);
        game.mate(60.0).channel(Some(Team), 60.5);
        assert_eq!(game.at(63.0), Menu);
        assert_eq!(game.0.next_change(after(63.0)), Some(7_500));
        game.channel(None, 64.0);
        assert_eq!(game.at(200.0), Menu);
        assert_eq!(game.0.next_change(after(200.0)), None);
        assert!(!game.0.others);
        assert_eq!(game.matches(200.0), 0);
    }

    #[test]
    fn a_match_is_timed_from_the_join_and_ends_with_its_results() {
        let mut game = Game::ready(26.0);
        game.mate(299.5).channel(Some(Team), 300.0).mate(301.0);
        assert_eq!(game.at(309.0), Menu);
        assert_eq!(game.at(310.0), matched(300.0));
        // The same channel said again keeps the first one's time.
        game.channel(Some(Team), 400.0);
        assert_eq!(game.at(500.0), matched(300.0));
        // The results end it at once, though the team's channel stays open.
        game.apply(MatchOver(after(849.0)));
        assert_eq!(game.at(850.0), Menu);
        game.channel(None, 897.0);
        assert_eq!(game.at(898.0), Menu);
        assert!(!game.0.over);
        // The mark means nothing with no team channel open, and is not carried to the next match.
        game.apply(MatchOver(after(899.0)))
            .mate(899.5)
            .channel(Some(Team), 900.0);
        assert_eq!(game.at(911.0), matched(900.0));
        // The voting cards are the end of it.
        game.channel(None, 920.0).channel(Some(Match), 922.0);
        assert_eq!(game.at(925.0), Menu);
        assert_eq!(game.matches(925.0), 2);
    }

    #[test]
    fn the_practice_range_claims_nothing() {
        let mut game = Game::ready(26.0);
        game.channel(Some(Team), 1000.0);
        assert_eq!(game.at(1005.0), Menu);
        assert_eq!(game.at(1011.0), Unknown);
        assert_eq!(game.at(5000.0), Unknown);
        // Another player's voice arriving later makes it a match from the join.
        game.mate(1100.0);
        assert_eq!(game.at(1101.0), matched(1000.0));
    }

    #[test]
    fn a_group_claims_nothing_until_its_match() {
        let mut game = Game::ready(26.0);
        game.channel(Some(Party), 1300.0);
        assert_eq!(game.at(1301.0), Unknown);
        assert_eq!(game.at(9000.0), Unknown);
        assert_eq!(game.0.known_matches(after(1301.0)), None);
        game.channel(None, 1500.0);
        assert_eq!(game.at(1501.0), Menu);
        game.channel(Some(Party), 1600.0)
            .mate(1699.0)
            .channel(Some(Team), 1700.0);
        assert_eq!(game.at(1705.0), Menu);
        assert_eq!(game.at(1710.0), matched(1700.0));
        game.apply(MatchOver(after(2390.0)))
            .channel(Some(Party), 2400.0);
        assert_eq!(game.at(2401.0), Unknown);
        // What the last match's results said ends with its channel.
        game.channel(Some(Team), 2420.0);
        assert_eq!(game.at(2480.0), matched(2420.0));
        game.channel(Some(Other), 2500.0);
        assert_eq!(game.at(2501.0), Unknown);
    }

    #[test]
    fn group_voice_counts_its_own_channel() {
        let mut game = Game::ready(10.0);
        game.joining(Party, "P", 20.0).channel(Some(Party), 24.0);
        assert_eq!(game.voices(), None, "nobody else in it");
        game.member("P", "a@h", 200.0)
            .member("P", "b@h", 201.0)
            .member("T", "c@h", 202.0)
            .member("P", "a@h", 203.0);
        assert_eq!(game.voices(), Some(3));
        assert_eq!(game.0.group_voice().unwrap().channel, "P");
        game.left("P", "b@h", 300.0).left("T", "a@h", 301.0);
        assert_eq!(game.voices(), Some(2));
        assert_eq!(game.0.group_voice().unwrap().channel, "P");
        let first = game.0.group_voice().unwrap().party;
        assert!(!first.contains('P'), "not the channel's own id");
        // Swift: UUID().uuidString, a version 4 id in capitals.
        let lengths: Vec<usize> = first.split('-').map(str::len).collect();
        assert_eq!(lengths, [8, 4, 4, 4, 12]);
        let capitals = |c: char| c == '-' || c.is_ascii_digit() || ('A'..='F').contains(&c);
        assert!(first.chars().all(capitals), "in capitals");
        assert!(first[14..].starts_with('4'));
        // A match, then the group's channel again: the same party id, and voices kept until named anew.
        game.joining(Team, "T2", 400.0)
            .channel(Some(Team), 401.0)
            .member("T2", "d@h", 402.0);
        assert_eq!(game.voices(), None);
        game.joining(Party, "P", 1000.0)
            .channel(Some(Party), 1001.0);
        assert_eq!(game.0.group_voice().unwrap().party, first);
        assert_eq!(game.voices(), Some(2));
        assert_eq!(game.0.group_voice().unwrap().channel, "P");
        game.member("P", "e@h", 1003.0);
        assert_eq!(game.voices(), Some(2), "named anew: the player and e");
        game.member("P", "a@h", 1003.2);
        assert_eq!(game.voices(), Some(3));
        game.apply(Reset).channel(Some(Party), 1100.0);
        assert_eq!(game.voices(), None);
    }

    #[test]
    fn choosing_a_voice_keeps_the_match() {
        let mut game = Game::ready(10.0);
        game.channel(Some(Team), 100.0).mate(101.0);
        assert_eq!(game.at(200.0), matched(100.0));
        game.choose(Party, 300.0);
        assert_eq!(game.at(301.0), matched(100.0));
        assert_eq!(game.at(310.0), matched(100.0));
        assert!(game.0.chosen);
        game.choose(Match, 400.0);
        assert_eq!(game.at(410.0), matched(100.0));
        game.choose(Team, 500.0);
        assert_eq!(game.at(503.0), matched(100.0));
        // The game moving everyone as it ends is the menus again.
        game.apply(MatchOver(after(600.0)))
            .switching(false, 630.0)
            .channel(None, 630.0)
            .channel(Some(Match), 632.0);
        assert_eq!(game.at(640.0), Menu);
        assert!(!game.0.chosen);
    }

    #[test]
    fn a_kept_match_ends_with_results_or_its_chat_closing() {
        let mut game = Game::ready(10.0);
        game.channel(Some(Team), 100.0)
            .mate(101.0)
            .choose(Party, 300.0);
        assert_eq!(game.at(400.0), matched(100.0));
        game.apply(MatchOver(after(500.0)));
        assert_eq!(game.at(501.0), Unknown);
        game.channel(Some(Team), 600.0)
            .mate(601.0)
            .choose(Match, 700.0);
        assert_eq!(game.at(710.0), matched(600.0));
        game.apply(MatchChatClosed(after(800.0)));
        assert_eq!(game.at(801.0), Unknown);
        // Chosen before the match was told: nothing is kept.
        let mut early = Game::ready(10.0);
        early.channel(Some(Team), 100.0).choose(Party, 103.0);
        assert_eq!(early.at(200.0), Unknown);
        early
            .switching(false, 300.0)
            .channel(None, 300.0)
            .channel(Some(Party), 302.0);
        assert_eq!(early.at(400.0), Unknown);
        assert!(!early.0.chosen);
    }

    #[test]
    fn matches_count_once() {
        let mut game = Game::ready(10.0);
        game.channel(Some(Team), 20.0).channel(None, 24.0);
        assert_eq!(game.matches(30.0), 0);
        game.mate(99.0).channel(Some(Team), 100.0);
        assert_eq!((game.matches(105.0), game.matches(111.0)), (0, 1));
        game.choose(Party, 300.0)
            .apply(MatchOver(after(700.0)))
            .channel(None, 720.0);
        assert_eq!(game.matches(721.0), 1);
        game.channel(Some(Team), 800.0).channel(None, 900.0);
        assert_eq!(game.matches(901.0), 1, "nobody else in it is no match");
        game.mate(999.0)
            .channel(Some(Team), 1000.0)
            .channel(None, 1600.0);
        assert_eq!(game.matches(1601.0), 2);
        assert_eq!(game.0.played(), 2);
        game.apply(Reset);
        assert_eq!(game.matches(1700.0), 0);
    }

    #[test]
    fn closing_and_reset_clear_everything() {
        let mut game = Game::ready(10.0);
        game.mate(20.0)
            .channel(Some(Team), 25.0)
            .apply(VoiceClosed(after(60.0)));
        assert_eq!(game.at(160.0), Unknown);
        assert!(!game.0.others);
        game.apply(VoiceReady(after(200.0)))
            .mate(205.0)
            .channel(Some(Team), 210.0)
            .apply(Reset);
        assert_eq!(game.at(300.0), Unknown);
        assert!(!game.0.others && !game.0.heard());
        // A join with no menu line before it (missed) still counts, with the team in it.
        game.channel(Some(Team), 400.0).mate(401.0);
        assert_eq!(game.at(500.0), matched(400.0));
    }

    #[test]
    fn lines_from_an_earlier_run_are_ignored() {
        let mut game = Game(PresenceTracker::new(after(1000.0)));
        game.apply(VoiceReady(after(900.0)))
            .mate(949.0)
            .channel(Some(Team), 950.0)
            .channel(Some(Party), 960.0);
        assert_eq!(game.at(2000.0), Unknown);
        assert!(!game.0.others && !game.0.heard());
        game.apply(VoiceReady(after(1026.0)))
            .channel(Some(Team), 1100.0)
            .mate(1101.0);
        assert_eq!(game.at(2000.0), matched(1100.0));
        // A reset keeps the line drawn between runs.
        game.apply(Reset).apply(VoiceReady(after(900.0)));
        assert_eq!(game.at(2000.0), Unknown);
    }

    #[test]
    fn a_reconnect_is_the_same_match() {
        let mut game = Game::ready(10.0);
        game.mate(99.0)
            .channel(Some(Team), 100.0)
            .channel(None, 400.0)
            .mate(459.0)
            .channel(Some(Team), 460.0);
        assert_eq!(game.at(500.0), matched(100.0));
        assert_eq!(game.matches(500.0), 1);
        // Two minutes later it's another one.
        game.channel(None, 600.0)
            .mate(719.0)
            .channel(Some(Team), 720.0);
        assert_eq!(game.at(740.0), matched(720.0));
    }

    #[test]
    fn a_match_alone_in_voice_counts_with_its_results() {
        let mut game = Game::ready(10.0);
        game.channel(Some(Team), 100.0)
            .apply(MatchOver(after(640.0)))
            .channel(None, 660.0);
        assert_eq!(game.matches(700.0), 1);
        assert_eq!(game.0.known_matches(after(700.0)), Some(1));
        assert!(game.0.heard() && game.0.reached_menus());
    }

    /// The computer asleep past a night's end: the match it was in is over, and tonight's count starts over (the run
    /// keeps them all).
    #[test]
    fn asleep_past_a_nights_end() {
        let mut game = Game::ready(10.0);
        game.mate(99.0)
            .channel(Some(Team), 100.0)
            .apply(MatchOver(after(700.0)))
            .channel(None, 720.0)
            .mate(799.0)
            .channel(Some(Team), 800.0);
        assert_eq!(game.matches(900.0), 2);
        assert_eq!(game.0.tonight(after(900.0)), 2);
        game.0.slept(after(900.0), true);
        assert_eq!(game.at(901.0), Menu);
        assert_eq!(game.matches(901.0), 2);
        assert_eq!(game.0.tonight(after(901.0)), 0);
        // A nap in the same night ends the match too, and keeps tonight's count.
        let mut nap = Game::ready(10.0);
        nap.mate(99.0).channel(Some(Team), 100.0);
        nap.0.slept(after(500.0), false);
        assert_eq!(nap.at(501.0), Menu);
        assert_eq!((nap.matches(501.0), nap.0.tonight(after(501.0))), (1, 1));
        // The same match is not counted again by what follows, and the next one is tonight's second.
        nap.apply(MatchOver(after(502.0)))
            .mate(599.0)
            .channel(Some(Team), 600.0);
        assert_eq!((nap.matches(700.0), nap.0.tonight(after(700.0))), (2, 2));
        nap.apply(Reset);
        assert_eq!(nap.0.tonight(after(800.0)), 0);
    }

    #[test]
    fn what_the_run_remembers() {
        // In the group's voice the matches go untold: the run's count is unknown.
        let mut group = Game::ready(10.0);
        group.channel(Some(Party), 20.0);
        assert!(group.0.grouped());
        assert!(!PresenceTracker::default().heard());
        assert_eq!(group.0.known_matches(after(30.0)), None);
        // Lines of this run that said something are counted for the support report, an earlier run's are not, and
        // the log starting over keeps the count.
        let mut lines = Game(PresenceTracker::new(after(100.0)));
        lines.apply(VoiceReady(after(50.0)));
        assert_eq!(lines.0.events(), 0);
        assert!(!lines.0.reached_menus() && !lines.0.voice_ready());
        lines
            .apply(ChatEnabled(true, after(101.0)))
            .apply(VoiceReady(after(102.0)))
            .mate(103.0);
        assert_eq!(lines.0.events(), 3);
        assert!(lines.0.reached_menus());
        // The voice service closing forgets where the player is, not that the menus were reached.
        lines
            .apply(ChatEnabled(false, after(104.0)))
            .apply(VoiceClosed(after(105.0)));
        assert!(lines.0.reached_menus() && !lines.0.voice_ready());
        assert_eq!(lines.0.channel(), None);
        lines.apply(Reset);
        assert_eq!(lines.0.events(), 5);
        assert!(!lines.0.reached_menus() && !lines.0.heard() && !lines.0.grouped());
        assert_eq!(lines.0.not_before(), after(100.0));
    }

    #[test]
    fn a_run_as_the_history_file_keeps_it() {
        let start = 1_793_534_400_000; // 2026-11-01T12:00:00Z
        let run = PlayedRun {
            start,
            end: start + 7_200_000,
            matches: Some(5),
            slept: Some(90_500),
        };
        let kept = serde_json::to_value(&run).unwrap();
        assert_eq!(
            kept,
            serde_json::json!({"start": "2026-11-01T12:00:00Z", "end": "2026-11-01T14:00:00Z", "matches": 5,
                               "slept": 90.5})
        );
        assert_eq!(serde_json::from_value::<PlayedRun>(kept).unwrap(), run);
        // What isn't known isn't written, and is read whether missing or null. Whole seconds have no fraction.
        let bare = PlayedRun {
            matches: None,
            slept: None,
            ..run.clone()
        };
        assert_eq!(
            serde_json::to_string(&bare).unwrap(),
            r#"{"start":"2026-11-01T12:00:00Z","end":"2026-11-01T14:00:00Z"}"#
        );
        let read = |text: &str| serde_json::from_str::<PlayedRun>(text);
        assert_eq!(
            read(r#"{"end":"2026-11-01T14:00:00Z","start":"2026-11-01T12:00:00Z","matches":null,"slept":null,"new":1}"#)
                .unwrap(),
            bare
        );
        let slept = PlayedRun {
            slept: Some(36_000_000),
            ..bare.clone()
        };
        assert!(serde_json::to_string(&slept)
            .unwrap()
            .ends_with(r#""slept":36000}"#));
        assert_eq!(
            read(
                r#"{"start":"2026-11-01T12:00:00Z","end":"2026-11-01T14:00:00Z","slept":36000.0}"#
            )
            .unwrap(),
            slept
        );
        assert!(read(r#"{"start":"2026-11-01T12:00:00Z"}"#).is_err());
        assert!(read(r#"{"start":"noon","end":"2026-11-01T14:00:00Z"}"#).is_err());
        // The same game: within a second (older files keep fractions).
        let fraction =
            read(r#"{"start":"2026-11-01T12:00:00.400Z","end":"2026-11-01T14:00:00Z"}"#).unwrap();
        assert_eq!(fraction.start, start + 400);
        assert!(fraction.same_start(&bare) && bare.same_start(&fraction));
        let later = PlayedRun {
            start: start + 1_000,
            ..bare.clone()
        };
        assert!(!later.same_start(&bare) && later.same_start(&fraction));
    }

    #[test]
    fn voice_turned_off() {
        // Every flag off while chat stays on is the player's choice; with chat off too, the game is closing.
        let mut game = Game::new();
        game.apply(ChatEnabled(true, after(5.0)))
            .apply(VoiceReady(after(10.0)))
            .mate(99.0)
            .channel(Some(Team), 100.0)
            .apply(VoiceClosed(after(300.0)));
        assert_eq!(game.at(301.0), matched(100.0));
        game.apply(ChatEnabled(false, after(400.0)))
            .apply(VoiceClosed(after(401.0)));
        assert_eq!(game.at(402.0), Unknown);
        // Team Voice turned off: no more menus claimed.
        let mut team = Game::ready(10.0);
        team.apply(VoiceOff(after(20.0)));
        assert_eq!(team.at(21.0), Unknown);
    }

    #[test]
    fn asked_for_the_team_is_not_the_menus() {
        let mut game = Game::ready(10.0);
        game.joining(Team, "T", 100.0);
        assert_eq!(game.at(200.0), Unknown);
        game.channel(Some(Team), 201.0).channel(None, 205.0);
        assert_eq!(game.at(206.0), Menu);
    }
}
