//! The local connection to Discord: a Unix socket or a Windows named pipe, with reads that never wait.

use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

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

/// Recall looks only in macOS's per-user temporary folder. The others are Linux's, and /tmp for a client that has
/// neither variable; whose socket it is gets checked on connecting.
#[cfg(unix)]
pub fn default_paths() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    if let Some(run) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        let run = PathBuf::from(run);
        folders.push(run.clone());
        if cfg!(target_os = "linux") {
            // Discord from Flatpak and Snap, and Vesktop from Flatpak.
            for inner in [
                "app/com.discordapp.Discord",
                ".flatpak/com.discordapp.Discord/xdg-run",
                "app/dev.vencord.Vesktop",
                ".flatpak/dev.vencord.Vesktop/xdg-run",
                "snap.discord",
            ] {
                folders.push(run.join(inner));
            }
        }
    }
    // $TMPDIR, or without it macOS's per-user folder (/tmp elsewhere).
    folders.push(std::env::temp_dir());
    let tmp = PathBuf::from("/tmp");
    if !folders.contains(&tmp) {
        folders.push(tmp);
    }
    folders
        .iter()
        .flat_map(|folder| (0..10).map(move |n| folder.join(format!("discord-ipc-{n}"))))
        .collect()
}
