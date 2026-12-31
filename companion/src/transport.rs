//! The local connection to Discord: a Unix socket or a Windows named pipe, with reads that never wait, and the way
//! its thread sleeps until there is something for it.

use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Whether the connection has to be looked at now and then for what Discord sent, because nothing tells its thread
/// (Windows). Elsewhere the thread sleeps until bytes come.
pub const LOOKED_AT: bool = cfg!(windows);

/// Wakes the connection's thread from another one.
#[cfg(unix)]
pub struct Waker(std::os::unix::net::UnixStream);
/// The connection's thread's own end.
#[cfg(unix)]
pub struct Sleeper(std::os::unix::net::UnixStream);

#[cfg(unix)]
pub fn sleeper() -> io::Result<(Waker, Sleeper)> {
    let (wake, woken) = std::os::unix::net::UnixStream::pair()?;
    wake.set_nonblocking(true)?;
    woken.set_nonblocking(true)?;
    Ok((Waker(wake), Sleeper(woken)))
}

#[cfg(unix)]
impl Waker {
    /// One that can't be written is full of wakes already.
    pub fn wake(&self) {
        let _ = (&self.0).write(&[1]);
    }
}

#[cfg(unix)]
impl Sleeper {
    /// Sleeps until woken, until Discord sent something or hung up, or until the time is up (none: for as long as it
    /// takes). False when every waker is gone.
    pub fn sleep(&mut self, conn: Option<&Conn>, at_most: Option<Duration>) -> bool {
        use std::os::fd::AsRawFd;
        let watch = |fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // A negative descriptor is one poll skips.
        let mut watched = [
            watch(self.0.as_raw_fd()),
            watch(conn.map_or(-1, |conn| conn.0.as_raw_fd())),
        ];
        // Rounded up, so a wait's last fraction isn't spent asking again and again.
        let wait = at_most.map_or(-1, |time| {
            time.as_micros().div_ceil(1000).min(i32::MAX as u128) as libc::c_int
        });
        let found = unsafe { libc::poll(watched.as_mut_ptr(), 2, wait) };
        if found < 0 && io::Error::last_os_error().kind() != ErrorKind::Interrupted {
            // Never seen; a short sleep keeps the thread from spinning should it happen.
            std::thread::sleep(Duration::from_millis(500).min(at_most.unwrap_or(Duration::MAX)));
        }
        let mut wakes = [0u8; 64];
        loop {
            match self.0.read(&mut wakes) {
                Ok(0) => return false,
                Ok(count) if count == wakes.len() => {}
                Ok(_) => return true,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => return true,
            }
        }
    }
}

/// Untested on a real Windows: a pipe opened for plain use can't be waited on together with anything else, so only
/// a wake or the time ends the sleep.
#[cfg(windows)]
pub struct Waker(std::sync::mpsc::Sender<()>);
#[cfg(windows)]
pub struct Sleeper(std::sync::mpsc::Receiver<()>);

#[cfg(windows)]
pub fn sleeper() -> io::Result<(Waker, Sleeper)> {
    let (wake, woken) = std::sync::mpsc::channel();
    Ok((Waker(wake), Sleeper(woken)))
}

#[cfg(windows)]
impl Waker {
    pub fn wake(&self) {
        let _ = self.0.send(());
    }
}

#[cfg(windows)]
impl Sleeper {
    pub fn sleep(&mut self, _conn: Option<&Conn>, at_most: Option<Duration>) -> bool {
        use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
        let gone = match at_most {
            Some(time) => self.0.recv_timeout(time) == Err(RecvTimeoutError::Disconnected),
            None => self.0.recv().is_err(),
        };
        if gone {
            return false;
        }
        loop {
            match self.0.try_recv() {
                Ok(()) => {}
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
    }
}

#[cfg(unix)]
pub struct Conn(std::os::unix::net::UnixStream);

#[cfg(unix)]
impl Conn {
    pub fn open(path: &Path) -> io::Result<Self> {
        let stream = std::os::unix::net::UnixStream::connect(path)?;
        // Only a program of this user's own is Discord for this purpose: anyone can put a socket in /tmp.
        if peer_user(&stream)? != unsafe { libc::getuid() } {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                "another user's socket",
            ));
        }
        stream.set_nonblocking(true)?;
        Ok(Self(stream))
    }

    /// None when nothing has come; 0 when Discord closed.
    pub fn read_ready(&mut self, buffer: &mut [u8]) -> io::Result<Option<usize>> {
        match self.0.read(buffer) {
            Ok(count) => Ok(Some(count)),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// Discord reading slowly fills the socket: room is waited for (two seconds at most), not taken as a drop.
    pub fn send(&mut self, mut data: &[u8]) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        while !data.is_empty() {
            match self.0.write(data) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(count) => data = &data[count..],
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    let mut room = libc::pollfd {
                        fd: self.0.as_raw_fd(),
                        events: libc::POLLOUT,
                        revents: 0,
                    };
                    if unsafe { libc::poll(&mut room, 1, 2000) } <= 0 {
                        return Err(ErrorKind::TimedOut.into());
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn peer_user(stream: &std::os::unix::net::UnixStream) -> io::Result<libc::uid_t> {
    use std::os::fd::AsRawFd;
    let mut peer = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut size = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut peer as *mut libc::ucred).cast(),
            &mut size,
        )
    };
    if result == 0 {
        Ok(peer.uid)
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn peer_user(stream: &std::os::unix::net::UnixStream) -> io::Result<libc::uid_t> {
    use std::os::fd::AsRawFd;
    let (mut user, mut group) = (0, 0);
    if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut user, &mut group) } == 0 {
        Ok(user)
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Untested on a real Windows. The pipe is opened for plain (blocking) use, where a waiting read would hold up a write
/// from any thread, so a read is made only for bytes already there.
#[cfg(windows)]
pub struct Conn(std::fs::File);

#[cfg(windows)]
impl Conn {
    pub fn open(path: &Path) -> io::Result<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        /// The pipe's owner may learn who is calling, not act as them.
        const SECURITY_IDENTIFICATION: u32 = 1 << 16;
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(path)
            .map(Self)
    }

    pub fn read_ready(&mut self, buffer: &mut [u8]) -> io::Result<Option<usize>> {
        use std::os::windows::io::AsRawHandle;
        use std::ptr::null_mut;
        let mut waiting = 0u32;
        let looked = unsafe {
            windows_sys::Win32::System::Pipes::PeekNamedPipe(
                self.0.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                &mut waiting,
                null_mut(),
            )
        };
        if looked == 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == ErrorKind::BrokenPipe {
                Ok(Some(0))
            } else {
                Err(error)
            };
        }
        if waiting == 0 {
            return Ok(None);
        }
        self.0.read(buffer).map(Some)
    }

    pub fn send(&mut self, data: &[u8]) -> io::Result<()> {
        self.0.write_all(data)
    }
}

/// Where Discord may listen, in the order tried.
#[cfg(windows)]
pub fn default_paths() -> Vec<PathBuf> {
    (0..10)
        .map(|n| PathBuf::from(format!(r"\\.\pipe\discord-ipc-{n}")))
        .collect()
}

/// On a Mac, this user's own temporary folder, which no other account can write to (not /tmp), as Recall has it.
/// Swift: NSTemporaryDirectory alone. Recall and Discord are started by macOS and so share it; this program is
/// started in a terminal, which may have a TMPDIR of its own. That one is tried first, then the system's.
#[cfg(target_os = "macos")]
pub fn default_paths() -> Vec<PathBuf> {
    sockets(&mac_folders(std::env::temp_dir(), system_temporary()))
}

/// The folders Discord may listen in on a Mac: this program's temporary folder, and the system's one for this user
/// when that is another.
#[cfg(all(unix, any(test, target_os = "macos")))]
fn mac_folders(temporary: PathBuf, system: Option<PathBuf>) -> Vec<PathBuf> {
    let mut folders = vec![temporary];
    if let Some(system) = system {
        if !folders.contains(&system) {
            folders.push(system);
        }
    }
    folders
}

/// The temporary folder macOS keeps for this user (/var/folders/…/T/), whatever TMPDIR says.
#[cfg(target_os = "macos")]
fn system_temporary() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut name = vec![0u8; libc::PATH_MAX as usize];
    let length = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            name.as_mut_ptr().cast(),
            name.len(),
        )
    };
    // The length counts the closing zero. None, or more than fits: no folder.
    if length < 2 || length > name.len() {
        return None;
    }
    name.truncate(length - 1);
    Some(PathBuf::from(std::ffi::OsString::from_vec(name)))
}

/// Swift: Recall runs on macOS only. Elsewhere Discord listens in the session's folder, or without one in the
/// temporary folder, which may be /tmp; whose socket it is gets checked on connecting.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn default_paths() -> Vec<PathBuf> {
    let usual = PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() }));
    let run = session(std::env::var_os("XDG_RUNTIME_DIR"), usual);
    sockets(&folders(run, std::env::temp_dir()))
}

/// The session's folder: the one XDG_RUNTIME_DIR names, or with no name (under su or cron, in a bare shell) the
/// usual one for this user, /run/user/<uid>, when it is there.
#[cfg(all(unix, any(test, not(target_os = "macos"))))]
fn session(named: Option<std::ffi::OsString>, usual: PathBuf) -> Option<PathBuf> {
    match named.filter(|named| !named.is_empty()) {
        Some(named) => Some(PathBuf::from(named)),
        None => usual.is_dir().then_some(usual),
    }
}

/// The folders Discord may listen in off macOS, given the session's folder and the temporary one.
#[cfg(all(unix, any(test, not(target_os = "macos"))))]
fn folders(run: Option<PathBuf>, temporary: PathBuf) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    if let Some(run) = run {
        // Discord from Flatpak and Snap, and Vesktop from Flatpak.
        let inside = [
            "app/com.discordapp.Discord",
            ".flatpak/com.discordapp.Discord/xdg-run",
            "app/dev.vencord.Vesktop",
            ".flatpak/dev.vencord.Vesktop/xdg-run",
            "snap.discord",
        ];
        folders.extend(inside.iter().map(|inner| run.join(inner)));
        folders.insert(0, run);
    }
    for folder in [temporary, PathBuf::from("/tmp")] {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

/// discord-ipc-0 to -9 in each folder, in the order tried.
#[cfg(unix)]
fn sockets(folders: &[PathBuf]) -> Vec<PathBuf> {
    folders
        .iter()
        .flat_map(|folder| (0..10).map(move |n| folder.join(format!("discord-ipc-{n}"))))
        .collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Swift: DiscordPresenceTests.socketPlaces. With a TMPDIR of the test's own, the system's folder comes after.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_looks_in_its_own_temporary_folders_only() {
        let paths = default_paths();
        let system = system_temporary().expect("the system's temporary folder");
        assert!(system.is_dir() && !system.starts_with("/tmp"));
        let folders = mac_folders(std::env::temp_dir(), Some(system.clone()));
        assert_eq!(paths.len(), folders.len() * 10);
        for (n, path) in paths.iter().enumerate() {
            let folder = if n < 10 {
                std::env::temp_dir()
            } else {
                system.clone()
            };
            assert!(path.starts_with(folder));
            assert!(!path.starts_with("/tmp"));
            assert!(path.ends_with(format!("discord-ipc-{}", n % 10)));
        }
    }

    #[test]
    fn where_discord_listens_on_a_mac() {
        let own = PathBuf::from("/var/folders/ab/cd/T/");
        // As macOS starts a program: TMPDIR is the system's folder, with or without its last stroke.
        for system in ["/var/folders/ab/cd/T/", "/var/folders/ab/cd/T"] {
            let folders = mac_folders(own.clone(), Some(system.into()));
            assert_eq!(folders, [own.as_path()]);
        }
        // A terminal with a TMPDIR of its own: Discord still listens in the system's.
        let both = mac_folders("/Users/me/tmp".into(), Some(own.clone()));
        assert_eq!(both, [Path::new("/Users/me/tmp"), own.as_path()]);
        let paths = sockets(&both);
        assert_eq!(paths.len(), 20);
        assert_eq!(paths[0], PathBuf::from("/Users/me/tmp/discord-ipc-0"));
        assert_eq!(paths[10], own.join("discord-ipc-0"));
        // The system tells none: the program's own alone.
        assert_eq!(mac_folders(own.clone(), None), [own.as_path()]);
    }

    #[test]
    fn the_sessions_folder_named_or_the_usual_one() {
        let there = crate::paths::TempFolder::new("session");
        let usual = there.path("run-user-1000");
        std::fs::create_dir_all(&usual).unwrap();
        let named = |name: &str| Some(std::ffi::OsString::from(name));
        assert_eq!(
            session(named("/run/user/77"), usual.clone()),
            Some("/run/user/77".into())
        );
        // No XDG_RUNTIME_DIR, or an empty one: where the system keeps this user's, when it is there.
        assert_eq!(session(None, usual.clone()), Some(usual.clone()));
        assert_eq!(session(named(""), usual.clone()), Some(usual.clone()));
        assert_eq!(session(None, there.path("none")), None);
        std::fs::write(there.path("a-file"), "").unwrap();
        assert_eq!(session(None, there.path("a-file")), None);
        // It comes first, with what is inside it; then the temporary folders.
        let all = folders(session(None, usual.clone()), "/tmp".into());
        assert_eq!((all.len(), &all[0], &all[6]), (7, &usual, &"/tmp".into()));
    }

    #[test]
    fn where_discord_listens_elsewhere() {
        let names = |folders: Vec<PathBuf>| -> Vec<String> {
            folders
                .iter()
                .map(|folder| folder.to_string_lossy().into_owned())
                .collect()
        };
        let both = folders(Some("/run/user/1000".into()), "/tmp".into());
        assert_eq!(both.len(), 7);
        assert_eq!(both[0], PathBuf::from("/run/user/1000"));
        assert_eq!(both[6], PathBuf::from("/tmp"));
        assert!(names(both)[1..6]
            .iter()
            .all(|folder| folder.starts_with("/run/user/1000/")));
        assert_eq!(
            names(folders(None, "/var/tmp/mine".into())),
            ["/var/tmp/mine", "/tmp"]
        );
        let paths = sockets(&folders(None, "/tmp".into()));
        assert_eq!(paths.len(), 10);
        for (n, path) in paths.iter().enumerate() {
            assert_eq!(path, &PathBuf::from(format!("/tmp/discord-ipc-{n}")));
        }
    }

    #[test]
    fn a_sleeper_wakes_when_told_and_when_its_time_is_up() {
        use std::time::Instant;
        let (waker, mut sleeper) = sleeper().unwrap();
        let start = Instant::now();
        assert!(sleeper.sleep(None, Some(Duration::from_millis(30))));
        assert!(start.elapsed() >= Duration::from_millis(30));
        // Many wakes are one, and none is left for the next sleep.
        for _ in 0..200 {
            waker.wake();
        }
        let start = Instant::now();
        assert!(sleeper.sleep(None, None));
        assert!(start.elapsed() < Duration::from_secs(5));
        let start = Instant::now();
        assert!(sleeper.sleep(None, Some(Duration::from_millis(30))));
        assert!(start.elapsed() >= Duration::from_millis(30));
        // From another thread, and with nobody left to wake it.
        let teller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            waker.wake();
            std::thread::sleep(Duration::from_millis(50));
        });
        assert!(sleeper.sleep(None, Some(Duration::from_secs(10))));
        assert!(!sleeper.sleep(None, Some(Duration::from_secs(10))));
        teller.join().unwrap();
    }
}
