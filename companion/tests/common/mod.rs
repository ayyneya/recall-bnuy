//! Shared by the end-to-end tests: a synthetic Overwatch.log, and the program run on it.
#![allow(dead_code)] // Each test file uses its own part.

#[cfg(unix)]
pub mod discord;

use ow_presence::event::stamp;
use ow_presence::{now_millis, random_id};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

pub const READY: &str = "#=[VC] Auto-Join Enabled Flags 0000 -> 0005";
pub const JOIN: &str = "==[VC] Notified Lobby of Active channel NONE -> TEAM";
pub const LEAVE: &str = "==[VC] Notified Lobby of Active channel TEAM -> NONE";
pub const TEAMMATE: &str = "#=[VC] MemberAdded 603564719 23f9aaaf 0d4cbeb2@4a95b6d2 22f891df false";

/// A folder of the test's own, gone with it. Short: a socket's path has little room on a Mac.
pub struct Folder(pub PathBuf);
impl Folder {
    pub fn new() -> Self {
        let path = std::env::temp_dir().join(format!("owp-{}", &random_id()[..8]));
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
    pub fn log(&self) -> PathBuf {
        self.0.join("Overwatch.log")
    }
    /// Where the program keeps its own files (OW_PRESENCE_HOME).
    pub fn home(&self) -> PathBuf {
        self.0.join("home")
    }
    /// Adds lines written `ago` seconds before now.
    pub fn add(&self, lines: &[(i64, &str)]) {
        let mut text = String::new();
        for (ago, message) in lines {
            let time = stamp(now_millis() - ago * 1000);
            text += &format!(
                "[1752] [ALW] [VoiceChat] [External(0)] [External()] [{time}]: {message}\r\n"
            );
        }
        let mut file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.log())
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A program of the test's, ended with it even when the test fails.
pub struct Running(pub Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Running {
    /// Ctrl-C, and whether it quit cleanly.
    #[cfg(unix)]
    pub fn interrupt(&mut self) -> bool {
        assert_eq!(unsafe { libc::kill(self.0.id() as i32, libc::SIGINT) }, 0);
        self.0.wait().unwrap().success()
    }
}

/// The program with its own files in the test's folder: never the real settings of whoever runs the tests.
pub fn command(folder: &Folder) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ow-presence"));
    command
        .env("OW_PRESENCE_HOME", folder.home())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    command
}

/// The program itself, following the test's log.
pub fn program(folder: &Folder) -> Command {
    let mut command = command(folder);
    command.arg("--log").arg(folder.log());
    command
}
