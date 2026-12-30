//! Pause/resume media playback around microphone recording.
//!
//! Windows uses the Global System Media Transport Controls (GSMTC); Linux
//! follows MPRIS players on the session bus. All work runs on a dedicated
//! thread so starting or stopping a dictation session never blocks on a media
//! player or a D-Bus round trip.

use std::sync::mpsc::{channel, Sender};
use std::time::Duration;

enum MediaCmd {
    Pause,
    Resume,
    Shutdown(Sender<()>),
}

/// Managed Tauri state with an ordered command queue. Commands are processed
/// sequentially, so a very short recording cannot leave the player paused
/// because Resume overtook Pause.
pub struct MediaPause {
    tx: Sender<MediaCmd>,
}

/// Run a platform media call on a detached thread with a deadline: one hung
/// player must not wedge the pause/resume queue (audit 0.1.112, M9).
fn call_bounded<T: Send + 'static>(
    dur: Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    call_bounded_late(dur, f).0
}

/// Like call_bounded, but the result channel stays readable: a platform
/// call that finished after the deadline must not lose its outcome
/// (audit M10), otherwise paused media can never be resumed.
fn call_bounded_late<T: Send + 'static>(
    dur: Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> (Option<T>, std::sync::mpsc::Receiver<T>) {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    let first = rx.recv_timeout(dur).ok();
    (first, rx)
}

/// Merge the outcome of a pause call that finished after its deadline
/// into the remembered session ids.
fn collect_late_pauses(
    paused: &mut Vec<String>,
    late: Option<std::sync::mpsc::Receiver<Vec<String>>>,
) {
    let Some(rx) = late else {
        return;
    };
    if let Ok(more) = rx.recv_timeout(Duration::from_secs(3)) {
        for id in more {
            if !paused.iter().any(|p| p == &id) {
                paused.push(id);
            }
        }
    }
}

impl MediaPause {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            #[cfg(windows)]
            init_com();
            let mut active = false;
            let mut paused: Vec<String> = Vec::new();
            let mut pause_result: Option<std::sync::mpsc::Receiver<Vec<String>>> = None;
            while let Ok(cmd) = rx.recv() {
                match cmd {
                    MediaCmd::Pause if !active => {
                        active = true;
                        let (res, late) = call_bounded_late(Duration::from_secs(3), platform_pause);
                        // Keep the channel only when the call missed the
                        // deadline; a drained channel would stall Resume.
                        pause_result = if res.is_some() { None } else { Some(late) };
                        paused = res.unwrap_or_default();
                        if paused.is_empty() {
                            log::debug!("media pause: no playing media session");
                        } else {
                            log::info!("media pause: paused {} session(s)", paused.len());
                        }
                    }
                    MediaCmd::Pause => {}
                    MediaCmd::Resume if active => {
                        active = false;
                        collect_late_pauses(&mut paused, pause_result.take());
                        let ids = std::mem::take(&mut paused);
                        let _ = call_bounded(Duration::from_secs(3), move || platform_resume(&ids));
                    }
                    MediaCmd::Resume => {}
                    MediaCmd::Shutdown(ack) => {
                        if active {
                            collect_late_pauses(&mut paused, pause_result.take());
                            let ids = std::mem::take(&mut paused);
                            let _ =
                                call_bounded(Duration::from_secs(3), move || platform_resume(&ids));
                        }
                        let _ = ack.send(());
                        break;
                    }
                }
            }
        });
        Self { tx }
    }

    pub fn pause(&self) {
        let _ = self.tx.send(MediaCmd::Pause);
    }

    pub fn resume(&self) {
        let _ = self.tx.send(MediaCmd::Resume);
    }

    /// Resume synchronously before the process exits. Waits for the worker
    /// so a queued Pause cannot outlive the cleanup.
    pub fn shutdown(&self) {
        let (ack, wait) = channel();
        if self.tx.send(MediaCmd::Shutdown(ack)).is_ok() {
            let _ = wait.recv_timeout(Duration::from_secs(2));
        }
    }
}

#[cfg(windows)]
fn init_com() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    // RPC_E_CHANGED_MODE means another apartment is already active; the
    // GSMTC calls below still work in that case.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

#[cfg(windows)]
fn platform_pause() -> Vec<String> {
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };

    let mut paused = Vec::new();
    let manager = match Manager::RequestAsync().and_then(|op| op.join()) {
        Ok(manager) => manager,
        Err(e) => {
            log::debug!("media pause: GSMTC unavailable: {e}");
            return paused;
        }
    };
    let sessions = match manager.GetSessions() {
        Ok(sessions) => sessions,
        Err(e) => {
            log::debug!("media pause: cannot list sessions: {e}");
            return paused;
        }
    };
    let count = sessions.Size().unwrap_or(0);
    for index in 0..count {
        let Ok(session) = sessions.GetAt(index) else {
            continue;
        };
        let playing = session
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus())
            .map(|status| status == Status::Playing)
            .unwrap_or(false);
        if !playing {
            continue;
        }
        let id = session
            .SourceAppUserModelId()
            .map(|id| id.to_string())
            .unwrap_or_default();
        match session.TryPauseAsync().and_then(|op| op.join()) {
            Ok(true) if !id.is_empty() => paused.push(id),
            Ok(true) => {}
            Ok(false) => log::debug!("media pause: player refused pause ({id})"),
            Err(e) => log::warn!("media pause: pause failed ({id}): {e}"),
        }
    }
    paused
}

#[cfg(windows)]
fn platform_resume(ids: &[String]) {
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };

    if ids.is_empty() {
        return;
    }
    let manager = match Manager::RequestAsync().and_then(|op| op.join()) {
        Ok(manager) => manager,
        Err(e) => {
            log::debug!("media resume: GSMTC unavailable: {e}");
            return;
        }
    };
    let sessions = match manager.GetSessions() {
        Ok(sessions) => sessions,
        Err(e) => {
            log::debug!("media resume: cannot list sessions: {e}");
            return;
        }
    };
    let count = sessions.Size().unwrap_or(0);
    for index in 0..count {
        let Ok(session) = sessions.GetAt(index) else {
            continue;
        };
        let id = session
            .SourceAppUserModelId()
            .map(|id| id.to_string())
            .unwrap_or_default();
        if !ids.iter().any(|saved| saved == &id) {
            continue;
        }
        let is_paused = session
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus())
            .map(|status| status == Status::Paused)
            .unwrap_or(false);
        if is_paused {
            if let Err(e) = session.TryPlayAsync().and_then(|op| op.join()) {
                log::warn!("media resume: play failed ({id}): {e}");
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn platform_pause() -> Vec<String> {
    use zbus::fdo::DBusProxy;
    use zbus::{Connection, Proxy};

    zbus::block_on(async {
        let mut paused = Vec::new();
        let conn = match Connection::session().await {
            Ok(conn) => conn,
            Err(e) => {
                log::debug!("media pause: session bus unavailable: {e}");
                return paused;
            }
        };
        let dbus = match DBusProxy::new(&conn).await {
            Ok(dbus) => dbus,
            Err(e) => {
                log::debug!("media pause: DBus proxy failed: {e}");
                return paused;
            }
        };
        let names = match dbus.list_names().await {
            Ok(names) => names,
            Err(e) => {
                log::debug!("media pause: cannot list bus names: {e}");
                return paused;
            }
        };
        for owner in names {
            let name = owner.to_string();
            if !name.starts_with("org.mpris.MediaPlayer2.") {
                continue;
            }
            let proxy = match Proxy::new(
                &conn,
                name.as_str(),
                "/org/mpris/MediaPlayer2",
                "org.mpris.MediaPlayer2.Player",
            )
            .await
            {
                Ok(proxy) => proxy,
                Err(e) => {
                    log::debug!("media pause: proxy for {name} failed: {e}");
                    continue;
                }
            };
            let status: String = match proxy.get_property("PlaybackStatus").await {
                Ok(status) => status,
                Err(e) => {
                    log::debug!("media pause: {name} status failed: {e}");
                    continue;
                }
            };
            if status != "Playing" {
                continue;
            }
            match proxy.call::<_, _, ()>("Pause", &()).await {
                Ok(()) => paused.push(name.clone()),
                Err(e) => log::warn!("media pause: {name} pause failed: {e}"),
            }
        }
        paused
    })
}

#[cfg(target_os = "linux")]
fn platform_resume(ids: &[String]) {
    use zbus::{Connection, Proxy};

    if ids.is_empty() {
        return;
    }
    zbus::block_on(async {
        let conn = match Connection::session().await {
            Ok(conn) => conn,
            Err(e) => {
                log::debug!("media resume: session bus unavailable: {e}");
                return;
            }
        };
        for name in ids {
            let proxy = match Proxy::new(
                &conn,
                name.as_str(),
                "/org/mpris/MediaPlayer2",
                "org.mpris.MediaPlayer2.Player",
            )
            .await
            {
                Ok(proxy) => proxy,
                Err(e) => {
                    log::debug!("media resume: proxy for {name} failed: {e}");
                    continue;
                }
            };
            let status: String = match proxy.get_property("PlaybackStatus").await {
                Ok(status) => status,
                Err(e) => {
                    log::debug!("media resume: {name} status failed: {e}");
                    continue;
                }
            };
            if status != "Paused" {
                continue;
            }
            if let Err(e) = proxy.call::<_, _, ()>("Play", &()).await {
                log::warn!("media resume: {name} play failed: {e}");
            }
        }
    })
}

#[cfg(target_os = "macos")]
fn platform_pause() -> Vec<String> {
    if crate::macos::media_remote_playing() == 1 && crate::macos::media_remote_send(1) {
        vec!["mediaremote".to_string()]
    } else {
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
fn platform_resume(ids: &[String]) {
    if !ids.is_empty() {
        let _ = crate::macos::media_remote_send(0);
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn platform_pause() -> Vec<String> {
    Vec::new()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn platform_resume(_ids: &[String]) {}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::MediaPause;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    static BUS_LOCK: Mutex<()> = Mutex::new(());

    fn wait_state(path: &std::path::Path, expected: &str) -> bool {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if std::fs::read_to_string(path)
                .map(|s| s.trim() == expected)
                .unwrap_or(false)
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    #[ignore = "requires dbus-run-session and dbus-python"]
    fn mpris_worker_pauses_and_resumes() {
        let _bus = BUS_LOCK.lock().unwrap();
        let dir = std::env::temp_dir().join(format!("vd-mpris-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let state = dir.join("state");
        let ready = dir.join("ready");
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mpris_mock.py");
        let mut child = std::process::Command::new("python3")
            .arg(script)
            .arg(&state)
            .arg(&ready)
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("spawn mock MPRIS player");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ready.exists(), "mock MPRIS player did not start");

        let media = MediaPause::new();
        media.pause();
        assert!(
            wait_state(&state, "Paused"),
            "mock player was not paused: {:?}",
            std::fs::read_to_string(&state)
        );
        media.resume();
        assert!(
            wait_state(&state, "Playing"),
            "mock player was not resumed: {:?}",
            std::fs::read_to_string(&state)
        );

        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "requires dbus-run-session and dbus-python"]
    fn mpris_shutdown_resumes_before_exit() {
        let _bus = BUS_LOCK.lock().unwrap();
        let dir = std::env::temp_dir().join(format!("vd-mpris-shutdown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let state = dir.join("state");
        let ready = dir.join("ready");
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mpris_mock.py");
        let mut child = std::process::Command::new("python3")
            .arg(script)
            .arg(&state)
            .arg(&ready)
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("spawn mock MPRIS player");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ready.exists(), "mock MPRIS player did not start");

        let media = MediaPause::new();
        media.pause();
        assert!(
            wait_state(&state, "Paused"),
            "mock player was not paused: {:?}",
            std::fs::read_to_string(&state)
        );
        media.shutdown();
        assert!(
            wait_state(&state, "Playing"),
            "mock player was not resumed on shutdown: {:?}",
            std::fs::read_to_string(&state)
        );

        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
