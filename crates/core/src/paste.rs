//! Pasting: inserting an Invocation at the cursor of the focused app on the computer.
//!
//! Every paste goes through one [`PasteQueue`], so taps from several phones are pasted one at
//! a time in arrival order and never interleave.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::Duration;
use std::path::PathBuf;

/// Inserts text at the cursor of the focused app on the computer.
///
/// The real implementation is [`SystemPaster`]; tests use [`crate::testing::RecordingPaster`].
pub trait Paster: Send + Sync {
    fn paste(&self, text: &str);

    /// Presses Enter in the focused app. Used by Run and Implement after pasting into a
    /// session's window.
    fn press_enter(&self) {}

    /// Puts `text` on the computer's clipboard and does nothing else: no paste, no Enter.
    fn copy(&self, _text: &str) {}
}

/// The Pad window as seen by the paste flow. The shell implements it so the Pad gets out of
/// the way before a paste, letting focus return to the user's app.
pub trait PadWindow: Send + Sync {
    /// Hides the Pad if it is visible. Returns whether it was visible.
    fn hide_if_visible(&self) -> bool;
}

/// Hook-derived context for the window that owns a session. The phone supplies neither field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowTarget {
    pub process_id: u32,
    pub project_folder: PathBuf,
}

/// Raises one unambiguous window belonging to the hook process or its host.
pub trait SessionWindow: Send + Sync {
    fn raise(&self, target: &WindowTarget) -> bool;
}

pub struct SystemSessionWindow;

impl SessionWindow for SystemSessionWindow {
    fn raise(&self, target: &WindowTarget) -> bool {
        crate::session_window::raise(target)
    }
}

/// Used until the shell registers its window, and in tests.
pub(crate) struct NoPadWindow;

impl PadWindow for NoPadWindow {
    fn hide_if_visible(&self) -> bool {
        false
    }
}

/// How long to wait after hiding the Pad for focus to return to the previous app.
const FOCUS_RETURN_DELAY: Duration = Duration::from_millis(150);

struct Job {
    text: String,
    action: Action,
    done: Sender<bool>,
}

enum Action {
    /// Paste at the cursor of the focused app.
    Paste,
    /// Raise the session's window, paste, then press Enter.
    Run(WindowTarget),
    /// Set the clipboard only.
    Copy,
}

/// One worker thread that performs pastes in arrival order.
pub(crate) struct PasteQueue {
    jobs: Mutex<Sender<Job>>,
}

impl PasteQueue {
    pub fn start(paster: Arc<dyn Paster>, pad: Arc<RwLock<Arc<dyn PadWindow>>>, window: Arc<RwLock<Arc<dyn SessionWindow>>>) -> Self {
        let (jobs, rx): (Sender<Job>, Receiver<Job>) = mpsc::channel();
        thread::Builder::new()
            .name("agent-pad-paste".into())
            .spawn(move || {
                // Ends when the queue (and so the last sender) is dropped.
                for job in rx {
                    // Copies go through the queue too, so a Run's clipboard restore can never
                    // overwrite a Copy that arrived after it.
                    if let Action::Copy = job.action {
                        paster.copy(&job.text);
                        let _ = job.done.send(true);
                        continue;
                    }
                    let pad = pad.read().unwrap().clone();
                    if pad.hide_if_visible() {
                        thread::sleep(FOCUS_RETURN_DELAY);
                    }
                    if let Action::Run(target) = &job.action {
                        if !window.read().unwrap().raise(target) {
                            let _ = job.done.send(false);
                            continue;
                        }
                        thread::sleep(FOCUS_RETURN_DELAY);
                    }
                    paster.paste(&job.text);
                    if let Action::Run(_) = job.action {
                        paster.press_enter();
                    }
                    let _ = job.done.send(true);
                }
            })
            .expect("spawn paste thread");
        Self {
            jobs: Mutex::new(jobs),
        }
    }

    /// Queues `text` for the focused app and blocks until it has been pasted. Never presses
    /// Enter: pressing Enter in an arbitrary app is unsafe (ADR 0002).
    pub fn paste(&self, text: String) {
        let _ = self.send(text, Action::Paste);
    }

    /// Raises the session's window, pastes `text` and presses Enter. Returns false, having
    /// pasted nothing, when the window can't be raised.
    pub fn run_in_window(&self, text: String, target: WindowTarget) -> bool {
        self.send(text, Action::Run(target))
    }

    /// Puts `text` on the clipboard, in order with pastes.
    pub fn copy(&self, text: String) {
        let _ = self.send(text, Action::Copy);
    }

    fn send(&self, text: String, action: Action) -> bool {
        let (done, wait) = mpsc::channel();
        let sent = self.jobs.lock().unwrap().send(Job { text, action, done });
        if sent.is_ok() {
            return wait.recv().unwrap_or(false);
        }
        false
    }
}

/// Pastes through the system clipboard and a simulated Cmd+V (macOS) or Ctrl+V (Windows),
/// then restores the previous clipboard text.
///
/// Only text clipboard contents are restored; an image on the clipboard is lost.
/// On macOS this needs Accessibility permission (ticket 06 guides the user to grant it).
pub struct SystemPaster;

/// Time for the focused app to read the clipboard before it is restored.
const CLIPBOARD_SETTLE: Duration = Duration::from_millis(120);

impl Paster for SystemPaster {
    fn paste(&self, text: &str) {
        if let Err(err) = system_paste(text) {
            eprintln!("agent-pad: paste failed: {err}");
        }
    }

    fn copy(&self, text: &str) {
        let copied = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(text));
        if let Err(err) = copied {
            eprintln!("agent-pad: copy failed: {err}");
        }
    }

    fn press_enter(&self) {
        use enigo::{Direction, Enigo, Key, Keyboard, Settings};
        let pressed = Enigo::new(&Settings::default())
            .map_err(|e| e.to_string())
            .and_then(|mut e| {
                e.key(Key::Return, Direction::Click)
                    .map_err(|e| e.to_string())
            });
        if let Err(err) = pressed {
            eprintln!("agent-pad: Enter failed: {err}");
        }
    }
}

fn system_paste(text: &str) -> Result<(), Box<dyn std::error::Error>> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};

    let mut clipboard = arboard::Clipboard::new()?;
    let previous = clipboard.get_text().ok();
    clipboard.set_text(text)?;

    let modifier = if cfg!(target_os = "macos") {
        Key::Meta
    } else {
        Key::Control
    };
    let mut enigo = Enigo::new(&Settings::default())?;
    enigo.key(modifier, Direction::Press)?;
    let clicked = enigo.key(Key::Unicode('v'), Direction::Click);
    enigo.key(modifier, Direction::Release)?;
    clicked?;

    thread::sleep(CLIPBOARD_SETTLE);
    if let Some(previous) = previous {
        clipboard.set_text(previous)?;
    }
    Ok(())
}
