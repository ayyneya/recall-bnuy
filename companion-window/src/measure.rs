//! `--measure`: how many frames are drawn, and the memory and processor time used, in ten seconds each of standing
//! still, moving, and another window being in use.

use eframe::egui;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::time::{Duration, Instant};

static FRAMES: AtomicU64 = AtomicU64::new(0);
static SCENARIO: AtomicU8 = AtomicU8::new(0);
/// What to do with the focus, once: 1 take it, 2 give it to another window, 3 and 4 say it was got or lost.
static WANTED: AtomicU8 = AtomicU8::new(0);
static FOCUSED: AtomicU8 = AtomicU8::new(0);

const LENGTH: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    None,
    /// Live, endless motion at rest: only the timer.
    Still,
    /// Live as Bunni draws it: Customize's word never stands still.
    Word,
    /// Customize chosen: the word, its line and the outline round the card.
    Moving,
    /// The same, with another window in use.
    Away,
}

pub enum Focus {
    Here,
    Elsewhere,
    Pretend(bool),
}

pub fn count_frame() {
    FRAMES.fetch_add(1, Ordering::Relaxed);
}

pub fn scenario() -> Scenario {
    match SCENARIO.load(Ordering::Relaxed) {
        1 => Scenario::Still,
        2 => Scenario::Word,
        3 => Scenario::Moving,
        4 => Scenario::Away,
        _ => Scenario::None,
    }
}

pub fn focus_wanted() -> Option<Focus> {
    match WANTED.swap(0, Ordering::Relaxed) {
        1 => Some(Focus::Here),
        2 => Some(Focus::Elsewhere),
        3 => Some(Focus::Pretend(true)),
        4 => Some(Focus::Pretend(false)),
        _ => None,
    }
}

pub fn focused(focused: bool) {
    FOCUSED.store(u8::from(focused), Ordering::Relaxed);
}

/// Asks for the focus to change; whether the system did it by itself.
fn change_focus(ctx: &egui::Context, here: bool) -> bool {
    WANTED.store(if here { 1 } else { 2 }, Ordering::Relaxed);
    let changed = || FOCUSED.load(Ordering::Relaxed) == u8::from(here);
    ctx.request_repaint();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(100));
        if changed() {
            return true;
        }
    }
    WANTED.store(if here { 3 } else { 4 }, Ordering::Relaxed);
    ctx.request_repaint();
    std::thread::sleep(Duration::from_millis(300));
    false
}

pub fn start(ctx: egui::Context) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(800));
        let real = change_focus(&ctx, true);
        println!(
            "focus: {}",
            if real {
                "the window's own"
            } else {
                "pretended (the system gave none)"
            }
        );
        println!("memory at start: {}", memory());
        for (number, name) in [
            (1, "in use, nothing moving (motion at rest)"),
            (
                2,
                "in use at Live, as Bunni draws it (the word Customize moves)",
            ),
            (3, "in use at Customize, animating (outline, word, line)"),
            (4, "another window in use"),
        ] {
            SCENARIO.store(number, Ordering::Relaxed);
            let mut how = "";
            if number == 4 && !change_focus(&ctx, false) {
                how = " (pretended)";
            }
            ctx.request_repaint();
            // What the change itself moves has settled.
            std::thread::sleep(Duration::from_secs(2));
            let (frames, spent) = (FRAMES.load(Ordering::Relaxed), processor());
            std::thread::sleep(LENGTH);
            let frames = FRAMES.load(Ordering::Relaxed) - frames;
            let spent = match (spent, processor()) {
                (Some(before), Some(after)) => {
                    format!("{:.2} s of processor", (after - before).as_secs_f64())
                }
                _ => "processor not known".into(),
            };
            println!(
                "{name}{how}: {frames} frames in {} s, {spent}, {}",
                LENGTH.as_secs(),
                memory()
            );
        }
        std::process::exit(0);
    });
}

#[cfg(target_os = "linux")]
fn memory() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.split_whitespace().next()?.parse::<f64>().ok())
            .map_or(0.0, |kb| kb / 1024.0)
    };
    format!(
        "{:.1} MB resident ({:.1} MB of it the program's own data)",
        line("VmRSS:"),
        line("RssAnon:")
    )
}

/// Resident memory, and the footprint Activity Monitor shows.
#[cfg(target_os = "macos")]
fn memory() -> String {
    let mut usage = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: the buffer is of the flavour asked for.
    let usage = unsafe {
        let failed = libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            usage.as_mut_ptr().cast(),
        );
        if failed != 0 {
            return "memory not known".into();
        }
        usage.assume_init()
    };
    let mb = |bytes: u64| bytes as f64 / 1_048_576.0;
    format!(
        "{:.1} MB resident ({:.1} MB footprint, as Activity Monitor counts)",
        mb(usage.ri_resident_size),
        mb(usage.ri_phys_footprint)
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn memory() -> String {
    "memory not known".into()
}

#[cfg(unix)]
fn processor() -> Option<Duration> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: getrusage fills the buffer it's given.
    let usage = unsafe {
        if libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) != 0 {
            return None;
        }
        usage.assume_init()
    };
    let time = |time: libc::timeval| {
        Duration::from_secs(time.tv_sec as u64) + Duration::from_micros(time.tv_usec as u64)
    };
    Some(time(usage.ru_utime) + time(usage.ru_stime))
}

#[cfg(not(unix))]
fn processor() -> Option<Duration> {
    None
}
