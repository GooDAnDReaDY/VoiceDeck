//! X11 clipboard owner with an atomic in-owner content switch (#524).
//!
//! The old xclip foreground-owner approach checked whether the xclip process
//! was alive and then spawned a new xclip to restore the previous clipboard.
//! A third-party Copy landing between the liveness check and the new owner
//! taking the selection was overwritten. Here VoiceDeck owns CLIPBOARD in a
//! persistent X11 connection and serves it itself. Restoring the previous
//! text only changes the local content after asking the X server whether this
//! exact window still owns the selection; no new selection owner is claimed.
//! If another client copied before that query, the server reports the foreign
//! owner and nothing is changed; if it copies after the query, this owner gets
//! SelectionClear and stops serving, so the foreign selection survives.

#![cfg(target_os = "linux")]

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as XprotoExt, CreateWindowAux, EventMask, PropMode,
    SelectionNotifyEvent, SelectionRequestEvent, Window, WindowClass, SELECTION_NOTIFY_EVENT,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperExt;
use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE};

enum Command {
    QueryOwned { reply: Sender<bool> },
    Replace { text: String, reply: Sender<bool> },
    Stop,
}

struct Atoms {
    clipboard: Atom,
    utf8: Atom,
    string: Atom,
    targets: Atom,
    text_plain_utf8: Atom,
    text_plain: Atom,
}

fn intern(conn: &RustConnection, name: &[u8]) -> Result<Atom, String> {
    let cookie = conn
        .intern_atom(false, name)
        .map_err(|e| format!("intern_atom: {e}"))?;
    cookie
        .reply()
        .map(|reply| reply.atom)
        .map_err(|e| format!("intern_atom reply: {e}"))
}

fn still_owner(conn: &RustConnection, win: Window, clipboard: Atom) -> bool {
    conn.get_selection_owner(clipboard)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .is_some_and(|reply| reply.owner == win)
}

fn answer_request(
    conn: &RustConnection,
    request: &SelectionRequestEvent,
    content: &str,
    atoms: &Atoms,
) {
    let property = if request.property == NONE {
        request.target
    } else {
        request.property
    };
    let mut served = true;
    if request.target == atoms.targets {
        let supported = [
            atoms.targets,
            atoms.utf8,
            atoms.string,
            atoms.text_plain_utf8,
            atoms.text_plain,
        ];
        if conn
            .change_property32(
                PropMode::REPLACE,
                request.requestor,
                property,
                u32::from(AtomEnum::ATOM),
                &supported,
            )
            .is_err()
        {
            served = false;
        }
    } else if request.target == atoms.utf8
        || request.target == atoms.string
        || request.target == atoms.text_plain_utf8
        || request.target == atoms.text_plain
    {
        // STRING is nominally Latin-1; UTF-8 is accepted by all modern
        // toolkits and matches what xclip serves for UTF8_STRING requests.
        if conn
            .change_property8(
                PropMode::REPLACE,
                request.requestor,
                property,
                atoms.utf8,
                content.as_bytes(),
            )
            .is_err()
        {
            served = false;
        }
    } else {
        served = false;
    }
    let notify = SelectionNotifyEvent {
        response_type: SELECTION_NOTIFY_EVENT,
        sequence: 0,
        time: request.time,
        requestor: request.requestor,
        selection: request.selection,
        target: request.target,
        property: if served { property } else { NONE },
    };
    let _ = conn.send_event(false, request.requestor, EventMask::NO_EVENT, notify);
    let _ = conn.flush();
}

fn run_owner(
    initial: String,
    rx: Receiver<Command>,
    ready: Sender<Result<(), String>>,
) -> Result<(), String> {
    let (conn, screen_num) =
        RustConnection::connect(None).map_err(|e| format!("X11 connect: {e}"))?;
    let screen = &conn.setup().roots[screen_num];
    let win = conn.generate_id().map_err(|e| format!("X11 id: {e}"))?;
    conn.create_window(
        COPY_DEPTH_FROM_PARENT,
        win,
        screen.root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_OUTPUT,
        COPY_FROM_PARENT,
        &CreateWindowAux::new().event_mask(EventMask::NO_EVENT),
    )
    .map_err(|e| format!("X11 window: {e}"))?;
    let atoms = Atoms {
        clipboard: intern(&conn, b"CLIPBOARD")?,
        utf8: intern(&conn, b"UTF8_STRING")?,
        string: u32::from(AtomEnum::STRING),
        targets: intern(&conn, b"TARGETS")?,
        text_plain_utf8: intern(&conn, b"text/plain;charset=utf-8")?,
        text_plain: intern(&conn, b"text/plain")?,
    };
    conn.set_selection_owner(win, atoms.clipboard, CURRENT_TIME)
        .map_err(|e| format!("X11 set owner: {e}"))?;
    conn.flush().map_err(|e| format!("X11 flush: {e}"))?;
    if !still_owner(&conn, win, atoms.clipboard) {
        let _ = ready.send(Err("X11 clipboard is owned by another client".into()));
        return Ok(());
    }
    let _ = ready.send(Ok(()));
    let mut content = initial;
    loop {
        while let Ok(command) = rx.try_recv() {
            match command {
                Command::Stop => return Ok(()),
                Command::QueryOwned { reply } => {
                    let owned = still_owner(&conn, win, atoms.clipboard);
                    let _ = reply.send(owned);
                    if !owned {
                        return Ok(());
                    }
                }
                Command::Replace { text, reply } => {
                    // Atomic with respect to selection ownership: changing a
                    // locally served string needs no X request. Ask the server
                    // first; if a foreign Copy happened, report false and stop.
                    let owned = still_owner(&conn, win, atoms.clipboard);
                    if owned {
                        content = text;
                    }
                    let _ = reply.send(owned);
                    if !owned {
                        return Ok(());
                    }
                }
            }
        }
        loop {
            match conn.poll_for_event() {
                Ok(Some(Event::SelectionRequest(request))) => {
                    answer_request(&conn, &request, &content, &atoms);
                }
                Ok(Some(Event::SelectionClear(clear))) if clear.selection == atoms.clipboard => {
                    return Ok(());
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => return Ok(()),
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Handle to an in-process X11 CLIPBOARD owner.
pub(crate) struct X11Owner {
    tx: Option<Sender<Command>>,
    join: Option<JoinHandle<()>>,
}

impl X11Owner {
    pub(crate) fn start(text: &str) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let initial = text.to_string();
        let join = std::thread::Builder::new()
            .name("x11-clipboard".into())
            .spawn(move || {
                if let Err(e) = run_owner(initial, rx, ready_tx.clone()) {
                    let _ = ready_tx.send(Err(e));
                }
            })
            .map_err(|e| format!("x11 clipboard thread: {e}"))?;
        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(Self {
                tx: Some(tx),
                join: Some(join),
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                let _ = join.join();
                Err("X11 clipboard owner timed out".into())
            }
        }
    }

    pub(crate) fn still_owns(&self) -> bool {
        let (reply_tx, reply_rx) = mpsc::channel();
        let sent = self
            .tx
            .as_ref()
            .is_some_and(|tx| tx.send(Command::QueryOwned { reply: reply_tx }).is_ok());
        if !sent {
            return false;
        }
        reply_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap_or(false)
    }

    pub(crate) fn replace_if_owned(&self, text: &str) -> bool {
        let (reply_tx, reply_rx) = mpsc::channel();
        let sent = self.tx.as_ref().is_some_and(|tx| {
            tx.send(Command::Replace {
                text: text.to_string(),
                reply: reply_tx,
            })
            .is_ok()
        });
        if !sent {
            return false;
        }
        reply_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap_or(false)
    }

    /// After a successful restore the thread keeps serving the restored
    /// selection until another client copies over it; the handle is dropped.
    pub(crate) fn detach(&mut self) {
        self.tx.take();
        self.join.take();
    }
}

impl Drop for X11Owner {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Command::Stop);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn have_x11_tools() -> bool {
        std::env::var_os("DISPLAY").is_some()
            && std::env::var_os("PATH").is_some_and(|path| {
                std::env::split_paths(&path).any(|dir| dir.join("xclip").is_file())
            })
    }

    fn read_clipboard() -> String {
        let output = std::process::Command::new("xclip")
            .args(["-selection", "clipboard", "-out"])
            .output()
            .expect("xclip -out");
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    #[test]
    fn restore_switches_content_while_still_owner() {
        if !have_x11_tools() {
            return;
        }
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut owner = X11Owner::start("temporary").expect("owner");
        assert!(owner.still_owns());
        assert_eq!(read_clipboard(), "temporary");
        assert!(owner.replace_if_owned("previous"));
        assert_eq!(read_clipboard(), "previous");
        owner.detach();
    }

    #[test]
    fn restore_never_overwrites_a_foreign_copy() {
        if !have_x11_tools() {
            return;
        }
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let owner = X11Owner::start("temporary").expect("owner");
        assert!(owner.still_owns());
        // Simulate a third-party Copy arriving before the restore step.
        let foreign = X11Owner::start("foreign").expect("foreign owner");
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(read_clipboard(), "foreign");
        assert!(!owner.still_owns());
        assert!(!owner.replace_if_owned("previous"));
        assert_eq!(read_clipboard(), "foreign");
        drop(foreign);
    }
}
