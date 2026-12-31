//! Lines of Overwatch.log that tell where the player is (Swift: PresenceEvent).

use crate::Millis;

/// The voice channel the game talks in: the team's (a match, the Practice Range), the group's (PARTY), MATCH (the
/// voting cards).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceChannel {
    Team,
    Party,
    Match,
    Other,
}

/// Times are the log's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresenceEvent {
    /// The log was started over (the game opened again) or replaced.
    Reset,
    /// Team voice can join: the menus ("Auto-Join Enabled Flags 0000 -> 0005", bit 0x1). Team Voice off (0004) never
    /// claims them.
    VoiceReady(Millis),
    /// Team voice can't any more, other flags still on (the player turned Team Voice off): nothing more is claimed.
    VoiceOff(Millis),
    /// Every flag back to 0000, as the game closes (or the player turns all voice off).
    VoiceClosed(Millis),
    /// Voice chat on or off as a whole ("Channel Enabled Flags 0000 -> 0005"): with it on, a voice switched off isn't
    /// the game closing.
    ChatEnabled(bool, Millis),
    /// The channel the game talks in changed; `None` is no channel.
    Channel(Option<VoiceChannel>, Millis),
    /// Results: "Channel Enabled Flags 0005 -> 0007" opens match-wide chat, before the MATCH channel or while the
    /// team's stays open.
    MatchOver(Millis),
    /// Match-wide chat closing ("0007 -> 0005"): the player left the game it was for.
    MatchChatClosed(Millis),
    /// Another player joined voice ("MemberAdded … false"; the player's own says true). A team arrives within
    /// seconds; the Range and bots have none.
    Member {
        channel: String,
        who: String,
        time: Millis,
    },
    /// A player left a voice channel ("MemberRemoved <channel> <id> <user@host> <id> 0").
    MemberLeft {
        channel: String,
        who: String,
        time: Millis,
    },
    /// The game asks to join a channel ("Request join channel PARTY …"); the members named after it are that
    /// channel's. Swift: the kind may be none there, but no line reads as such (NONE is no channel to join).
    Joining {
        kind: VoiceChannel,
        id: String,
        time: Millis,
    },
    /// The channel is about to change ("__SetTargetActiveChannelType(TEAM -> PARTY) : 3"): 3 is the player's own
    /// choice, which moves only their voice; -2 and 5 are the game's.
    Switching { by_player: bool, time: Millis },
}

impl PresenceEvent {
    /// When the line was written; none for a reset.
    pub fn time(&self) -> Option<Millis> {
        use PresenceEvent::*;
        match self {
            Reset => None,
            VoiceReady(t)
            | VoiceOff(t)
            | VoiceClosed(t)
            | ChatEnabled(_, t)
            | Channel(_, t)
            | MatchOver(t)
            | MatchChatClosed(t) => Some(*t),
            Member { time, .. }
            | MemberLeft { time, .. }
            | Joining { time, .. }
            | Switching { time, .. } => Some(*time),
        }
    }

    /// For --verbose: what happened, without the channel's or players' ids.
    pub fn summary(&self) -> String {
        use PresenceEvent::*;
        match self {
            Member { .. } => "Member".into(),
            MemberLeft { .. } => "MemberLeft".into(),
            Joining { kind, .. } => format!("Joining({kind:?})"),
            Switching { by_player, .. } => format!("Switching(by_player: {by_player})"),
            Channel(kind, _) => format!("Channel({kind:?})"),
            ChatEnabled(on, _) => format!("ChatEnabled({on})"),
            VoiceReady(_) => "VoiceReady".into(),
            VoiceOff(_) => "VoiceOff".into(),
            VoiceClosed(_) => "VoiceClosed".into(),
            MatchOver(_) => "MatchOver".into(),
            MatchChatClosed(_) => "MatchChatClosed".into(),
            Reset => "Reset".into(),
        }
    }

    /// `[1752] [ALW] [VoiceChat] [External(0)] [External()] [2026-10-24T16:31:07.933Z]: ==[VC] Notified Lobby of Active channel NONE -> TEAM`
    pub fn parse(line: &str) -> Option<PresenceEvent> {
        use PresenceEvent::*;
        if !line.contains("[VoiceChat]") {
            return None;
        }
        let end = line.find("Z]: ")?;
        let open = line[..end].rfind('[')?;
        let time = parse_stamp(&line[open + 1..=end])?;
        let message = line[end + 4..].trim();
        let words = |marker: &str| -> Option<Vec<&str>> {
            message.find(marker).map(|at| {
                message[at + marker.len()..]
                    .split(' ')
                    .filter(|w| !w.is_empty())
                    .collect()
            })
        };

        // The first marker found decides: a line that has it in another shape says nothing.
        if let Some(parts) = words("Notified Lobby of Active channel ") {
            return (parts.len() >= 3 && parts[1] == "->").then(|| Channel(kind(parts[2]), time));
        }
        if let Some(parts) = words("__SetTargetActiveChannelType(") {
            if parts.len() != 5 || parts[1] != "->" {
                return None;
            }
            let reason: i64 = parts[4].parse().ok()?;
            return Some(Switching {
                by_player: reason == 3,
                time,
            });
        }
        if let Some(parts) = words("Request join channel ") {
            if parts.len() < 2 {
                return None;
            }
            return Some(Joining {
                kind: kind(parts[0])?,
                id: parts[1].into(),
                time,
            });
        }
        if let Some(parts) = words("Channel Enabled Flags ") {
            let (before, after) = flags(&parts)?;
            // Match-wide chat turning on or off; chat as a whole turning on or off; another flag says nothing.
            if before & 0x2 == 0 && after & 0x2 != 0 && before != 0 {
                return Some(MatchOver(time));
            }
            if before & 0x2 != 0 && after & 0x2 == 0 && after != 0 {
                return Some(MatchChatClosed(time));
            }
            return ((before == 0) != (after == 0)).then_some(ChatEnabled(after != 0, time));
        }
        if let Some(parts) = words("MemberAdded ") {
            return (parts.len() == 5 && parts[4] == "false").then(|| Member {
                channel: parts[0].into(),
                who: parts[2].into(),
                time,
            });
        }
        if let Some(parts) = words("MemberRemoved ") {
            return (parts.len() == 5).then(|| MemberLeft {
                channel: parts[0].into(),
                who: parts[2].into(),
                time,
            });
        }
        if let Some(parts) = words("Auto-Join Enabled Flags ") {
            let (before, after) = flags(&parts)?;
            if before & 0x1 == 0 && after & 0x1 != 0 {
                return Some(VoiceReady(time));
            }
            if before != 0 && after == 0 {
                return Some(VoiceClosed(time));
            }
            if before & 0x1 != 0 && after & 0x1 == 0 {
                return Some(VoiceOff(time));
            }
        }
        None
    }
}

fn kind(name: &str) -> Option<VoiceChannel> {
    match name {
        "NONE" => None,
        "TEAM" => Some(VoiceChannel::Team),
        "PARTY" => Some(VoiceChannel::Party),
        "MATCH" => Some(VoiceChannel::Match),
        _ => Some(VoiceChannel::Other),
    }
}

/// "0005 -> 0007", in hex.
fn flags(parts: &[&str]) -> Option<(i64, i64)> {
    if parts.len() != 3 || parts[1] != "->" {
        return None;
    }
    Some((
        i64::from_str_radix(parts[0], 16).ok()?,
        i64::from_str_radix(parts[2], 16).ok()?,
    ))
}

/// `2026-10-24T16:31:07.933Z`: UTC, with a fraction, as the log always writes it.
fn parse_stamp(text: &str) -> Option<Millis> {
    let bytes = text.strip_suffix('Z')?.as_bytes();
    if bytes.len() < 21 {
        return None;
    }
    for (at, mark) in [
        (4, b'-'),
        (7, b'-'),
        (10, b'T'),
        (13, b':'),
        (16, b':'),
        (19, b'.'),
    ] {
        if bytes[at] != mark {
            return None;
        }
    }
    let number = |digits: &[u8]| -> Option<i64> {
        digits.iter().try_fold(0i64, |sum, d| {
            d.is_ascii_digit().then(|| sum * 10 + i64::from(d - b'0'))
        })
    };
    let (year, month, day) = (
        number(&bytes[0..4])?,
        number(&bytes[5..7])?,
        number(&bytes[8..10])?,
    );
    let (hour, minute, second) = (
        number(&bytes[11..13])?,
        number(&bytes[14..16])?,
        number(&bytes[17..19])?,
    );
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut fraction = [b'0'; 3];
    for (at, digit) in bytes[20..].iter().enumerate() {
        if !digit.is_ascii_digit() {
            return None;
        }
        if at < 3 {
            fraction[at] = *digit;
        }
    }
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second;
    Some(seconds * 1_000 + number(&fraction)?)
}

/// Days since 1970-01-01 (Howard Hinnant's civil calendar algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// The log's way of writing a time: for --verbose and the tests.
pub fn stamp(time: Millis) -> String {
    let (days, rest) = (time.div_euclid(86_400_000), time.rem_euclid(86_400_000));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1_000 % 60,
        rest % 1_000
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use PresenceEvent::*;

    const T: Millis = 1_792_000_000_250;

    fn line(message: &str) -> String {
        format!(
            "[1752] [ALW] [VoiceChat] [External(0)] [External()] [{}]: {message}",
            stamp(T)
        )
    }
    fn parse(message: &str) -> Option<PresenceEvent> {
        PresenceEvent::parse(&line(message))
    }

    #[test]
    fn stamps() {
        assert_eq!(parse_stamp("1970-01-01T00:00:00.000Z"), Some(0));
        // `date -u -d 2026-10-24T16:31:07Z +%s`
        assert_eq!(
            parse_stamp("2026-10-24T16:31:07.933Z"),
            Some(1_792_859_467_933)
        );
        assert_eq!(stamp(1_792_859_467_933), "2026-10-24T16:31:07.933Z");
        assert_eq!(
            parse_stamp("2028-02-29T23:59:59.5Z").map(stamp).as_deref(),
            Some("2028-02-29T23:59:59.500Z")
        );
        for bad in [
            "",
            "Z",
            "2026-10-24T16:31:07Z",
            "2026-13-24T16:31:07.933Z",
            "2026-10-24T16:31:07.9x3Z",
            "2026-10-24T16:31:07.933",
            "é026-10-24T16:31:07.933Z",
        ] {
            assert_eq!(parse_stamp(bad), None, "{bad}");
        }
    }

    #[test]
    fn channels() {
        use VoiceChannel::*;
        for (text, want) in [
            ("NONE -> TEAM", Some(Team)),
            ("TEAM -> NONE", None),
            ("NONE -> PARTY", Some(Party)),
            ("PARTY -> NONE", None),
            ("PARTY -> TEAM", Some(Team)),
            ("NONE -> MATCH", Some(Match)),
            ("NONE -> LOBBY", Some(Other)),
            ("TEAM -> NONE and more", None),
        ] {
            let message = format!("==[VC] Notified Lobby of Active channel {text}");
            assert_eq!(parse(&message), Some(Channel(want, T)), "{text}");
        }
    }

    #[test]
    fn channel_flags() {
        let of = |f: &str| parse(&format!("#=[VC] Channel Enabled Flags {f}"));
        assert_eq!(of("0005 -> 0007"), Some(MatchOver(T)));
        assert_eq!(of("0007 -> 0005"), Some(MatchChatClosed(T)));
        assert_eq!(of("0000 -> 0005"), Some(ChatEnabled(true, T)));
        assert_eq!(of("0005 -> 0000"), Some(ChatEnabled(false, T)));
        for nothing in ["0005 -> zz", "0007 -> 0006", "0002 -> 0003"] {
            assert_eq!(of(nothing), None, "{nothing}");
        }
    }

    #[test]
    fn auto_join_flags() {
        let of = |f: &str| parse(&format!("#=[VC] Auto-Join Enabled Flags {f}"));
        assert_eq!(of("0000 -> 0005"), Some(VoiceReady(T)));
        assert_eq!(of("0005 -> 0000"), Some(VoiceClosed(T)));
        assert_eq!(of("0000 -> 0004"), None);
        assert_eq!(of("0004 -> 0005"), Some(VoiceReady(T)));
        assert_eq!(of("0005 -> 0004"), Some(VoiceOff(T)));
        assert_eq!(of("0004 -> 0000"), Some(VoiceClosed(T)));
    }

    #[test]
    fn switching_and_joining() {
        let by = |by_player| Some(Switching { by_player, time: T });
        assert_eq!(
            parse("#=[VC] __SetTargetActiveChannelType(TEAM -> PARTY) : 3"),
            by(true)
        );
        assert_eq!(
            parse("#=[VC] __SetTargetActiveChannelType(TEAM -> MATCH) : 5"),
            by(false)
        );
        assert_eq!(
            parse("#=[VC] __SetTargetActiveChannelType(UNKNOWN -> PARTY) : -2"),
            by(false)
        );
        assert_eq!(
            parse("==[VC] Request join channel PARTY 773141270 2e153316"),
            Some(Joining {
                kind: VoiceChannel::Party,
                id: "773141270".into(),
                time: T
            })
        );
        assert_eq!(
            parse("==[VC] Request join channel MATCH 1505404435 59baa613"),
            Some(Joining {
                kind: VoiceChannel::Match,
                id: "1505404435".into(),
                time: T
            })
        );
        // No channel is none to join.
        assert_eq!(parse("==[VC] Request join channel NONE 0 0"), None);
        assert_eq!(parse("==[VC] Request join channel PARTY"), None);
        assert_eq!(
            parse("==[VC] Join channel requested 9bd5d047 773141270 e5dca5ca@4a95b6d2"),
            None
        );
    }

    #[test]
    fn members() {
        let added = "#=[VC] MemberAdded 603564719 23f9aaaf 0d4cbeb2@4a95b6d2 22f891df";
        assert_eq!(
            parse(&format!("{added} false")),
            Some(Member {
                channel: "603564719".into(),
                who: "0d4cbeb2@4a95b6d2".into(),
                time: T
            })
        );
        assert_eq!(parse(&format!("{added} true")), None, "the player's own");
        assert_eq!(parse("#=[VC] MemberAdded 603564719 23f9aaaf false"), None);
        assert_eq!(
            parse("#=[VC] MemberRemoved 773141270 2e153316 844fe725@4a95b6d2 11b8077a 0"),
            Some(MemberLeft {
                channel: "773141270".into(),
                who: "844fe725@4a95b6d2".into(),
                time: T
            })
        );
    }

    #[test]
    fn windows_line_endings_and_everything_else() {
        assert_eq!(
            parse("#=[VC] Auto-Join Enabled Flags 0000 -> 0005\r"),
            Some(VoiceReady(T))
        );
        assert_eq!(
            parse("==[VC] Notified Lobby of Active channel NONE -> TEAM\r"),
            Some(Channel(Some(VoiceChannel::Team), T))
        );
        for message in [
            "#=[VC] Auto-Join Enabled Flags 0005 -> 0007",
            "#=[VC] Auto-Join Enabled Flags 0000 -> 0000",
            "==[VC] OnJoinChannel NONE -> TEAM",
            "==[VC] OnJoinChannel NONE -> PARTY",
            "==[VC] Notified Lobby of Active channel",
            "==[VC] JoinVoiceChannel() _?__95g==__?_ - PARTY - active = 1",
            "#=[VC] ChatSystem switching to new PARTY channel: _?__95g==__?_",
            "==[VC] Request login 0a1b2c",
            "#=[VC] ResponseMuteMember 7 0(0:0c0dc0)",
            "==[VC] Member identity updated 1f2e3d",
            "#=[VC] MemberAdded 603564719 23f9aaaf 0d4cbeb2@4a95b6d2 22f891df true",
        ] {
            assert_eq!(parse(message), None, "{message}");
        }
        assert_eq!(PresenceEvent::parse(""), None);
        assert_eq!(
            PresenceEvent::parse("[VoiceChat] Notified Lobby of Active channel NONE -> TEAM"),
            None
        );
        assert_eq!(
            PresenceEvent::parse(
                "[1752] [ALW] [Engine] [External(0)] [External()] [2026-10-24T16:30:03.522Z]: prism: Info: Display 0"
            ),
            None
        );
    }
}
