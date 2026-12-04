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
    fn press_enter(&self) -> bool { true }

    /// Reports whether the paste succeeded so Run can decide whether to press Enter.
    fn paste_for_run(&self, text: &str) -> bool {
        self.paste(text);
        true
    }

    /// Puts `text` on the computer's clipboard and does nothing else: no paste, no Enter.
    fn copy(&self, _text: &str) -> bool { false }
}

/// The Console window as seen by the paste flow. The shell implements it so the Console gets out of
/// the way before a paste, letting focus return to the user's app.
pub trait ConsoleWindow: Send + Sync {
    /// Hides the Console if it is visible. Returns whether it was visible.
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
pub(crate) struct NoConsoleWindow;

impl ConsoleWindow for NoConsoleWindow {
    fn hide_if_visible(&self) -> bool {
        false
    }
}

/// How long to wait after hiding the Console for focus to return to the previous app.
const FOCUS_RETURN_DELAY: Duration = Duration::from_millis(150);

struct Job {
    text: String,
    action: Action,
    done: Sender<Result<(), InputError>>,
}

pub(crate) enum InputError {
    SessionBlocked,
    WindowNotFound,
    InputFailed,
}

enum Action {
    /// Paste at the cursor of the focused app.
    Paste,
    /// Raise the session's window, paste, then press Enter.
    Run(Box<dyn Fn() -> Result<WindowTarget, InputError> + Send>),
    /// Set the clipboard only.
    Copy,
}

/// One worker thread that performs pastes in arrival order.
pub(crate) struct PasteQueue {
    jobs: Mutex<Sender<Job>>,
}

impl PasteQueue {
    pub fn start(paster: Arc<dyn Paster>, console: Arc<RwLock<Arc<dyn ConsoleWindow>>>, window: Arc<RwLock<Arc<dyn SessionWindow>>>) -> Self {
        let (jobs, rx): (Sender<Job>, Receiver<Job>) = mpsc::channel();
        thread::Builder::new()
            .name("agent-pad-paste".into())
            .spawn(move || {
                // Handle clipboard-only jobs in arrival order before yielding each paste.
                let rx = rx.into_iter().filter_map(|job| {
                    if !matches!(job.action, Action::Copy) {
                        return Some(job);
                    }
                    let result = paster.copy(&job.text).then_some(()).ok_or(InputError::InputFailed);
                    let _ = job.done.send(result);
                    None
                });
                // Ends when the queue (and so the last sender) is dropped.
                for job in rx {
                    let console = console.read().unwrap().clone();
                    if console.hide_if_visible() {
                        thread::sleep(FOCUS_RETURN_DELAY);
                    }
                    let result = if let Action::Run(resolve) = &job.action {
                        let window = window.read().unwrap().clone();
                        run_scoped_input(paster.as_ref(), window.as_ref(), &job.text, resolve.as_ref())
                    } else {
                        paster.paste(&job.text);
                        Ok(())
                    };
                    let _ = job.done.send(result);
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

    /// Resolves the current session target again before sending input to the raised window.
    pub fn run_in_window(
        &self,
        text: String,
        resolve: impl Fn() -> Result<WindowTarget, InputError> + Send + 'static,
    ) -> Result<(), InputError> {
        self.send(text, Action::Run(Box::new(resolve)))
    }

    /// Puts `text` on the clipboard, in order with pastes.
    pub fn copy(&self, text: String) -> Result<(), InputError> {
        self.send(text, Action::Copy)
    }

    fn send(&self, text: String, action: Action) -> Result<(), InputError> {
        let (done, wait) = mpsc::channel();
        let sent = self.jobs.lock().unwrap().send(Job { text, action, done });
        if sent.is_ok() {
            return wait.recv().unwrap_or(Err(InputError::InputFailed));
        }
        Err(InputError::InputFailed)
    }
}

fn run_scoped_input(
    paster: &dyn Paster,
    window: &dyn SessionWindow,
    text: &str,
    resolve: &dyn Fn() -> Result<WindowTarget, InputError>,
) -> Result<(), InputError> {
    let target = resolve()?;
    if !window.raise(&target) {
        return Err(InputError::WindowNotFound);
    }
    thread::sleep(FOCUS_RETURN_DELAY);
    if resolve()? != target {
        return Err(InputError::WindowNotFound);
    }
    if !paster.paste_for_run(text) {
        return Err(InputError::InputFailed);
    }
    if resolve()? != target {
        return Err(InputError::WindowNotFound);
    }
    paster.press_enter().then_some(()).ok_or(InputError::InputFailed)
}

/// Pastes through the system clipboard and a simulated Cmd+V (macOS) or Ctrl+V (Windows),
/// then restores the previous clipboard text.
///
/// Text and image clipboard contents are supported.
/// On macOS this needs Accessibility permission (ticket 06 guides the user to grant it).
pub struct SystemPaster;

/// Time for the focused app to read the clipboard before it is restored.
const CLIPBOARD_SETTLE: Duration = Duration::from_millis(120);

impl Paster for SystemPaster {
    fn paste(&self, text: &str) {
        self.paste_for_run(text);
    }

    fn paste_for_run(&self, text: &str) -> bool {
        system_paste(text).map_err(|err| eprintln!("agent-pad: paste failed: {err}")).is_ok()
    }

    fn copy(&self, text: &str) -> bool {
        let copied = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(text));
        copied.map_err(|err| eprintln!("agent-pad: copy failed: {err}")).is_ok()
    }

    fn press_enter(&self) -> bool {
        use enigo::{Direction, Enigo, Key, Keyboard, Settings};
        let pressed = Enigo::new(&Settings::default())
            .map_err(|e| e.to_string())
            .and_then(|mut e| {
                e.key(Key::Return, Direction::Click)
                    .map_err(|e| e.to_string())
            });
        pressed.map_err(|err| eprintln!("agent-pad: Enter failed: {err}")).is_ok()
    }
}

fn system_paste(text: &str) -> Result<(), Box<dyn std::error::Error>> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};

    let mut clipboard = arboard::Clipboard::new()?;
    let previous = clipboard.get_text().ok();
    let previous_image = if previous.is_none() { clipboard.get_image().ok() } else { None };

    let modifier = if cfg!(target_os = "macos") {
        Key::Meta
    } else {
        Key::Control
    };
    let mut enigo = Enigo::new(&Settings::default())?;
    clipboard.set_text(text)?;
    let input = (|| {
        enigo.key(modifier, Direction::Press)?;
        let clicked = enigo.key(Key::Unicode('v'), Direction::Click);
        enigo.key(modifier, Direction::Release)?;
        clicked
    })();
    if input.is_ok() {
        thread::sleep(CLIPBOARD_SETTLE);
    }
    let restored = match (previous, previous_image) {
        (Some(previous), _) => clipboard.set_text(previous),
        (None, Some(image)) => clipboard.set_image(image),
        (None, None) => clipboard.clear(),
    };
    input?;
    restored?;
    Ok(())
}
