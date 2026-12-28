//! Keeps the program up to date from our GitHub releases. The whole program is one file: the new
//! one is downloaded and checked, takes the place of the running one, and starts at the next launch.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

use crate::settings;

pub const REPOSITORY: &str = "https://github.com/SlowQuasar/unawakened-poe-trade";
/// What the item data is made for. The version is only a date, <year>.<month>.<number>.
pub const LEAGUES: &str = "PoE1 3.30 · PoE2 1.0";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Not `latest.yml`: that one belongs to the Electron version.
const MANIFEST: &str = "native.json";
/// The question is one small file, not the limited API of GitHub.
const PAUSE: Duration = Duration::from_secs(10 * 60);
/// So many pauses after a failure, so that a broken download is not repeated all day.
const PAUSES_AFTER_FAILURE: u32 = 6;
const MAX_SIZE: u64 = 100 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Not asked yet.
    Unknown,
    Checking,
    Latest(SystemTime),
    Downloading(String),
    /// In place; runs after a restart.
    Ready(String),
    Failed(String),
}

static STATE: Mutex<State> = Mutex::new(State::Unknown);

#[derive(Debug, Deserialize)]
struct Manifest {
    version: String,
    file: String,
    size: u64,
    sha256: String,
}

pub fn state() -> State {
    STATE.lock().unwrap().clone()
}

fn set(state: State) {
    *STATE.lock().unwrap() = state;
    crate::window::redraw_settings();
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.').map(|part| part.parse().ok());
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

/// The manifest, if it describes something newer that we are able to install.
fn newer(data: &[u8], current: &str) -> Result<Option<Manifest>, String> {
    let manifest: Manifest = serde_json::from_slice(data).map_err(|error| error.to_string())?;
    let (Some(new), Some(old)) = (numbers(&manifest.version), numbers(current)) else {
        return Err(format!("version {}", manifest.version));
    };
    // It becomes part of an address.
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    if !manifest.file.chars().all(plain) || manifest.size > MAX_SIZE {
        return Err("unusable manifest".into());
    }
    Ok((new > old).then_some(manifest))
}

fn sha256(data: &[u8]) -> Option<String> {
    let mut hash = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }.ok().ok()?;
    Some(hash.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn verify(manifest: &Manifest, data: &[u8]) -> Result<(), String> {
    let same = data.len() as u64 == manifest.size
        && sha256(data).is_some_and(|hash| hash.eq_ignore_ascii_case(&manifest.sha256));
    if same { Ok(()) } else { Err("the download is damaged".into()) }
}

fn beside(program: &Path, ending: &str) -> PathBuf {
    program.with_extension(ending)
}

/// Windows lets a running program be renamed, but not overwritten.
fn install(program: &Path, data: &[u8]) -> std::io::Result<()> {
    let (new, old) = (beside(program, "new"), beside(program, "old"));
    std::fs::write(&new, data)?;
    // Left by an update before this one, in the same run.
    let _ = std::fs::remove_file(&old);
    std::fs::rename(program, &old)?;
    std::fs::rename(&new, program).inspect_err(|_| {
        // Without this there would be no program left to start.
        let _ = std::fs::rename(&old, program);
    })
}

fn explain(error: trade::Error) -> String {
    match error {
        trade::Error::Http { status, .. } => format!("GitHub {status}"),
        trade::Error::Network(message) => message,
        other => format!("{other:?}"),
    }
}

fn update() -> Result<(), String> {
    let base = format!("{REPOSITORY}/releases/latest/download");
    let manifest = match trade::download(&format!("{base}/{MANIFEST}"), 64 * 1024) {
        Ok(data) => newer(&data, VERSION)?,
        // No release of this version has been published yet.
        Err(trade::Error::Http { status: 404, .. }) => None,
        Err(error) => return Err(explain(error)),
    };
    let Some(manifest) = manifest else {
        set(State::Latest(SystemTime::now()));
        return Ok(());
    };
    set(State::Downloading(manifest.version.clone()));
    let data = trade::download(&format!("{base}/{}", manifest.file), MAX_SIZE).map_err(explain)?;
    verify(&manifest, &data)?;
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    install(&program, &data).map_err(|error| error.to_string())?;
    set(State::Ready(manifest.version.clone()));
    crate::notice::update_ready(&manifest.version);
    Ok(())
}

/// The version that waits for a restart.
pub fn ready() -> Option<String> {
    match &*STATE.lock().unwrap() {
        State::Ready(version) => Some(version.clone()),
        _ => None,
    }
}

/// Whether to ask again after this pause. `waited` counts the pauses since a failure.
fn due(state: &State, waited: &mut u32) -> bool {
    *waited = if matches!(state, State::Failed(_)) { *waited + 1 } else { PAUSES_AFTER_FAILURE };
    let due = *waited >= PAUSES_AFTER_FAILURE;
    if due {
        *waited = 0;
    }
    due
}

/// Looks for an update now, unless one is on its way or already waits for the restart.
pub fn check() {
    {
        let mut state = STATE.lock().unwrap();
        if matches!(*state, State::Checking | State::Downloading(_) | State::Ready(_)) {
            return;
        }
        *state = State::Checking;
    }
    std::thread::spawn(|| {
        if let Err(error) = update() {
            eprintln!("update failed: {error}");
            set(State::Failed(error));
        }
    });
}

/// Whether this is the first start of a new version.
pub static UPDATED: AtomicBool = AtomicBool::new(false);

/// Called once when the program starts.
pub fn start() {
    if let Ok(program) = std::env::current_exe() {
        UPDATED.store(beside(&program, "old").exists(), Ordering::Release);
        let _ = std::fs::remove_file(beside(&program, "old"));
        let _ = std::fs::remove_file(beside(&program, "new"));
    }
    std::thread::spawn(|| {
        let mut waited = 0;
        loop {
            if due(&state(), &mut waited) && settings::with(|settings| settings.auto_update) {
                check();
            }
            std::thread::sleep(PAUSE);
        }
    });
}

/// Starts the program that is in place now and ends this one.
pub fn restart() {
    let started = std::env::current_exe().and_then(|program| std::process::Command::new(program).spawn());
    match started {
        Ok(_) => crate::platform::quit(),
        Err(error) => eprintln!("cannot restart: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_every_pause_but_less_often_after_a_failure() {
        let mut waited = 0;
        let latest = State::Latest(SystemTime::now());
        assert!(due(&State::Unknown, &mut waited) && due(&latest, &mut waited) && due(&latest, &mut waited));
        let failed = State::Failed(String::new());
        let asked: Vec<bool> = (0..12).map(|_| due(&failed, &mut waited)).collect();
        assert_eq!(asked.iter().filter(|due| **due).count(), 2);
        assert!(!asked[0] && asked[5] && asked[11]);
        assert!(due(&latest, &mut waited));
    }

    fn manifest(version: &str, file: &str) -> Vec<u8> {
        format!(r#"{{"version":"{version}","file":"{file}","size":3,"sha256":"BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"}}"#).into()
    }

    #[test]
    fn only_newer_versions_count() {
        for (version, expected) in [("0.10.0", true), ("1.0.0", true), ("0.9.1", true), ("0.9.0", false), ("0.8.9", false)] {
            assert_eq!(newer(&manifest(version, "a.exe"), "0.9.0").unwrap().is_some(), expected, "{version}");
        }
        for (version, file) in [("1.0", "a.exe"), ("1.0.0.0", "a.exe"), ("v1.0.0", "a.exe"), ("1.0.0", "../a.exe"), ("1.0.0", "a?b")] {
            assert!(newer(&manifest(version, file), "0.9.0").is_err(), "{version} {file}");
        }
        // From the league numbers to dates, and over the end of a year.
        for (old, new) in [("3.30.14", "2026.12.1"), ("2026.12.1", "2026.12.2"), ("2026.12.10", "2027.1.1")] {
            assert!(newer(&manifest(new, "a.exe"), old).unwrap().is_some(), "{old} {new}");
            assert!(newer(&manifest(old, "a.exe"), new).unwrap().is_none(), "{new} {old}");
        }
        assert!(newer(b"<html>", "0.9.0").is_err());
    }

    #[test]
    fn damaged_downloads_are_refused() {
        let manifest = newer(&manifest("1.0.0", "a.exe"), "0.9.0").unwrap().unwrap();
        assert!(verify(&manifest, b"abc").is_ok());
        assert!(verify(&manifest, b"abd").is_err());
        assert!(verify(&manifest, b"abcd").is_err());
    }

    #[test]
    fn replaces_a_running_program() {
        let folder = std::env::temp_dir().join(format!("unawakened-update-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("app.exe");
        std::fs::copy(format!("{}\\System32\\ping.exe", std::env::var("SystemRoot").unwrap()), &program).unwrap();
        let mut running = std::process::Command::new(&program)
            .args(["-n", "20", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        assert!(std::fs::write(&program, b"x").is_err(), "a running program cannot be overwritten");
        install(&program, b"new program").unwrap();
        assert_eq!(std::fs::read(&program).unwrap(), b"new program");
        assert!(beside(&program, "old").exists() && !beside(&program, "new").exists());
        running.kill().unwrap();
        running.wait().unwrap();
        // The next update replaces the leftovers of this one.
        install(&program, b"newer program").unwrap();
        assert_eq!(std::fs::read(&program).unwrap(), b"newer program");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    #[ignore = "asks GitHub whether a release exists"]
    fn live() {
        let latest = format!("{REPOSITORY}/releases/latest/download");
        // Follows the redirects of GitHub to the file.
        let electron = trade::download(&format!("{latest}/latest.yml"), 64 * 1024).unwrap();
        assert!(electron.starts_with(b"version:"));
        assert!(trade::download(&format!("{latest}/latest.yml"), 10).is_err(), "too large");
        println!("{:?}", trade::download(&format!("{latest}/{MANIFEST}"), 64 * 1024).map(|data| data.len()));
    }
}
