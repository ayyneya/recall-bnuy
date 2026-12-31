//! Finds the running game by its processes (Recall knows its own game's; here nothing is known but the name), and,
//! under Wine, the prefix it runs in, which is where its log is.

use crate::Millis;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Game {
    pub pid: u32,
    /// When it started, to the second. When the system won't say, when it was first seen.
    pub started: Millis,
}

/// The process list couldn't be opened at all.
#[derive(Debug)]
pub struct Unreadable(String);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A game process as the system tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    pid: u32,
    /// None when the system won't say when it started.
    started: Option<Millis>,
}

pub struct Scanner {
    processes: os::Processes,
    game: Option<Game>,
    /// The found game's start as the system told it (not the stand-in `Game.started` takes when it didn't).
    started: Option<Millis>,
    prefix: Option<PathBuf>,
}

impl Scanner {
    pub fn new() -> Result<Self, Unreadable> {
        Ok(Self {
            processes: os::Processes::new().map_err(Unreadable)?,
            game: None,
            started: None,
            prefix: None,
        })
    }

    /// The game running now. One already found is looked at alone until it ends; only then is every process read
    /// again.
    pub fn look(&mut self) -> Option<Game> {
        if let (Some(game), Some(was)) = (self.game, self.started) {
            // Another process can get the same number later: its start tells (Linux works it out anew each time, so a
            // second or so either way is the same one).
            let now = self.processes.one(game.pid).and_then(|seen| seen.started);
            if now.is_some_and(|now| (now - was).abs() <= 2_000) {
                return self.game;
            }
        }
        let seen = self.processes.all();
        // A game whose start the system won't tell is known by its number alone.
        let same = |game: &Game| {
            seen.is_some_and(|seen| seen.pid == game.pid && seen.started.is_none())
                && self.started.is_none()
        };
        if self.game.as_ref().is_some_and(same) {
            return self.game;
        }
        self.game = seen.map(|seen| Game {
            pid: seen.pid,
            started: seen.started.unwrap_or_else(crate::now_millis),
        });
        self.started = seen.and_then(|seen| seen.started);
        // Read once for each game found, not at every look.
        self.prefix = seen.and_then(|seen| self.processes.prefix(seen.pid));
        self.game
    }

    /// Whether the system said when the found game started. When it didn't, `Game.started` is only when it was
    /// first seen: good for telling one run from the next, not for telling which of the log's lines are this run's.
    pub fn start_known(&self) -> bool {
        self.started.is_some()
    }

    /// A scanner that has found this game without being told when it started (Windows, for a game it may not ask).
    #[cfg(test)]
    pub(crate) fn found_without_start(game: Game) -> Self {
        Self {
            processes: os::Processes::new().expect("the process list"),
            game: Some(game),
            started: None,
            prefix: None,
        }
    }

    /// The Wine prefix the found game runs in, from its own environment: where its log is, whatever started it.
    /// None on Windows, when the game isn't running under Wine, and when the system keeps the environment to itself:
    /// the log is then looked for in the known places (locate.rs).
    pub fn prefix(&self) -> Option<&Path> {
        self.prefix.as_deref()
    }
}

/// The newest, should a run that is closing still be there.
fn newest(games: impl Iterator<Item = Seen>) -> Option<Seen> {
    games.max_by_key(|seen| (seen.started, seen.pid))
}

/// On Linux the list is /proc itself, read directly: of each process its `stat` (name, state, flags, start) and its
/// `cmdline`, each with one open, one read and one close, into buffers kept from one process to the next. Nothing
/// is remembered of any process between looks but the name the game was found under, and the environment is read of
/// the found game alone.
///
/// The list used to be read through the sysinfo crate (the tests still do, to compare: `was`), which read three
/// files of every process with some twenty calls, and kept a record of each for as long as it ran. What comes out
/// is the same: which process is the game, at which look, and its start to the second. Where sysinfo's habits were
/// not what the system says at that moment, this is what was chosen, for a game that runs under Wine:
/// - The name is the one the process has now. sysinfo kept the name it first saw under a pid for as long as that
///   process lived; Wine's loader takes the Windows program's name a moment after it starts, and a launcher that
///   turns into Wine keeps its pid. The followed game goes by the name it was found under as well, as it did with
///   sysinfo: Proton's loader is found as "wine64 steam.exe Overwatch.exe" and then calls itself steam.exe, and
///   letting go of it there would take the card down in the middle of a start.
/// - A command line that reads empty is empty, except the followed game's (`one`), where it changes nothing, which
///   is what sysinfo's keeping of the last one came to: a game that is closing gives its memory back before it is
///   gone, and is the game until then.
/// - A zombie is no running game, at every look (on Linux sysinfo had that too).
/// - A process caught while it is being started, with no command line yet, is waited for (`read`): some
///   milliseconds at most, at the one look in very many that catches one. sysinfo would have found it a look later.
///
/// Any other Unix with a /proc like Linux's is read the same way; one without has no game to find.
#[cfg(all(unix, not(target_os = "macos")))]
mod os {
    use super::{is_game, linux, newest, wine_prefix, Seen};
    use std::ffi::OsStr;
    use std::fs::File;
    use std::io::{ErrorKind, Read};
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    /// What the buffer for a command line starts with and goes back to after a look: more than nearly every one
    /// takes. A `stat` is a line of some hundred bytes.
    const KEPT: usize = 16_384;
    const LINE: usize = 1_024;
    /// How long a process that is just being started is waited for, and how many times at most in one look.
    const WAIT: std::time::Duration = std::time::Duration::from_millis(1);
    const WAITS: u32 = 20;

    pub struct Processes {
        /// When the system started, in seconds since 1970, and the clock's ticks in a second: the system tells a
        /// process's start in ticks since its own.
        boot: u64,
        tick: u64,
        /// The file being read ("/proc/<pid>/stat"), written anew for each.
        path: String,
        /// A process's `stat`, and its command line or environment.
        stat: Vec<u8>,
        told: Vec<u8>,
        /// How many more times this look may wait for a process that is being started.
        waits: u32,
        /// The games of the look under way, each with its name, and the name the found one had.
        names: Vec<(u32, Vec<u8>)>,
        found_as: Vec<u8>,
    }

    impl Processes {
        pub fn new() -> Result<Self, String> {
            // SAFETY: the call takes a number that names what is asked, and answers with a number.
            let tick = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
            Ok(Self {
                boot: boot(),
                tick: tick as u64,
                path: String::with_capacity(32),
                stat: vec![0; LINE],
                told: vec![0; KEPT],
                waits: 0,
                names: Vec::new(),
                found_as: Vec::new(),
            })
        }

        /// The found game, looked at alone.
        pub fn one(&mut self, pid: u32) -> Option<Seen> {
            self.read(pid, true)
        }

        pub fn all(&mut self) -> Option<Seen> {
            // A /proc that can't be listed shows no game.
            let processes = std::fs::read_dir("/proc").ok()?;
            self.among(processes.filter_map(|process| {
                let process = process.ok()?;
                // A process is a folder named by its number; the type comes with the name, without another call.
                if !process.file_type().is_ok_and(|kind| kind.is_dir()) {
                    return None;
                }
                u32::try_from(linux::number(process.file_name().as_bytes())?).ok()
            }))
        }

        /// The game among these processes, whose name is kept for as long as it's followed.
        pub fn among(&mut self, pids: impl Iterator<Item = u32>) -> Option<Seen> {
            self.waits = WAITS;
            self.names.clear();
            let found = newest(pids.filter_map(|pid| self.read(pid, false)));
            let mut names = std::mem::take(&mut self.names).into_iter();
            self.found_as = found
                .and_then(|seen| names.find(|(pid, _)| *pid == seen.pid))
                .map(|(_, name)| name)
                .unwrap_or_default();
            self.rest();
            found
        }

        /// The environment is the process's own, as it was started with: the same user's can be read, another's
        /// can't, and then there is none.
        pub fn prefix(&mut self, pid: u32) -> Option<PathBuf> {
            let length = fill(&mut self.path, pid, "environ", &mut self.told)?;
            let entries: Vec<&OsStr> = self.told[..length]
                .split(|byte| *byte == 0)
                .filter(|entry| !entry.is_empty())
                .map(OsStr::from_bytes)
                .collect();
            let prefix = wine_prefix(&entries);
            self.rest();
            prefix
        }

        /// One process as it is now: when it is the game, and running. `followed`: it was the game at the last
        /// look, and a command line that can't be read or is empty leaves it so.
        fn read(&mut self, pid: u32, followed: bool) -> Option<Seen> {
            loop {
                let length = fill(&mut self.path, pid, "stat", &mut self.stat)?;
                let stat = linux::stat(&self.stat[..length])?;
                if stat.gone() {
                    return None;
                }
                // The kernel's own threads have no command line: not asked for one.
                let kernels = stat.flags & linux::PF_KTHREAD != 0;
                let length = match kernels {
                    true => 0,
                    false => fill(&mut self.path, pid, "cmdline", &mut self.told).unwrap_or(0),
                };
                // The command line is read every time: Wine writes the Windows program's name over it after the
                // start.
                let command = &self.told[..length];
                let none = command.iter().all(|byte| *byte == 0);
                // A process this young with no command line is being started: the system has it under its new
                // program some microseconds before its arguments are in place. sysinfo took long enough over a
                // look never to see that; here it is waited out, so that a game there at a look is found at that
                // look. (The followed game isn't waited for: `one` leaves `waits` alone, and an empty command
                // line changes nothing there.)
                if none && !followed && !kernels && self.waits > 0 && self.young(stat.start) {
                    self.waits -= 1;
                    std::thread::sleep(WAIT);
                    continue;
                }
                let game = is_game(stat.name, command, usize::MAX)
                    || (followed && (none || is_game(&self.found_as, command, usize::MAX)));
                if !game {
                    return None;
                }
                if !followed {
                    self.names.push((pid, stat.name.to_vec()));
                }
                return Some(Seen {
                    pid,
                    started: linux::started(self.boot, self.tick, stat.start),
                });
            }
        }

        /// Whether a process that started at this tick did so within the last second or two.
        fn young(&self, start: u64) -> bool {
            let up = since_boot();
            up > 0 && up.saturating_sub(start / self.tick.max(1)) <= 1
        }

        /// A buffer one long command line or environment made grow isn't held on to.
        fn rest(&mut self) {
            if self.told.len() > KEPT {
                self.told.truncate(KEPT);
                self.told.shrink_to(KEPT);
            }
        }

        /// Every process there is, as this reader tells it.
        #[cfg(test)]
        pub fn shown(&mut self) -> Vec<super::Shown> {
            let pids: Vec<u32> = std::fs::read_dir("/proc")
                .into_iter()
                .flatten()
                .flatten()
                .filter(|process| process.file_type().is_ok_and(|kind| kind.is_dir()))
                .filter_map(|process| linux::number(process.file_name().as_bytes()))
                .filter_map(|pid| u32::try_from(pid).ok())
                .collect();
            let lossy = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            let mut shown = Vec::new();
            for pid in pids {
                // First, and waited for as at a look: a process that is being started has its arguments after.
                self.waits = WAITS;
                let game = self.read(pid, false);
                let Some(length) = fill(&mut self.path, pid, "stat", &mut self.stat) else {
                    continue;
                };
                let Some(stat) = linux::stat(&self.stat[..length]) else {
                    continue;
                };
                let (name, gone, start) = (lossy(stat.name), stat.gone(), stat.start);
                let length = fill(&mut self.path, pid, "cmdline", &mut self.told).unwrap_or(0);
                let command = self.told[..length].split(|byte| *byte == 0);
                shown.push(super::Shown {
                    pid,
                    name: Some(name),
                    command: Some(command.filter(|a| !a.is_empty()).map(lossy).collect()),
                    gone,
                    started: linux::started(self.boot, self.tick, start),
                    game,
                });
            }
            shown
        }

        /// How much the buffers hold on to between looks.
        #[cfg(test)]
        pub fn kept(&self) -> usize {
            self.stat.capacity() + self.told.capacity()
        }
    }

    /// When the system started: /proc/stat's "btime". Without one, what sysinfo took in its place, so that the
    /// start handed on is the same.
    fn boot() -> u64 {
        std::fs::read("/proc/stat")
            .ok()
            .and_then(|stat| linux::boot(&stat))
            .unwrap_or_else(since_boot)
    }

    /// The seconds the system has been up (not when it started: a start worked out from it is one in 1970, as it
    /// was with sysinfo), and 0 when that isn't told either.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn since_boot() -> u64 {
        // SAFETY: a timespec is plain numbers, for which all zeros is a value; the call writes into this one, a
        // local that outlives it.
        unsafe {
            let mut up: libc::timespec = std::mem::zeroed();
            if libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut up) == 0 {
                up.tv_sec as u64
            } else {
                0
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    fn since_boot() -> u64 {
        0
    }

    /// One of a process's files, whole, into the buffer: how many bytes. None when it can't be opened or read (the
    /// process is gone, or isn't this user's to ask).
    fn fill(path: &mut String, pid: u32, file: &str, into: &mut Vec<u8>) -> Option<usize> {
        use std::fmt::Write;
        path.clear();
        write!(path, "/proc/{pid}/{file}").ok()?;
        let mut file = File::open(path.as_str()).ok()?;
        let mut length = 0;
        loop {
            if length == into.len() {
                into.resize((length * 2).max(LINE), 0);
            }
            match file.read(&mut into[length..]) {
                Ok(0) => return Some(length),
                Ok(count) => {
                    length += count;
                    // /proc gives all there is at once: less than there was room for is the end, with no
                    // second read to hear so.
                    if length < into.len() {
                        return Some(length);
                    }
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
    }

    #[cfg(test)]
    pub fn boot_for_tests() -> (u64, u64) {
        (boot(), since_boot())
    }
}

/// On a Mac the kernel is asked directly, with the calls sysinfo made, and only those the answer needs: one list of
/// the pids, each process's arguments (sysctl KERN_PROCARGS2, the size and then the bytes, as sysinfo asked) into a
/// buffer kept from one process to the next, and proc_pidinfo for the start and the state of a process that is the
/// game by its arguments, or for the name of one whose arguments are not this user's to read. Nothing is remembered
/// of any process between looks, and the environment comes out of the same answer as the arguments.
///
/// The list used to be read through the sysinfo crate (the tests still do, to compare: `was`), which asked four
/// things of every process at every look, listed every pid three times to look at one, and kept a record of each.
/// What comes out is the same: which process is the game, at which look, and its start to the second. Where
/// sysinfo's habits were not what the system says at that moment, this is what was chosen, for a game that runs
/// under Wine:
/// - The name is the program's file name now. sysinfo kept the name it first saw under a pid; a launcher that turns
///   into Wine keeps its pid.
/// - A zombie is no running game, at every look. sysinfo knew the state from the first sight alone, and held a game
///   that had ended for the game until its parent had taken note.
/// - Arguments that can't be read are none, except the followed game's (`one`), where it changes nothing, which is
///   what sysinfo's keeping of the last ones came to: the game is still there, under the same start.
/// - A process whose arguments can't be read is known by the name the kernel keeps for it; sysinfo took the file
///   name of its program's path (proc_pidpath). The two differ for a program started through a link of another
///   name, and neither is ever a game under Wine, which is known by its arguments.
/// - A list of pids that came back full is asked for again with more room; sysinfo took it for no list at all,
///   and every process, the game too, for gone at that look.
///
/// Compiled and checked for a Mac, and compared with sysinfo by the tests there.
#[cfg(target_os = "macos")]
mod os {
    use super::{is_game, mac, newest, wine_prefix, Seen};
    use crate::Millis;
    use std::ffi::{c_int, c_void};
    use std::path::PathBuf;

    /// What the buffer for a process's arguments goes back to after a look.
    const KEPT: usize = 16_384;

    pub struct Processes {
        pids: Vec<c_int>,
        /// A process's arguments and environment, as the kernel keeps them.
        told: Vec<u8>,
    }

    impl Processes {
        pub fn new() -> Result<Self, String> {
            Ok(Self {
                pids: Vec::new(),
                told: Vec::new(),
            })
        }

        /// The found game, looked at alone: there while the kernel knows it and it hasn't ended. Arguments that
        /// can be read must still be the game's; ones that can't change nothing.
        pub fn one(&mut self, pid: u32) -> Option<Seen> {
            let pid = c_int::try_from(pid).ok()?;
            let info = info(pid)?;
            if info.pbi_status == libc::SZOMB {
                return None;
            }
            let told =
                arguments(pid, &mut self.told).and_then(|length| mac::told(&self.told[..length]));
            if told.is_some_and(|told| !is_game(told.name, told.rest, told.count)) {
                return None;
            }
            Some(seen(pid, &info))
        }

        pub fn all(&mut self) -> Option<Seen> {
            // The list is taken out for the while, so that each of its processes can be read into the other buffer.
            let mut pids = std::mem::take(&mut self.pids);
            let count = list(&mut pids);
            let found = newest(pids[..count].iter().filter_map(|pid| self.read(*pid)));
            self.pids = pids;
            self.rest();
            found
        }

        /// The environment is the process's own, as it was started with: the same user's can be read (not that of
        /// some of Apple's own programs), another's can't, and then there is none.
        pub fn prefix(&mut self, pid: u32) -> Option<PathBuf> {
            let length = arguments(c_int::try_from(pid).ok()?, &mut self.told)?;
            let prefix = wine_prefix(&mac::told(&self.told[..length])?.environment());
            self.rest();
            prefix
        }

        /// One process as it is now: when it is the game, and running.
        fn read(&mut self, pid: c_int) -> Option<Seen> {
            let told =
                arguments(pid, &mut self.told).and_then(|length| mac::told(&self.told[..length]));
            let info = match told {
                // Only a process that is the game by its arguments is asked the rest.
                Some(told) if is_game(told.name, told.rest, told.count) => info(pid)?,
                Some(_) => return None,
                // Not this user's to read, or ended: the kernel's name for it is all there is.
                None => {
                    let info = info(pid)?;
                    let name = info.pbi_name.map(|byte| byte as u8);
                    if !is_game(mac::until_zero(&name), &[], 0) {
                        return None;
                    }
                    info
                }
            };
            (info.pbi_status != libc::SZOMB).then(|| seen(pid, &info))
        }

        /// A buffer one long environment made grow isn't held on to.
        fn rest(&mut self) {
            if self.told.len() > KEPT {
                self.told.truncate(KEPT);
                self.told.shrink_to(KEPT);
            }
        }

        /// Every process there is, as this reader tells it.
        #[cfg(test)]
        pub fn shown(&mut self) -> Vec<super::Shown> {
            let count = list(&mut self.pids);
            let pids = self.pids[..count].to_vec();
            let lossy = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            let mut shown = Vec::new();
            for pid in pids {
                let Some(info) = info(pid) else { continue };
                let told = arguments(pid, &mut self.told)
                    .and_then(|length| mac::told(&self.told[..length]));
                let (name, command) = match told {
                    Some(told) => (
                        Some(lossy(told.name)),
                        Some(told.arguments().map(lossy).collect()),
                    ),
                    None => (None, None),
                };
                shown.push(super::Shown {
                    pid: pid as u32,
                    name,
                    command,
                    gone: info.pbi_status == libc::SZOMB,
                    started: seen(pid, &info).started,
                    game: self.read(pid),
                });
            }
            shown
        }

        /// How much the buffers hold on to between looks.
        #[cfg(test)]
        pub fn kept(&self) -> usize {
            self.told.capacity()
        }
    }

    fn seen(pid: c_int, info: &libc::proc_bsdinfo) -> Seen {
        Seen {
            pid: pid as u32,
            started: Some((info.pbi_start_tvsec as Millis).wrapping_mul(1000)).filter(|at| *at > 0),
        }
    }

    /// Every pid there is, into the list: how many.
    fn list(pids: &mut Vec<c_int>) -> usize {
        // SAFETY: with no buffer the call writes nothing: it tells how many pids there is room to ask for.
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        let Some(mut room) = usize::try_from(count).ok().filter(|count| *count > 0) else {
            return 0;
        };
        // The kernel's count leaves room for some started meanwhile. Should the list still come back full, there
        // may be more: asked again with twice the room, and after that taken as it is.
        for _ in 0..3 {
            if pids.len() < room {
                pids.resize(room, 0);
            }
            let bytes = pids.len().saturating_mul(std::mem::size_of::<c_int>());
            let bytes = c_int::try_from(bytes).unwrap_or(c_int::MAX);
            // SAFETY: the buffer is `pids`' own, at least `bytes` long (told in bytes, as the call asks), and it
            // outlives the call, which writes whole pids into it and no more than it was told there is room for.
            let filled =
                unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast::<c_void>(), bytes) };
            let Some(filled) = usize::try_from(filled).ok().filter(|filled| *filled > 0) else {
                return 0;
            };
            if filled < pids.len() {
                return filled;
            }
            room = pids.len().saturating_mul(2);
        }
        pids.len()
    }

    /// What the kernel tells of a process whoever it belongs to: its start, its state, its name. None when it is
    /// gone.
    fn info(pid: c_int) -> Option<libc::proc_bsdinfo> {
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as c_int;
        // SAFETY: a proc_bsdinfo is plain numbers and bytes, for which all zeros is a value; the call writes into
        // this one, a local that outlives it, and no more than the size it is told.
        let (told, info) = unsafe {
            let mut info: libc::proc_bsdinfo = std::mem::zeroed();
            let into = (&mut info as *mut libc::proc_bsdinfo).cast::<c_void>();
            (
                libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, into, size),
                info,
            )
        };
        (told == size).then_some(info)
    }

    /// A process's arguments and environment as the kernel keeps them (argc, the program's path, the arguments, the
    /// environment), into the buffer: how many bytes. None for another user's process, for one that is gone, and
    /// for one that has none. Asked as sysinfo asked: the size first, then that many bytes.
    fn arguments(pid: c_int, into: &mut Vec<u8>) -> Option<usize> {
        let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut size: libc::size_t = 0;
        // SAFETY: `name` is three numbers of this function's own and is told as three; with no buffer the call
        // writes only the size, into a local that outlives it.
        let sized = unsafe {
            libc::sysctl(
                name.as_mut_ptr(),
                3,
                std::ptr::null_mut(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if sized != 0 {
            return None;
        }
        if into.len() < size {
            into.resize(size, 0);
        }
        // SAFETY: as above; the buffer is `into`'s own, at least `size` bytes long, and outlives the call, which
        // writes no more than the size it is told and sets it to what it wrote.
        let read = unsafe {
            let buffer = into.as_mut_ptr().cast::<c_void>();
            libc::sysctl(
                name.as_mut_ptr(),
                3,
                buffer,
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        (read == 0 && size > 0 && size <= into.len()).then_some(size)
    }
}

/// A process as a reader tells it, for the tests to compare two readers by.
#[cfg(all(test, unix))]
#[derive(Clone, Debug, PartialEq, Eq)]
struct Shown {
    pid: u32,
    /// None when the system keeps the arguments to itself (a Mac, for another user's process).
    name: Option<String>,
    command: Option<Vec<String>>,
    /// Ended, and only waiting to be taken note of.
    gone: bool,
    started: Option<Millis>,
    /// What the scan makes of it.
    game: Option<Seen>,
}

/// The process list as it was read before, through the sysinfo crate, word for word: what the tests hold the
/// readers above to.
#[cfg(all(test, unix))]
mod was {
    use super::{is_overwatch, newest, wine_prefix, Seen, Shown};
    use crate::Millis;
    use std::path::PathBuf;
    use sysinfo::{
        Pid, Process, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind,
    };

    pub struct Processes(System);

    impl Processes {
        pub fn new() -> Result<Self, String> {
            System::new().map(Self).map_err(|error| error.to_string())
        }

        pub fn one(&mut self, pid: u32) -> Option<Seen> {
            let pid = Pid::from_u32(pid);
            self.refresh(ProcessesToUpdate::Some(&[pid]), UpdateKind::Never);
            self.0.process(pid).and_then(running_game)
        }

        pub fn all(&mut self) -> Option<Seen> {
            self.refresh(ProcessesToUpdate::All, UpdateKind::Never);
            newest(self.0.processes().values().filter_map(running_game))
        }

        /// The environment is the process's own, as it was started with: the same user's can be read, another's
        /// can't, and then there is none.
        pub fn prefix(&mut self, pid: u32) -> Option<PathBuf> {
            let pid = Pid::from_u32(pid);
            self.refresh(ProcessesToUpdate::Some(&[pid]), UpdateKind::Always);
            wine_prefix(self.0.process(pid)?.environ())
        }

        fn refresh(&mut self, which: ProcessesToUpdate, environment: UpdateKind) {
            // The command line is read every time: Wine writes the Windows program's name over it after the start.
            // Not each process's threads: on Linux that is a folder read for every process, and a thread is no game.
            self.0.refresh_processes_specifics(
                which,
                true,
                ProcessRefreshKind::nothing()
                    .without_tasks()
                    .with_cmd(UpdateKind::Always)
                    .with_environ(environment),
            );
        }

        /// Every process there is, as sysinfo tells it at a look at all of them.
        pub fn shown(&mut self) -> Vec<Shown> {
            self.refresh(ProcessesToUpdate::All, UpdateKind::Never);
            let lossy = |text: &std::ffi::OsString| text.to_string_lossy().into_owned();
            let shown = |process: &Process| Shown {
                pid: process.pid().as_u32(),
                name: Some(process.name().to_string_lossy().into_owned()),
                command: Some(process.cmd().iter().map(lossy).collect()),
                gone: matches!(
                    process.status(),
                    ProcessStatus::Zombie | ProcessStatus::Dead
                ),
                started: Some(process.start_time() as Millis * 1000).filter(|started| *started > 0),
                game: running_game(process),
            };
            self.0.processes().values().map(shown).collect()
        }
    }

    fn running_game(process: &Process) -> Option<Seen> {
        if matches!(
            process.status(),
            ProcessStatus::Zombie | ProcessStatus::Dead
        ) {
            return None;
        }
        let command: Vec<_> = process.cmd().iter().map(|a| a.to_string_lossy()).collect();
        is_overwatch(&process.name().to_string_lossy(), &command).then(|| Seen {
            pid: process.pid().as_u32(),
            started: Some(process.start_time() as Millis * 1000).filter(|started| *started > 0),
        })
    }
}

/// On Windows the game is a process under its own name, so the list of names is all that is read: no other process
/// is opened, and the game's only to ask when it started, with the least right there is. (sysinfo opens every
/// process, the game too, with the right to read its memory, and keeps it open: not something to do to a game that
/// looks out for cheats.) Untested: written against Windows' documentation and compiled, never run.
#[cfg(windows)]
mod os {
    use super::{is_overwatch, newest, Seen};
    use crate::Millis;
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    /// What GetExitCodeProcess says of a process that hasn't ended (STILL_ACTIVE).
    const STILL_ACTIVE: u32 = 259;
    /// From 1601, in tenths of a microsecond, to 1970 in milliseconds.
    const TICKS_PER_MILLI: i64 = 10_000;
    const TO_1970: Millis = 11_644_473_600_000;
    const GAME: &str = "Overwatch.exe";

    pub struct Processes;

    enum State {
        Running(Millis),
        Ended,
        /// It can't be asked (another user's, or guarded).
        Unknown,
    }

    impl Processes {
        pub fn new() -> Result<Self, String> {
            Ok(Self)
        }

        pub fn one(&mut self, pid: u32) -> Option<Seen> {
            match state(pid) {
                State::Running(started) => Some(Seen {
                    pid,
                    started: Some(started),
                }),
                State::Ended | State::Unknown => None,
            }
        }

        pub fn all(&mut self) -> Option<Seen> {
            newest(games().into_iter().filter_map(|pid| match state(pid) {
                State::Running(started) => Some(Seen {
                    pid,
                    started: Some(started),
                }),
                State::Unknown => Some(Seen { pid, started: None }),
                State::Ended => None,
            }))
        }

        /// No Wine on Windows: the log is in the player's own Documents.
        pub fn prefix(&mut self, _pid: u32) -> Option<PathBuf> {
            None
        }
    }

    /// Every process named as the game.
    fn games() -> Vec<u32> {
        let mut found = Vec::new();
        // SAFETY: the entry is this function's own, zeroed and told its size as the calls ask; the snapshot is used
        // only while open and closed before returning.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
                return found;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot, &mut entry);
            while more != 0 {
                let name = &entry.szExeFile;
                let length = name.iter().position(|c| *c == 0).unwrap_or(name.len());
                // Only a name as long as the game's is worth turning into text.
                if length == GAME.len()
                    && is_overwatch::<&str>(&String::from_utf16_lossy(&name[..length]), &[])
                {
                    found.push(entry.th32ProcessID);
                }
                more = Process32NextW(snapshot, &mut entry);
            }
            CloseHandle(snapshot);
        }
        found
    }

    fn state(pid: u32) -> State {
        // SAFETY: the handle is checked before use and closed before returning; every pointer is to a local that
        // outlives the call.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return State::Unknown;
            }
            let mut code = 0u32;
            let zero = FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            };
            let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
            let state = if GetExitCodeProcess(process, &mut code) != 0 && code != STILL_ACTIVE {
                State::Ended
            } else if GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user)
                != 0
            {
                let ticks = ((created.dwHighDateTime as i64) << 32) | created.dwLowDateTime as i64;
                State::Running(ticks / TICKS_PER_MILLI - TO_1970)
            } else {
                State::Unknown
            };
            CloseHandle(process);
            state
        }
    }
}

/// The process is Overwatch.exe by name (Windows), by the Windows path Wine puts in argv[0] (what Recall's own
/// scan of `ps` looks for on a Mac), or a Wine loader started with it. Other programs that only mention the file, such
/// as an editor or grep, are not.
///
/// On Windows this is asked of the few processes named as the game. On a Mac and on Linux every process is asked
/// at every look, with `is_game`: the same rule on the bytes the system gives, which the tests hold to this one.
#[cfg(any(windows, test))]
fn is_overwatch<S: AsRef<str>>(name: &str, command: &[S]) -> bool {
    let is_game = |path: &str| file_name(path).eq_ignore_ascii_case("Overwatch.exe");
    let first = command.first().map_or("", |a| a.as_ref());
    let loader = [name, first]
        .iter()
        .any(|p| file_name(p).to_ascii_lowercase().starts_with("wine"));
    is_game(name)
        || is_game(first)
        || (loader && command.iter().skip(1).any(|a| is_game(a.as_ref())))
}

/// The last part of a Windows or a Unix path.
#[cfg(any(windows, test))]
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path).trim_end()
}

/// `is_overwatch` on the bytes as the system gives them: the process's name, and its arguments one after the other,
/// each ended by a zero. Empty arguments don't count, and only the first `at_most` are arguments (on a Mac the
/// environment comes after them). No text is made of any of it and no list: a `const fn`, so that the compiler
/// sees to it that nothing here allocates, for every process at every look.
#[cfg(any(unix, test))]
const fn is_game(name: &[u8], arguments: &[u8], at_most: usize) -> bool {
    const GAME: &[u8] = b"Overwatch.exe";
    const LOADER: &[u8] = b"wine";
    let name = last_part(name);
    if same(name, GAME) {
        return true;
    }
    let mut loader = begins(name, LOADER);
    let (mut at, mut taken) = (0, 0);
    while taken < at_most {
        while at < arguments.len() && arguments[at] == 0 {
            at += 1;
        }
        if at == arguments.len() {
            break;
        }
        let from = at;
        while at < arguments.len() && arguments[at] != 0 {
            at += 1;
        }
        let argument = last_part(arguments.split_at(at).0.split_at(from).1);
        let game = same(argument, GAME);
        if taken == 0 {
            // The first is the game itself, or the loader's own name; without a loader the rest tell nothing.
            if game {
                return true;
            }
            loader = loader || begins(argument, LOADER);
            if !loader {
                return false;
            }
        } else if game {
            return true;
        }
        taken += 1;
    }
    false
}

/// `file_name` on bytes: what follows the last stroke, without the blanks at its end. Bytes that aren't UTF-8 are
/// no stroke and no blank here, and none in the text made of them either (they become U+FFFD there).
#[cfg(any(unix, test))]
const fn last_part(path: &[u8]) -> &[u8] {
    let mut from = path.len();
    while from > 0 && !matches!(path[from - 1], b'/' | b'\\') {
        from -= 1;
    }
    let mut part = path.split_at(from).1;
    loop {
        let blank = blank_at_end(part);
        if blank == 0 {
            return part;
        }
        part = part.split_at(part.len() - blank).0;
    }
}

/// How many bytes the blank character at the end takes (what `str::trim_end` takes off: Unicode's White_Space, in
/// UTF-8); 0 when the end is no blank.
#[cfg(any(unix, test))]
const fn blank_at_end(text: &[u8]) -> usize {
    let length = text.len();
    if length >= 1 && matches!(text[length - 1], 0x09..=0x0d | b' ') {
        return 1;
    }
    // U+0085 and U+00A0.
    if length >= 2 && text[length - 2] == 0xc2 && matches!(text[length - 1], 0x85 | 0xa0) {
        return 2;
    }
    // U+1680, U+2000 to U+200A, U+2028, U+2029, U+202F, U+205F and U+3000.
    if length >= 3
        && matches!(
            (text[length - 3], text[length - 2], text[length - 1]),
            (0xe1, 0x9a, 0x80)
                | (0xe2, 0x80, 0x80..=0x8a | 0xa8 | 0xa9 | 0xaf)
                | (0xe2, 0x81, 0x9f)
                | (0xe3, 0x80, 0x80)
        )
    {
        return 3;
    }
    0
}

/// The same but for the case of ASCII letters.
#[cfg(any(unix, test))]
const fn same(text: &[u8], other: &[u8]) -> bool {
    text.len() == other.len() && begins(text, other)
}

#[cfg(any(unix, test))]
const fn begins(text: &[u8], with: &[u8]) -> bool {
    if text.len() < with.len() {
        return false;
    }
    let mut at = 0;
    while at < with.len() {
        if !text[at].eq_ignore_ascii_case(&with[at]) {
            return false;
        }
        at += 1;
    }
    true
}

/// What Linux tells in /proc/stat and in a process's /proc/<pid>/stat, taken apart as sysinfo took it, so that the
/// same processes and the same start come out. Apart from the files themselves, so that it is tested on every
/// system.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
mod linux {
    use crate::Millis;

    /// What the kernel marks its own threads with (PF_KTHREAD in include/linux/sched.h).
    pub const PF_KTHREAD: u64 = 0x0020_0000;

    pub struct Stat<'a> {
        /// The process's name as it is now (the kernel keeps fifteen bytes of it).
        pub name: &'a [u8],
        pub state: u8,
        pub flags: u64,
        /// When it started, in the clock's ticks since the system did.
        pub start: u64,
    }

    impl Stat<'_> {
        /// A zombie (Z) or dead (X, x): ended, and only waiting to be taken note of.
        pub fn gone(&self) -> bool {
            matches!(self.state, b'Z' | b'X' | b'x')
        }
    }

    /// "pid (name) state ppid pgrp session tty tpgid flags … starttime …". The name may hold blanks and brackets
    /// of its own, so it ends at the last ")". A field that isn't there or isn't a number is 0, as sysinfo had it.
    pub fn stat(line: &[u8]) -> Option<Stat<'_>> {
        let rest = &line[line.iter().position(|byte| *byte == b' ')? + 1..];
        let close = rest.iter().rposition(|byte| *byte == b')')?;
        let name = rest.get(1..close)?;
        let mut fields = rest[close + 1..]
            .split(|byte| *byte == b' ')
            .filter(|field| !field.is_empty());
        let state = fields.next().and_then(|state| state.first().copied());
        // After the state: the flags are the sixth field on, the start the thirteenth after those.
        let flags = fields.nth(5).and_then(number);
        let start = fields.nth(12).and_then(number);
        Some(Stat {
            name,
            state: state.unwrap_or(0),
            flags: flags.unwrap_or(0),
            start: start.unwrap_or(0),
        })
    }

    /// A number written in digits and nothing else.
    pub fn number(digits: &[u8]) -> Option<u64> {
        digits.iter().try_fold(0u64, |number, digit| {
            let digit = digit.is_ascii_digit().then(|| u64::from(digit - b'0'))?;
            number.checked_mul(10)?.checked_add(digit)
        })
    }

    /// When the system started, in seconds since 1970: the "btime" line of /proc/stat.
    pub fn boot(stat: &[u8]) -> Option<u64> {
        let mut lines = stat.split(|byte| *byte == b'\n');
        let line = lines.find(|line| line.starts_with(b"btime"))?;
        let mut fields = line.split(|byte| *byte == b' ').filter(|f| !f.is_empty());
        fields.nth(1).and_then(number)
    }

    /// A process's start in milliseconds since 1970, to the second, as sysinfo worked it out: whole seconds since
    /// the system started, added to when that was. None when that comes to nothing.
    pub fn started(boot: u64, tick: u64, start: u64) -> Option<Millis> {
        let seconds = (start / tick.max(1)).saturating_add(boot);
        Some((seconds as Millis).wrapping_mul(1000)).filter(|started| *started > 0)
    }
}

/// What a Mac's kernel tells of a process's arguments (sysctl KERN_PROCARGS2), taken apart as sysinfo took it, so
/// that the same name, arguments and environment come out. Apart from the call itself, so that it is tested on
/// Linux too.
#[cfg(any(target_os = "macos", all(unix, test)))]
mod mac {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    pub struct Told<'a> {
        /// The program's file name: the last part of the path it was started from.
        pub name: &'a [u8],
        /// How many arguments the process was started with.
        pub count: usize,
        /// The arguments, each ended by a zero or several, then the environment the same way.
        pub rest: &'a [u8],
    }

    /// argc as a number of the machine's own, the program's path up to its zero, and the rest. None for less than
    /// a number.
    pub fn told(data: &[u8]) -> Option<Told<'_>> {
        let (count, rest) = data.split_first_chunk::<4>()?;
        let end = rest.iter().position(|byte| *byte == 0);
        let (path, rest) = rest.split_at(end.unwrap_or(rest.len()));
        let name = Path::new(OsStr::from_bytes(path)).file_name();
        Some(Told {
            name: name.map_or(&[], OsStrExt::as_bytes),
            count: usize::try_from(i32::from_ne_bytes(*count)).unwrap_or(0),
            rest,
        })
    }

    impl<'a> Told<'a> {
        /// What isn't empty: the first `count` are the arguments, as sysinfo counted them, the rest the
        /// environment (and the kernel's own notes after it, which name no prefix).
        fn strings(&self) -> impl Iterator<Item = &'a [u8]> {
            let strings = self.rest.split(|byte| *byte == 0);
            strings.filter(|string| !string.is_empty())
        }

        #[cfg(test)]
        pub fn arguments(&self) -> impl Iterator<Item = &'a [u8]> {
            self.strings().take(self.count)
        }

        pub fn environment(&self) -> Vec<&'a OsStr> {
            let entries = self.strings().skip(self.count);
            entries.map(OsStr::from_bytes).collect()
        }
    }

    /// A name the kernel keeps in a fixed room, up to its closing zero.
    pub fn until_zero(name: &[u8]) -> &[u8] {
        let end = name.iter().position(|byte| *byte == 0);
        &name[..end.unwrap_or(name.len())]
    }
}

/// The Wine prefix a process was started in, from its environment ("NAME=value" entries): WINEPREFIX, which Wine's
/// launchers set (Recall, CrossOver, Lutris, Bottles, Heroic, Proton itself), or the folder Steam gives Proton, whose
/// prefix is the "pfx" inside. None for plain Wine in its default ~/.wine, which sets neither.
#[cfg(unix)]
pub fn wine_prefix<S: AsRef<std::ffi::OsStr>>(environment: &[S]) -> Option<PathBuf> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let folder = |name: &str| {
        environment.iter().find_map(|entry| {
            let value = entry.as_ref().as_bytes().strip_prefix(name.as_bytes())?;
            let folder = Path::new(OsStr::from_bytes(value.strip_prefix(b"=")?));
            folder.is_absolute().then_some(folder)
        })
    };
    folder("WINEPREFIX")
        .map(Path::to_path_buf)
        .or_else(|| folder("STEAM_COMPAT_DATA_PATH").map(|steam| steam.join("pfx")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_game_and_nothing_else() {
        let windows = r"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe";
        for (name, command) in [
            ("Overwatch.exe", vec![]),
            ("wine", vec![windows]),
            ("wine64-preloader", vec![windows, "-uid", "prometheus"]),
            ("wine", vec!["/x/bin/wine", windows]),
            ("Main", vec!["Z:/Games/Overwatch/_retail_/overwatch.exe"]),
        ] {
            assert!(is_overwatch(name, &command), "{name} {command:?}");
        }
        for (name, command) in [
            ("grep", vec!["grep", "Overwatch.exe"]),
            ("vim", vec!["vim", "/tmp/Overwatch.exe"]),
            ("wine", vec!["/x/bin/wine", r"C:\Overwatch Launcher.exe"]),
            ("Overwatch Launcher.exe", vec![]),
            ("ow-presence", vec!["ow-presence", "--log", "Overwatch.log"]),
            ("", vec![]),
        ] {
            assert!(!is_overwatch(name, &command), "{name} {command:?}");
        }
    }

    #[test]
    fn a_start_the_system_didnt_tell_is_not_known() {
        assert!(!Scanner::new().unwrap().start_known(), "nothing found yet");
        let game = Game {
            pid: 7,
            started: 1_792_000_000_000,
        };
        assert!(!Scanner::found_without_start(game).start_known());
    }

    #[test]
    fn the_newest_of_several() {
        let seen = |pid, started| Seen { pid, started };
        let games = [
            seen(40, Some(2_000)),
            seen(90, Some(1_000)),
            seen(41, Some(2_000)),
            seen(99, None),
        ];
        assert_eq!(newest(games.into_iter()), Some(seen(41, Some(2_000))));
        assert_eq!(newest([seen(7, None)].into_iter()), Some(seen(7, None)));
        assert_eq!(newest(std::iter::empty()), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_prefix_from_the_environment() {
        let prefix = |environment: &[&str]| wine_prefix(environment);
        let path = |text: &str| Some(PathBuf::from(text));
        assert_eq!(prefix(&[]), None);
        assert_eq!(prefix(&["HOME=/home/ana", "PATH=/usr/bin"]), None);
        assert_eq!(
            prefix(&["HOME=/home/ana", "WINEPREFIX=/home/ana/Games/battlenet"]),
            path("/home/ana/Games/battlenet")
        );
        // Recall's, with a space in it.
        let recall = "/Users/ana/Library/Application Support/Overwatch2Mac/environment";
        assert_eq!(
            prefix(&[&format!("WINEPREFIX={recall}"), "WINEARCH=win64"]),
            path(recall)
        );
        // Steam names the folder around the prefix; Proton's own WINEPREFIX, when there, is the prefix itself.
        let steam = "STEAM_COMPAT_DATA_PATH=/mnt/games/steamapps/compatdata/2357570";
        assert_eq!(
            prefix(&[steam]),
            path("/mnt/games/steamapps/compatdata/2357570/pfx")
        );
        assert_eq!(
            prefix(&[steam, "WINEPREFIX=/elsewhere/pfx"]),
            path("/elsewhere/pfx")
        );
        // Not a whole path, empty, or only a name that starts the same: none.
        assert_eq!(prefix(&["WINEPREFIX=", "WINEPREFIX=relative/prefix"]), None);
        assert_eq!(
            prefix(&["WINEPREFIXES=/a", "XWINEPREFIX=/b", "WINEPREFIX"]),
            None
        );
        // A value with = in it is whole.
        assert_eq!(prefix(&["WINEPREFIX=/a=b/c"]), path("/a=b/c"));
        // A broken one doesn't hide a good one after it.
        assert_eq!(prefix(&["WINEPREFIX=", "WINEPREFIX=/good"]), path("/good"));
    }

    /// A look sees every process there is, other tests' stand-in games too: those that start one take turns.
    #[cfg(unix)]
    static STAND_INS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[cfg(unix)]
    fn my_turn() -> std::sync::MutexGuard<'static, ()> {
        STAND_INS.lock().unwrap_or_else(|held| held.into_inner())
    }

    /// The real scan, with a process made to look like the game under Wine: found by its number, read alone after,
    /// and gone when it ends.
    #[cfg(unix)]
    #[test]
    fn finds_a_running_game_and_sees_it_end() {
        let _turn = my_turn();
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};
        let prefix = "/tmp/owp-test-prefix/not there";
        let spawned = Command::new("sleep")
            .arg("30")
            .arg0(r"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe")
            .env("WINEPREFIX", prefix)
            .stdin(Stdio::null())
            .spawn();
        // No `sleep` to run here: nothing to test with.
        let Ok(mut child) = spawned else { return };
        let mut scanner = Scanner::new().unwrap();
        let game = scanner.look();
        let again = scanner.look();
        let start_known = scanner.start_known();
        let found_prefix = scanner.prefix().map(Path::to_path_buf);
        child.kill().unwrap();
        child.wait().unwrap();
        let after = scanner.look();

        let game = game.expect("the process list shows the test's own child");
        assert_eq!(game.pid, child.id());
        assert!(start_known, "the system says when it started");
        let age = crate::now_millis() - game.started;
        assert!((-2_000..120_000).contains(&age), "started {age} ms ago");
        assert_eq!(again, Some(game));
        // Linux lets a user read their own processes' environment. macOS does too, except for some of Apple's own
        // programs, and `sleep` is one of those: there, none is as good.
        if cfg!(target_os = "linux") {
            assert_eq!(found_prefix, Some(PathBuf::from(prefix)));
        } else {
            assert!(found_prefix.is_none() || found_prefix == Some(PathBuf::from(prefix)));
        }
        // Gone (unless the real game happens to be running beside the tests).
        assert_ne!(after.map(|game| game.pid), Some(child.id()));
        assert!(after.is_some() || scanner.prefix().is_none());
    }

    /// Numbers that look random and are the same at every run.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as usize % sides
        }

        fn pick<'a, T: ?Sized>(&mut self, from: &[&'a T]) -> &'a T {
            from[self.roll(from.len())]
        }
    }

    fn lossy(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }

    /// Names and arguments as a system may give them: the game's and the loaders' in every spelling, with blanks of
    /// every kind and strokes at either end, look-alikes, and bytes that are no text at all.
    const PIECES: [&[u8]; 58] = [
        b"",
        b"Overwatch.exe",
        b"overwatch.EXE",
        b"OVERWATCH.EXE ",
        b"Overwatch.exe\t\n\x0b\x0c\r ",
        b" Overwatch.exe",
        b"Overwatch.exe\x1c",
        b"Overwatch.exe\x1f",
        b"Overwatch.exe\x08",
        "Overwatch.exe\u{85}".as_bytes(),
        "Overwatch.exe\u{a0}".as_bytes(),
        "Overwatch.exe\u{1680}".as_bytes(),
        "Overwatch.exe\u{2000}\u{2005}\u{200a}".as_bytes(),
        "Overwatch.exe\u{2028}\u{2029}\u{202f}\u{205f}\u{3000} ".as_bytes(),
        "Overwatch.exe\u{200b}".as_bytes(),
        "Overwatch.exe\u{180e}".as_bytes(),
        "Overwatch.exe\u{feff}".as_bytes(),
        "Overwatch.exe\u{a0}x".as_bytes(),
        "\u{a0}Overwatch.exe".as_bytes(),
        "Overwatch\u{a0}.exe".as_bytes(),
        b"Overwatch.exe\xc2",
        b"Overwatch.exe\xe2\x80",
        b"Overwatch.exe\x80\xa0",
        b"Overwatch.exe\xc2\xc2\xa0",
        b"Overwatch.exe\xe2\x80\x80\xa0",
        b"Overwatch.exe\xff",
        b"\xffOverwatch.exe",
        b"Overwatch\xff.exe",
        b"Overwatch.exeX",
        b"XOverwatch.exe",
        b"Overwatch",
        b"Overwatch Launcher.exe",
        br"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe",
        br"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe ",
        br"C:\Overwatch Launcher.exe",
        b"Z:/Games/Overwatch/_retail_/overwatch.exe",
        b"/tmp/Overwatch.exe",
        b"/tmp/Overwatch.exe/",
        b"/tmp/Overwatch.exe/ ",
        br"x\Overwatch.exe\",
        br"/a\b/Overwatch.exe",
        b"\xff/Overwatch.exe",
        "/\u{3000}/Overwatch.exe\u{3000}".as_bytes(),
        b"wine",
        b"WINE64",
        b"wine64-preloader",
        b"wineserver",
        b"/x/bin/wine",
        br"C:\windows\system32\wineboot.exe",
        b"/opt/wine-stable/bin/Wine-Preloader ",
        b"win",
        b"swine",
        b"win\xffe",
        b"wine\xff",
        b"grep",
        b"vim",
        b"-uid",
        b"ow-presence",
    ];

    /// The rule as it was asked of sysinfo's answers: text made of the name and of each argument that isn't empty,
    /// of the first `at_most` of them.
    fn was_the_game(name: &[u8], arguments: &[&[u8]], at_most: usize) -> bool {
        let arguments = arguments.iter().filter(|argument| !argument.is_empty());
        let command: Vec<String> = arguments.take(at_most).map(|a| lossy(a)).collect();
        is_overwatch(&lossy(name), &command)
    }

    /// The arguments as the system keeps them: one after the other, each ended by a zero, or by several.
    fn in_a_row(arguments: &[&[u8]], zeros: usize) -> Vec<u8> {
        let mut row = Vec::new();
        for argument in arguments {
            row.extend_from_slice(argument);
            row.extend(std::iter::repeat_n(0, zeros));
        }
        row
    }

    // Worked out by the compiler: nothing the rule does allocates, or it wouldn't build.
    const _: () = {
        let windows = br"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe";
        assert!(is_game(b"wine64-preloader", windows, usize::MAX));
        assert!(is_game(
            b"Main",
            b"/x/wine\0-uid\0Z:/overwatch.EXE \0",
            usize::MAX
        ));
        assert!(!is_game(b"Main", b"/x/wine\0-uid\0Z:/overwatch.EXE \0", 2));
        assert!(!is_game(b"grep", b"grep\0Overwatch.exe\0", usize::MAX));
        assert!(is_game(b"Overwatch.exe", b"", 0));
    };

    /// The rule on the system's bytes says what the rule on text said, of every name with every command line of up
    /// to two arguments from the pieces, and of many longer ones and many of odd bytes.
    #[test]
    fn the_game_is_known_from_bytes_as_from_text() {
        let mut compared = 0;
        let mut games = 0;
        let mut check = |name: &[u8], arguments: &[&[u8]], zeros: usize, at_most: usize| {
            let row = in_a_row(arguments, zeros);
            let was = was_the_game(name, arguments, at_most);
            assert_eq!(
                is_game(name, &row, at_most),
                was,
                "{:?} {:?} (the first {at_most})",
                lossy(name),
                arguments.iter().map(|a| lossy(a)).collect::<Vec<_>>()
            );
            compared += 1;
            games += usize::from(was);
        };
        for name in PIECES {
            check(name, &[], 1, usize::MAX);
            for first in PIECES {
                check(name, &[first], 1, usize::MAX);
                check(name, &[first], 1, 0);
                for second in PIECES {
                    check(name, &[first, second], 1, usize::MAX);
                    check(name, &[first, second], 2, 1);
                }
            }
        }
        // Longer command lines, some with empty arguments in them, and on a Mac's count of them.
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
        for _ in 0..60_000 {
            let name = dice.pick(&PIECES);
            let arguments: Vec<&[u8]> = (0..dice.roll(7)).map(|_| dice.pick(&PIECES)).collect();
            let at_most = [usize::MAX, dice.roll(8)][dice.roll(2)];
            check(name, &arguments, 1 + dice.roll(3), at_most);
        }
        // Bytes thrown together: strokes, blanks, parts of blanks, and the letters that matter.
        let letters =
            b"/\\ \t\n\xc2\x85\xa0\xe1\x9a\xe2\x80\x81\x9f\xa8\xe3\x8a\xffOverwatch.exeWINE64-";
        for _ in 0..60_000 {
            let word = |dice: &mut Dice| -> Vec<u8> {
                let mut word = match dice.roll(4) {
                    0 => b"Overwatch.exe".to_vec(),
                    1 => b"wine".to_vec(),
                    _ => Vec::new(),
                };
                let more = dice.roll(6);
                let at_end = dice.roll(2) == 0;
                for _ in 0..more {
                    let letter = letters[dice.roll(letters.len())];
                    let at = if at_end {
                        word.len()
                    } else {
                        dice.roll(word.len() + 1)
                    };
                    word.insert(at, letter);
                }
                word
            };
            let name = word(&mut dice);
            let arguments: Vec<Vec<u8>> = (0..dice.roll(4)).map(|_| word(&mut dice)).collect();
            let arguments: Vec<&[u8]> = arguments.iter().map(Vec::as_slice).collect();
            check(&name, &arguments, 1, usize::MAX);
        }
        assert!(compared > 300_000, "{compared}");
        assert!(games > 10_000 && games < compared / 2, "{games}");
    }

    /// The existing cases, asked of the bytes.
    #[test]
    fn knows_the_game_from_bytes_and_nothing_else() {
        let windows = br"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe";
        type Case<'a> = (&'a [u8], Vec<&'a [u8]>, bool);
        let cases: [Case; 11] = [
            (b"Overwatch.exe", vec![], true),
            (b"wine", vec![windows], true),
            (
                b"wine64-preloader",
                vec![windows, b"-uid", b"prometheus"],
                true,
            ),
            (b"wine", vec![b"/x/bin/wine", windows], true),
            (
                b"Main",
                vec![b"Z:/Games/Overwatch/_retail_/overwatch.exe"],
                true,
            ),
            (b"grep", vec![b"grep", b"Overwatch.exe"], false),
            (b"vim", vec![b"vim", b"/tmp/Overwatch.exe"], false),
            (
                b"wine",
                vec![b"/x/bin/wine", br"C:\Overwatch Launcher.exe"],
                false,
            ),
            (b"Overwatch Launcher.exe", vec![], false),
            (
                b"ow-presence",
                vec![b"ow-presence", b"--log", b"Overwatch.log"],
                false,
            ),
            (b"", vec![], false),
        ];
        for (name, command, game) in cases {
            let row = in_a_row(&command, 1);
            assert_eq!(is_game(name, &row, usize::MAX), game, "{}", lossy(name));
            assert_eq!(was_the_game(name, &command, usize::MAX), game);
        }
        // Wine's own rewriting: the Windows path moved to the front, zeros where the rest was.
        let mut rewritten = windows.to_vec();
        rewritten.extend([0; 40]);
        assert!(is_game(b"wine64-preloader", &rewritten, usize::MAX));
        assert!(is_game(b"Overwatch.exe", &[0; 16], usize::MAX));
        assert!(!is_game(b"wine64-preloader", &[0; 16], usize::MAX));
    }

    /// A process's `stat` as sysinfo took it apart, written out here step by step as it did: the name, the state's
    /// letter, the flags and the start, each as it stood there.
    fn stat_as_it_was(line: &[u8]) -> Option<(Vec<u8>, u8, Option<u64>, u64)> {
        fn digits(field: &[u8]) -> Option<u64> {
            let mut number: u64 = 0;
            for digit in field {
                if !digit.is_ascii_digit() {
                    return None;
                }
                number = number
                    .checked_mul(10)?
                    .checked_add(u64::from(digit - b'0'))?;
            }
            Some(number)
        }
        // Everything after the pid: "(name) state ppid …".
        let line = line.splitn(2, |byte| *byte == b' ').nth(1)?;
        let close = line.iter().rposition(|byte| *byte == b')')?;
        // sysinfo cut the name from the second byte without looking: nothing to hold to when there is none.
        let name = line.get(1..close)?.to_vec();
        let mut fields = line[close + 1..]
            .split(|byte| *byte == b' ')
            .filter(|field| !field.is_empty());
        let state = fields.next().and_then(|field| field.first().copied());
        let _parent = fields.next();
        // The group, the session, the terminal and its group, then the flags.
        let flags = fields.nth(4).and_then(digits);
        // Four counts of faults, then the time spent as the user and in the system.
        let _user = fields.nth(4);
        let _system = fields.next();
        // The children's two times, the priority, the niceness, the threads and a timer, then the start.
        let start = fields.nth(6).and_then(digits).unwrap_or(0);
        Some((name, state.unwrap_or(0), flags, start))
    }

    #[test]
    fn a_stat_line_is_read_as_sysinfo_read_it() {
        let real = b"4242 (Overwatch.exe) S 1 4242 4242 0 -1 4194560 1543 0 2 0 37 12 0 0 20 0 9 0 \
            8675309 1218236416 23044 18446744073709551615 1 1 0 0 0 0 0 4096 0 0 0 0 17 3 0 0 0 0 0 0 0 0 0 0 0 0 0\n";
        let stat = linux::stat(real).unwrap();
        assert_eq!((stat.name, stat.state), (&b"Overwatch.exe"[..], b'S'));
        assert_eq!((stat.flags, stat.start), (4_194_560, 8_675_309));
        assert!(!stat.gone() && stat.flags & linux::PF_KTHREAD == 0);
        let thread = b"2 (kthreadd) S 0 0 0 0 -1 2129984 0 0 0 0 0 1 0 0 20 0 1 0 3 0 0 18446744073709551615\n";
        assert!(linux::stat(thread).unwrap().flags & linux::PF_KTHREAD != 0);
        for (state, gone) in [
            ("Z", true),
            ("X", true),
            ("x", true),
            ("R", false),
            ("D", false),
        ] {
            let line = format!("7 (a) {state} 1 7 7 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 5 0 0\n");
            assert_eq!(
                linux::stat(line.as_bytes()).unwrap().gone(),
                gone,
                "{state}"
            );
        }

        // Names with blanks and brackets of their own, fields missing, doubled, or no numbers, lines cut short.
        let names: [&[u8]; 12] = [
            b"a",
            b"",
            b"Overwatch.exe",
            b"wine64-preloader",
            b"a b",
            b"a) S 1 2 3 (b",
            b"((",
            b"))",
            b") R 0 (",
            b"Web Content",
            b"\xff\xfe",
            b"kworker/0:1H-events_highpri",
        ];
        let fields: [&[u8]; 12] = [
            b"S",
            b"Z",
            b"0",
            b"1",
            b"-1",
            b"4194560",
            b"2129984",
            b"8675309",
            b"18446744073709551615",
            b"18446744073709551616",
            b"12x",
            b"",
        ];
        let mut dice = Dice(0x2545_f491_4f6c_dd1d);
        let (mut compared, mut read) = (0, 0);
        for round in 0..40_000 {
            let mut line = Vec::new();
            if dice.roll(20) > 0 {
                line.extend_from_slice(dice.pick(&[&b"1"[..], b"4242", b"", b"x"]));
                line.push(b' ');
            }
            if dice.roll(20) > 0 {
                line.push(b'(');
            }
            line.extend_from_slice(dice.pick(&names));
            if dice.roll(20) > 0 {
                line.push(b')');
            }
            for at in 0..dice.roll(30) {
                line.extend(std::iter::repeat_n(b' ', 1 + dice.roll(8) / 7));
                // Mostly a line as the kernel writes it, with something odd in a field now and then.
                let usual: &[u8] = match at {
                    0 => b"S",
                    6 => b"4194560",
                    19 => b"8675309",
                    _ => b"0",
                };
                line.extend_from_slice(if dice.roll(6) == 0 {
                    dice.pick(&fields)
                } else {
                    usual
                });
            }
            if dice.roll(2) == 0 {
                line.push(b'\n');
            }
            if round % 8 == 0 && !line.is_empty() {
                line.truncate(dice.roll(line.len()));
            }
            let (ours, theirs) = (linux::stat(&line), stat_as_it_was(&line));
            assert_eq!(ours.is_some(), theirs.is_some(), "{:?}", lossy(&line));
            compared += 1;
            let (Some(ours), Some(theirs)) = (ours, theirs) else {
                continue;
            };
            read += 1;
            let told = (ours.name.to_vec(), ours.state, ours.start);
            assert_eq!(told, (theirs.0, theirs.1, theirs.3), "{:?}", lossy(&line));
            // sysinfo took a process whose flags it couldn't read for no thread of the kernel's.
            assert_eq!(ours.flags, theirs.2.unwrap_or(0), "{:?}", lossy(&line));
            assert_eq!(ours.gone(), matches!(theirs.1, b'Z' | b'X' | b'x'));
        }
        assert!(read > 20_000 && read < compared, "{read} of {compared}");
    }

    #[test]
    fn the_start_from_the_systems_own() {
        // When the system started, and a start in ticks since then: whole seconds, added.
        let stat =
            b"cpu  10 0 20 3000 0 0 0 0 0 0\nintr 5 0\nctxt 9\nbtime 1767204000\nprocesses 77\n";
        assert_eq!(linux::boot(stat), Some(1_767_204_000));
        assert_eq!(linux::boot(b"btime   12  \n"), Some(12));
        for none in [
            &b""[..],
            b"cpu 1 2\n",
            b"btime\n",
            b"btime x\n",
            b"btime 1x\n",
            b" btime 5\n",
        ] {
            assert_eq!(linux::boot(none), None, "{:?}", lossy(none));
        }
        assert_eq!(
            linux::started(1_767_204_000, 100, 8_675_309),
            Some(1_767_290_753_000)
        );
        assert_eq!(
            linux::started(1_767_204_000, 100, 99),
            Some(1_767_204_000_000)
        );
        assert_eq!(
            linux::started(1_767_204_000, 250, 250),
            Some(1_767_204_001_000)
        );
        // Nothing known of either: no start, and the scan then takes when it first saw the game.
        assert_eq!(linux::started(0, 100, 0), None);
        assert_eq!(linux::started(0, 100, 99), None);
        // As sysinfo worked it out, whatever the numbers.
        let mut dice = Dice(0x1234_5678_9abc_def1);
        for _ in 0..20_000 {
            let boot = [0, 1_767_204_000, dice.roll(usize::MAX) as u64][dice.roll(3)];
            let tick = [100, 250, 1000, 1 + dice.roll(5_000) as u64][dice.roll(4)];
            let start = dice.roll(usize::MAX) as u64 >> dice.roll(64);
            let seconds = (start / tick).saturating_add(boot);
            let was = Some((seconds as Millis).wrapping_mul(1000)).filter(|started| *started > 0);
            assert_eq!(linux::started(boot, tick, start), was);
        }
        assert_eq!(linux::number(b"0042"), Some(42));
        assert_eq!(linux::number(b"+42"), None);
        assert_eq!(linux::number(b"18446744073709551616"), None);
    }

    /// When the system started is what sysinfo says it is, and the stand-in for it is there to be had.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn the_system_started_when_sysinfo_says() {
        let (boot, stand_in) = os::boot_for_tests();
        assert_eq!(Ok(boot), sysinfo::System::boot_time().map_err(|_| ()));
        if cfg!(target_os = "linux") {
            let now = (crate::now_millis() / 1000) as u64;
            assert!(boot > 0 && boot <= now, "{boot}");
            assert!(stand_in > 0 && stand_in <= now - boot + 5, "{stand_in}");
        }
    }

    /// A name, the arguments and the environment.
    #[cfg(unix)]
    type ToldAsItWas = (Vec<u8>, Vec<Vec<u8>>, Vec<Vec<u8>>);

    /// What a Mac's kernel tells of a process's arguments as sysinfo took it apart, written out here step by step
    /// as it did: the name, the arguments, the environment.
    #[cfg(unix)]
    fn told_as_it_was(data: &[u8]) -> Option<ToldAsItWas> {
        use std::os::unix::ffi::OsStrExt;
        fn without_zeros(mut data: &[u8]) -> &[u8] {
            while data.first() == Some(&0) {
                data = &data[1..];
            }
            data
        }
        // sysinfo read the count whatever there was: nothing to hold to when there isn't one.
        let mut count = i32::from_ne_bytes(*data.first_chunk::<4>()?);
        let mut data = &data[4..];
        let end = data
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(data.len());
        let path = Path::new(std::ffi::OsStr::from_bytes(&data[..end]));
        let name = path.file_name().unwrap_or_default().as_bytes().to_vec();
        data = &data[end..];
        let mut arguments = Vec::new();
        if count >= 1 {
            data = without_zeros(data);
            while count > 0 && !data.is_empty() {
                let end = data
                    .iter()
                    .position(|byte| *byte == 0)
                    .unwrap_or(data.len());
                if end > 0 {
                    arguments.push(data[..end].to_vec());
                }
                data = without_zeros(&data[end..]);
                count -= 1;
            }
        }
        let mut environment = Vec::new();
        data = without_zeros(data);
        while !data.is_empty() {
            let end = data
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(data.len());
            if end == 0 {
                break;
            }
            environment.push(data[..end].to_vec());
            data = without_zeros(&data[end..]);
        }
        Some((name, arguments, environment))
    }

    #[cfg(unix)]
    #[test]
    fn a_macs_arguments_are_read_as_sysinfo_read_them() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        // As the kernel keeps them for a game under Wine before the loader has rewritten them: the count, the
        // program's path, the arguments, the environment, and its own notes after that.
        let mut real = 3i32.to_ne_bytes().to_vec();
        real.extend_from_slice(b"/Apps/Wine/bin/wine64-preloader\0\0\0\0");
        real.extend_from_slice(
            b"wine64-preloader\0/Apps/Wine/bin/wine64\0C:\\Overwatch\\Overwatch.exe\0",
        );
        real.extend_from_slice(b"HOME=/Users/ana\0WINEPREFIX=/Users/ana/Games/pfx\0\0\0\0");
        real.extend_from_slice(b"executable_path=/Apps/Wine/bin/wine64-preloader\0\0\0");
        let told = mac::told(&real).unwrap();
        assert_eq!((told.name, told.count), (&b"wine64-preloader"[..], 3));
        assert_eq!(told.arguments().count(), 3);
        assert!(is_game(told.name, told.rest, told.count));
        assert_eq!(told.environment().len(), 3);
        assert_eq!(
            wine_prefix(&told.environment()),
            Some(PathBuf::from("/Users/ana/Games/pfx"))
        );
        assert!(mac::told(&real[..3]).is_none());
        // The name the kernel keeps for a process that isn't this user's to read, in its fixed room.
        let mut kept = [0u8; 32];
        kept[..13].copy_from_slice(b"Overwatch.exe");
        assert_eq!(mac::until_zero(&kept), b"Overwatch.exe");
        assert!(is_game(mac::until_zero(&kept), &[], 0));
        assert_eq!(mac::until_zero(b"launchd"), b"launchd");
        assert!(!is_game(mac::until_zero(b"launchd\0\0"), &[], 0));

        let paths: [&[u8]; 12] = [
            b"/Apps/Wine/bin/wine64-preloader",
            b"/Apps/Overwatch.exe",
            b"Overwatch.exe",
            b"/usr/bin/grep",
            b"relative/wine",
            b"/ends/in/a/stroke/",
            b"/ends/in/a/dot/.",
            b"/ends/in/two/..",
            b"/",
            b"",
            b".",
            b"/a/\xff\xfe",
        ];
        let strings: [&[u8]; 14] = [
            b"wine64-preloader",
            b"/Apps/Wine/bin/wine64",
            b"C:\\Program Files (x86)\\Overwatch\\_retail_\\Overwatch.exe",
            b"Overwatch.exe",
            b"-uid",
            b"grep",
            b"",
            b"HOME=/Users/ana",
            b"WINEPREFIX=/Users/ana/Games/pfx",
            b"WINEPREFIX=relative",
            b"WINEPREFIX=",
            b"STEAM_COMPAT_DATA_PATH=/Volumes/Games/compatdata/2357570",
            b"executable_path=/Apps/Wine/bin/wine64-preloader",
            b"\xff=\xfe",
        ];
        let counts = [-1, 0, 1, 2, 3, 4, 7, 1000, i32::MAX, i32::MIN];
        let mut dice = Dice(0x0dd_ba11_5eed_cafe);
        let (mut games, mut prefixes) = (0, 0);
        for round in 0..40_000 {
            let mut data = counts[dice.roll(counts.len())].to_ne_bytes().to_vec();
            data.extend_from_slice(dice.pick(&paths));
            for _ in 0..dice.roll(9) {
                data.extend(std::iter::repeat_n(0, [1, 1, 1, 2, 5, 0][dice.roll(6)]));
                data.extend_from_slice(dice.pick(&strings));
            }
            data.extend(std::iter::repeat_n(0, dice.roll(4)));
            if round % 8 == 0 {
                data.truncate(dice.roll(data.len() + 1));
            }
            let (ours, theirs) = (mac::told(&data), told_as_it_was(&data));
            assert_eq!(ours.is_some(), theirs.is_some(), "{:?}", lossy(&data));
            let (Some(ours), Some((name, arguments, environment))) = (ours, theirs) else {
                continue;
            };
            assert_eq!(ours.name, name, "{:?}", lossy(&data));
            let told: Vec<Vec<u8>> = ours.arguments().map(<[u8]>::to_vec).collect();
            assert_eq!(told, arguments, "{:?}", lossy(&data));
            let told = ours.environment();
            let kept: Vec<&OsStr> = environment.iter().map(|e| OsStr::from_bytes(e)).collect();
            assert_eq!(told, kept, "{:?}", lossy(&data));
            // And so the same game, in the same prefix.
            let arguments: Vec<&[u8]> = arguments.iter().map(Vec::as_slice).collect();
            let game = was_the_game(&name, &arguments, usize::MAX);
            assert_eq!(
                is_game(ours.name, ours.rest, ours.count),
                game,
                "{:?}",
                lossy(&data)
            );
            assert_eq!(wine_prefix(&told), wine_prefix(&kept));
            games += usize::from(game);
            prefixes += usize::from(wine_prefix(&told).is_some());
        }
        assert!(games > 1_000 && prefixes > 1_000, "{games} {prefixes}");
    }

    #[cfg(unix)]
    fn by_pid(shown: Vec<Shown>) -> std::collections::HashMap<u32, Shown> {
        shown.into_iter().map(|shown| (shown.pid, shown)).collect()
    }

    /// The processes that run right now, read the new way and through sysinfo: the same name, command line, state
    /// and start of each, and the same answer to whether it is the game.
    #[cfg(unix)]
    #[test]
    fn every_process_is_told_as_sysinfo_told_it() {
        let mut ours = os::Processes::new().unwrap();
        // Processes come, change and go while they are read. What this reader saw the same before and after
        // sysinfo's look is what sysinfo saw too.
        let mut compared = 0;
        let mut own = false;
        for _ in 0..3 {
            // sysinfo's first sight of each, as the long run's first look was.
            let mut theirs = was::Processes::new().unwrap();
            let before = by_pid(ours.shown());
            let between = by_pid(theirs.shown());
            let after = by_pid(ours.shown());
            for (pid, shown) in &before {
                let (Some(was), Some(again)) = (between.get(pid), after.get(pid)) else {
                    continue;
                };
                if shown != again {
                    continue;
                }
                // Told by number only: what a process is called is nobody's business in a test's output.
                assert!(shown.started == was.started, "the start of {pid}");
                assert!(shown.gone == was.gone, "the state of {pid}");
                assert!(shown.game == was.game, "whether {pid} is the game");
                // Where the arguments are another user's to keep (a Mac), sysinfo named the process by its
                // program's path and this reader by the kernel's name for it: not compared.
                if shown.name.is_some() {
                    assert!(shown.name == was.name, "the name of {pid}");
                    assert!(shown.command == was.command, "the command line of {pid}");
                }
                compared += 1;
                own |= *pid == std::process::id() && shown.name.is_some();
            }
            if own {
                break;
            }
        }
        assert!(
            compared > 0 && own,
            "{compared} compared, the tests themselves: {own}"
        );
    }

    /// A stand-in game, looked for the new way and through sysinfo: the same game found at the same look, under the
    /// same pid and the same start, in the same prefix, followed alike, and lost alike.
    #[cfg(unix)]
    #[test]
    fn the_same_game_as_sysinfo_found() {
        let _turn = my_turn();
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};
        let prefix = "/tmp/owp-test-prefix/the same";
        let spawned = Command::new("sleep")
            .arg("30")
            .arg0(r"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe")
            .env("WINEPREFIX", prefix)
            .stdin(Stdio::null())
            .spawn();
        // No `sleep` to run here: nothing to test with.
        let Ok(mut child) = spawned else { return };
        let pid = child.id();
        let mut ours = os::Processes::new().unwrap();
        let mut theirs = was::Processes::new().unwrap();

        // Found by both, among every process there is.
        let found = by_pid(ours.shown())
            .remove(&pid)
            .and_then(|shown| shown.game);
        let was = by_pid(theirs.shown())
            .remove(&pid)
            .and_then(|shown| shown.game);
        let started = found.and_then(|seen| seen.started);
        // Other tests' stand-ins come and go beside this one: the newest of all is this one or a newer one.
        let newest_of = |seen: Option<Seen>| seen.map(|seen| (seen.started, seen.pid));
        let (all, all_was) = (newest_of(ours.all()), newest_of(theirs.all()));
        // Followed alone.
        let (alone, alone_was) = (ours.one(pid), theirs.one(pid));
        let (again, again_was) = (ours.one(pid), theirs.one(pid));
        let (told_prefix, prefix_was) = (ours.prefix(pid), theirs.prefix(pid));
        let after_prefix = ours.one(pid);

        // Ended, and not yet taken note of by the test that started it: no running game, at this very look.
        child.kill().unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while ours.one(pid).is_some() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let ended = ours.one(pid);
        let ended_was = theirs.one(pid);
        let ended_among_all = by_pid(ours.shown())
            .remove(&pid)
            .and_then(|shown| shown.game);
        child.wait().unwrap();
        let (gone, gone_was) = (ours.one(pid), theirs.one(pid));
        let gone_among_all = by_pid(ours.shown()).contains_key(&pid);

        assert!(found.is_some_and(|seen| seen.pid == pid), "found");
        assert!(started.is_some(), "the system says when it started");
        assert_eq!(found, was, "the same game, pid and start as sysinfo found");
        assert!(all >= newest_of(found) && all_was >= newest_of(found));
        assert_eq!((alone, again), (found, found));
        assert_eq!((alone_was, again_was), (found, found));
        assert_eq!(after_prefix, found);
        assert_eq!(told_prefix, prefix_was, "the same prefix as sysinfo found");
        if cfg!(target_os = "linux") {
            assert_eq!(told_prefix, Some(PathBuf::from(prefix)));
        }
        assert_eq!(
            (ended, ended_among_all),
            (None, None),
            "a zombie is no game"
        );
        // sysinfo knew a zombie at once on Linux; on a Mac it held it for the game until it was gone.
        if cfg!(target_os = "linux") {
            assert_eq!(ended_was, None);
        }
        assert_eq!((gone, gone_was, gone_among_all), (None, None, false));
    }

    /// Proton's loader names the game among its arguments and then takes the name of the program it runs first
    /// (steam.exe): found, it stays the game until it ends, as it did with sysinfo.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_followed_loader_that_changes_its_name_is_still_the_game() {
        let _turn = my_turn();
        use std::io::Write;
        use std::process::{Command, Stdio};
        let folder = std::env::temp_dir().join(format!("owp-loader-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // The shell under two other names stands in: a process's name is the file name it was started by.
        let (loader, steam) = (folder.join("wine64"), folder.join("steam.exe"));
        std::os::unix::fs::symlink("/bin/sh", &loader).unwrap();
        std::os::unix::fs::symlink("/bin/sh", &steam).unwrap();
        let game = "/games/_retail_/Overwatch.exe";
        // Waits for a line, becomes steam.exe with the game still among its arguments, waits for another.
        let mut child = Command::new(&loader)
            .args(["-c", r#"read a; exec "$1" -c 'read b' "$0""#, game])
            .arg(&steam)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id();
        let name = || std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
        let mut ours = os::Processes::new().unwrap();
        let mut theirs = was::Processes::new().unwrap();
        let found = ours.among([pid].into_iter());
        theirs.all();
        let was = theirs.one(pid);

        let mut input = child.stdin.take().unwrap();
        input.write_all(b"\n").unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while name().trim() != "steam.exe" && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let renamed = name();
        let (followed, followed_was) = (ours.one(pid), theirs.one(pid));
        let (anew, after) = (ours.among([pid].into_iter()), ours.one(pid));
        child.kill().unwrap();
        child.wait().unwrap();
        let gone = ours.one(pid);
        let _ = std::fs::remove_dir_all(&folder);

        assert_eq!(renamed.trim(), "steam.exe");
        assert!(found.is_some_and(|seen| seen.pid == pid), "found as wine64");
        assert_eq!((was, followed, followed_was), (found, found, found));
        // Never found as the loader, it is no game: that is only for the one followed.
        assert_eq!((anew, after, gone), (None, None, None));
    }

    /// A game is found at the first look after it is started, however soon that look comes: on Linux a process has
    /// its new program some microseconds before its arguments, and a look that quick is one that waits.
    #[cfg(unix)]
    #[test]
    fn a_game_just_started_is_found_at_that_look() {
        let _turn = my_turn();
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};
        let mut ours = os::Processes::new().unwrap();
        let mut missed = 0;
        for _ in 0..100 {
            let spawned = Command::new("sleep")
                .arg("30")
                .arg0(r"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe")
                .stdin(Stdio::null())
                .spawn();
            // No `sleep` to run here: nothing to test with.
            let Ok(mut child) = spawned else { return };
            let found = ours.all();
            let alone = ours.one(child.id());
            child.kill().unwrap();
            child.wait().unwrap();
            // Other tests' stand-ins run beside this one: the newest of all is this one or a newer one.
            let this = alone.map(|seen| (seen.started, seen.pid));
            if this.is_none() || found.map(|seen| (seen.started, seen.pid)) < this {
                missed += 1;
            }
        }
        assert_eq!(missed, 0, "of 100");
    }

    /// A command line longer than the buffer is read whole, as sysinfo read it, and the room it took is given back
    /// after the look.
    #[cfg(unix)]
    #[test]
    fn a_long_command_line_is_read_whole_and_not_kept() {
        let _turn = my_turn();
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};
        // As long as Linux lets one argument be (128 KB), and many times the buffer. It names the game over and
        // over, and is not its name.
        let long = "Overwatch.exe ".repeat(9_000);
        let spawned = Command::new("sleep")
            .arg("30")
            .arg0(&long)
            .stdin(Stdio::null())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            // No `sleep` to run here: nothing to test with.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => panic!("the stand-in: {error}"),
        };
        let mut ours = os::Processes::new().unwrap();
        let mut theirs = was::Processes::new().unwrap();
        let before = ours.kept();
        let shown = by_pid(ours.shown()).remove(&child.id());
        let was = by_pid(theirs.shown()).remove(&child.id());
        let grown = ours.kept();
        let game = ours.all();
        let after = ours.kept();
        child.kill().unwrap();
        child.wait().unwrap();

        let (shown, was) = (shown.expect("the stand-in"), was.expect("the stand-in"));
        let command = shown.command.clone().expect("this user's own arguments");
        assert_eq!(command, [long.as_str(), "30"]);
        assert!(shown == was, "told as sysinfo told it");
        assert_eq!(shown.game, None, "a process that only names the game");
        assert!(grown >= long.len(), "{before} {grown}");
        assert!(after < long.len() / 4, "{after}");
        assert_ne!(game.map(|seen| seen.pid), Some(child.id()));
    }
}
