//! The long run keeps out of the game's way: everything it does is done at a low priority, so that it never takes a
//! processor core the game wants. It has little to do and nothing that can't wait a moment.
//!
//! Swift: qos .utility. Recall does all of this work on queues made with `qos: .utility` (DiscordPresence.swift, the
//! connection's queue and the presence's; CareerProfile.swift). What that comes to on each system:
//! - macOS: every thread the program starts, the main one too, is of the utility class, each by its own asking
//!   (`thread`): a thread doesn't take the class of the one that started it.
//! - Windows: the whole process is below normal priority and marked as one that may be run sparingly (EcoQoS). Not
//!   the background mode, which would also starve its reading of the log and its talk with Discord. Only ever
//!   lowered: a process started lower still (`start /low`) stays there.
//! - Linux and the other Unix systems: a niceness of 10, asked for before any thread is started, so every thread
//!   has it. Only ever made nicer: a niceness the person gave (`nice -n 15`) stays.
//!
//! Nothing here can fail the program: a system that refuses is left as it is, silently. The commands that answer
//! and end (`status`, `level` and the rest) don't ask for any of this.

use std::sync::atomic::{AtomicBool, Ordering};

/// Whether this is the long run: set by `program`, and what makes `thread` do anything.
static QUIET: AtomicBool = AtomicBool::new(false);

/// Makes the program a quiet one, from here on. Called once by the long run, first of all, on the main thread:
/// before any other thread is started.
pub fn program() {
    begin(&QUIET);
}

/// Makes the calling thread a quiet one, when the program is (`program`). Called first by every thread the program
/// starts.
pub fn thread() {
    join(&QUIET);
}

/// The program is about to be ended by the system and has seconds to take the card down and keep the run: on Windows
/// a process below normal waits for as long as others keep every core busy, so there it gets its priority back.
#[cfg(windows)]
pub fn hurry() {
    os::hurry();
}

fn begin(quiet: &AtomicBool) {
    quiet.store(true, Ordering::Relaxed);
    os::program();
    os::thread();
}

fn join(quiet: &AtomicBool) -> bool {
    let quiet = quiet.load(Ordering::Relaxed);
    if quiet {
        os::thread();
    }
    quiet
}

/// The niceness the long run has, unless it was started with more.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
const NICE: i32 = 10;

/// The niceness to ask for, given the one there is: none when it is as nice already, or nicer. And none at -1,
/// which is also how the system answers when it can't say: left alone, not guessed at.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn nicer(now: i32) -> Option<i32> {
    (now < NICE && now != -1).then_some(NICE)
}

#[cfg(target_os = "macos")]
mod os {
    /// The class is each thread's own on a Mac: nothing to ask for the program as a whole.
    pub fn program() {}

    pub fn thread() {
        // SAFETY: the call takes two numbers and changes the class of the calling thread alone. What it answers
        // (it refuses a thread whose priority was set by hand) is not needed.
        unsafe {
            libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod os {
    /// On Linux a niceness is the calling thread's, and a thread starts with that of the thread that started it:
    /// asked for on the main thread before any other is started, it is the whole program's. On the other Unix
    /// systems it is the process's.
    pub fn program() {
        // SAFETY: both calls take numbers and answer with a number; 0 is "the one that asks".
        unsafe {
            let now = libc::getpriority(libc::PRIO_PROCESS, 0);
            if let Some(nicer) = super::nicer(now) {
                libc::setpriority(libc::PRIO_PROCESS, 0, nicer);
            }
        }
    }

    /// A thread has its niceness from the one that started it.
    pub fn thread() {}
}

#[cfg(windows)]
mod os {
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetPriorityClass, ProcessPowerThrottling, SetPriorityClass,
        SetProcessInformation, ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS,
        HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
        REALTIME_PRIORITY_CLASS,
    };

    /// Whether a priority class is above the one the long run has. Not the idle class, not below normal itself,
    /// and not the 0 that says the class can't be told.
    pub fn above(class: u32) -> bool {
        matches!(
            class,
            NORMAL_PRIORITY_CLASS
                | ABOVE_NORMAL_PRIORITY_CLASS
                | HIGH_PRIORITY_CLASS
                | REALTIME_PRIORITY_CLASS
        )
    }

    /// The class the process had, when `program` lowered it; 0 when it didn't.
    static LOWERED_FROM: AtomicU32 = AtomicU32::new(0);

    /// Both are the whole process's, for every thread it has and will have.
    pub fn program() {
        // Windows is told that the speed this process runs at is for it to hold down (EcoQoS).
        sparing(PROCESS_POWER_THROTTLING_EXECUTION_SPEED);
        // SAFETY: GetCurrentProcess answers with a handle that is always good and never to be closed; the others
        // take it and numbers.
        unsafe {
            let this = GetCurrentProcess();
            let class = GetPriorityClass(this);
            if above(class) && SetPriorityClass(this, BELOW_NORMAL_PRIORITY_CLASS) != 0 {
                LOWERED_FROM.store(class, Ordering::Relaxed);
            }
        }
    }

    /// What `program` took is given back; a class it left alone stays.
    pub fn hurry() {
        sparing(0);
        let class = LOWERED_FROM.swap(0, Ordering::Relaxed);
        if class != 0 {
            // SAFETY: as in `program`.
            unsafe {
                SetPriorityClass(GetCurrentProcess(), class);
            }
        }
    }

    /// Whether Windows is to hold the process's speed down: the setting's bit, or 0.
    fn sparing(state: u32) {
        let sparing = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: state,
        };
        // SAFETY: the call reads `sparing`, a local that outlives it, for exactly the size given; the handle is
        // always good. A Windows too old to know the setting refuses it, and what it answers is not needed.
        unsafe {
            SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                std::ptr::from_ref(&sparing).cast(),
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            );
        }
    }

    pub fn thread() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ever_nicer() {
        for now in -20..=19 {
            match nicer(now) {
                Some(asked) => assert!(asked == NICE && asked > now, "{now}"),
                None => assert!(now >= NICE || now == -1, "{now}"),
            }
        }
        assert_eq!(nicer(0), Some(10));
        assert_eq!(nicer(-20), Some(10));
        assert_eq!(nicer(9), Some(10));
        // As nice already, nicer, and the system's "can't say".
        assert_eq!(
            (nicer(10), nicer(15), nicer(19), nicer(-1)),
            (None, None, None, None)
        );
    }

    /// On Windows what is asked for is the whole process's, which the tests share: one at a time.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The commands that answer and end never call `program`: a thread of theirs is left as it is.
    #[test]
    fn nothing_is_asked_for_until_the_long_run_says_so() {
        let _alone = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(|held| held.into_inner());
        let quiet = AtomicBool::new(false);
        // A thread of the test's own: what it becomes is gone with it.
        let (before, joined, after) = std::thread::spawn(move || {
            let before = seen::priority();
            let joined = join(&quiet);
            (before, joined, seen::priority())
        })
        .join()
        .unwrap();
        assert!(!joined);
        assert_eq!(before, after);
        assert!(
            !QUIET.load(Ordering::Relaxed),
            "no test makes the tests quiet"
        );
    }

    /// The long run: quiet from the main thread on, in every thread started after.
    #[test]
    fn the_long_run_is_quiet_in_every_thread() {
        let _alone = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(|held| held.into_inner());
        let quiet = std::sync::Arc::new(AtomicBool::new(false));
        let flag = quiet.clone();
        // A thread of the test's own stands in for the main one.
        let (before, main, joined, started) = std::thread::spawn(move || {
            let before = seen::priority();
            begin(&flag);
            let main = seen::priority();
            // Twice is once.
            begin(&flag);
            assert_eq!(seen::priority(), main);
            let (joined, started) = std::thread::spawn(move || (join(&flag), seen::priority()))
                .join()
                .unwrap();
            seen::undo(before);
            (before, main, joined, started)
        })
        .join()
        .unwrap();
        assert!(quiet.load(Ordering::Relaxed) && joined);
        seen::check(before, main);
        seen::check(before, started);
    }

    /// What the system says a thread's priority is, where a test can ask.
    #[cfg(target_os = "linux")]
    mod seen {
        /// The calling thread's niceness, from its own `stat`: the 19th field, the 17th after the name.
        pub fn priority() -> Option<i64> {
            let stat = std::fs::read_to_string("/proc/thread-self/stat").ok()?;
            let rest = &stat[stat.rfind(')')? + 1..];
            rest.split_ascii_whitespace().nth(16)?.parse().ok()
        }

        pub fn check(before: Option<i64>, now: Option<i64>) {
            let (Some(before), Some(now)) = (before, now) else {
                panic!("a thread's own stat tells its niceness");
            };
            // Nicer than it was, or as nice as it was already. (A system that refuses leaves it as it was.)
            assert_eq!(now, before.max(i64::from(super::NICE)), "from {before}");
        }

        /// The niceness goes with the thread.
        pub fn undo(_before: Option<i64>) {}
    }

    #[cfg(target_os = "macos")]
    mod seen {
        /// The calling thread's class.
        pub fn priority() -> Option<i64> {
            let (mut class, mut relative) = (0u32, 0);
            // SAFETY: the call writes two numbers into the two locals given, which outlive it; the class is one
            // of the system's numbers for it, taken as a plain number. It asks about the calling thread.
            let asked = unsafe {
                libc::pthread_get_qos_class_np(
                    libc::pthread_self(),
                    std::ptr::from_mut(&mut class).cast(),
                    &mut relative,
                )
            };
            (asked == 0).then_some(i64::from(class))
        }

        pub fn check(_before: Option<i64>, now: Option<i64>) {
            assert_eq!(now, Some(libc::qos_class_t::QOS_CLASS_UTILITY as i64));
        }

        /// The class goes with the thread.
        pub fn undo(_before: Option<i64>) {}
    }

    #[cfg(windows)]
    mod seen {
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, GetPriorityClass, ProcessPowerThrottling, SetPriorityClass,
            SetProcessInformation, BELOW_NORMAL_PRIORITY_CLASS,
            PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_STATE,
        };

        /// The process's priority class.
        pub fn priority() -> Option<i64> {
            // SAFETY: the handle is the always good one for this process; the call answers with a number.
            let class = unsafe { GetPriorityClass(GetCurrentProcess()) };
            (class != 0).then_some(i64::from(class))
        }

        /// Below normal, or what it was when that was lower still.
        pub fn check(before: Option<i64>, now: Option<i64>) {
            let before = before.and_then(|class| u32::try_from(class).ok());
            let before = before.expect("Windows tells the class");
            if crate::quiet::os::above(before) {
                assert_eq!(now, Some(i64::from(BELOW_NORMAL_PRIORITY_CLASS)));
            } else {
                assert_eq!(now, Some(i64::from(before)));
            }
        }

        /// The tests are one process: given back what it had, and its speed left to Windows again.
        pub fn undo(before: Option<i64>) {
            crate::quiet::hurry();
            assert_eq!(priority(), before, "hurried: as it was");
            let unsparing = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: 0,
                StateMask: 0,
            };
            // SAFETY: as in `os::program`: a handle that is always good, a local read for its own size, numbers.
            unsafe {
                let this = GetCurrentProcess();
                SetProcessInformation(
                    this,
                    ProcessPowerThrottling,
                    std::ptr::from_ref(&unsparing).cast(),
                    std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
                );
                if let Some(before) = before.and_then(|class| u32::try_from(class).ok()) {
                    SetPriorityClass(this, before);
                }
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    mod seen {
        pub fn priority() -> Option<i64> {
            None
        }
        pub fn check(_before: Option<i64>, _now: Option<i64>) {}
        pub fn undo(_before: Option<i64>) {}
    }
}
