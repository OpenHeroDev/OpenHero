//! Ruffle backend adapters for Scaleform `fscommand`, clipboard UI, and `[GFX]` logging.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ruffle_core::backend::log::LogBackend;
use ruffle_core::backend::ui::FontDefinition;
use ruffle_core::external::FsCommandProvider;

use crate::Value;
use crate::bridge::Bridge;

/// Parses `fscommand("setVarAndCache", "<varPath>;;<type>;;<value>")`.
pub(crate) fn parse_set_var_and_cache(args: &str) -> Option<(String, Value)> {
    let (var_path, rest) = args.split_once(";;")?;
    let (type_tag, raw_val) = rest.split_once(";;")?;
    let var_path = var_path.trim();
    if var_path.is_empty() {
        return None;
    }
    let val = if type_tag.trim().eq_ignore_ascii_case("number") {
        let n = raw_val.trim().parse::<f64>().unwrap_or(0.0);
        Value::Number(n)
    } else if type_tag.trim().eq_ignore_ascii_case("boolean") {
        Value::Bool(raw_val.trim().eq_ignore_ascii_case("true") || raw_val.trim() == "1")
    } else {
        Value::String(raw_val.to_string())
    };
    Some((var_path.to_string(), val))
}

pub(crate) struct SwtorFsCommands {
    pub(crate) bridge: Rc<RefCell<Bridge>>,
    pub(crate) trace: bool,
}

impl FsCommandProvider for SwtorFsCommands {
    fn on_fs_command(&self, command: &str, args: &str) -> bool {
        let mut bridge = self.bridge.borrow_mut();
        if command.eq_ignore_ascii_case("setLanguage") {
            let lang = args.trim();
            if !lang.is_empty() && !bridge.language.eq_ignore_ascii_case(lang) {
                bridge.language = lang.to_string();
                bridge.game.set_language(lang);
            }
        } else if command.eq_ignore_ascii_case("setVarAndCache") {
            if let Some((var_path, val)) = parse_set_var_and_cache(args) {
                bridge.cached_vars.insert(var_path.clone(), val.clone());
                bridge.pending_var_sets.push((var_path, val));
            }
        } else {
            if self.trace {
                eprintln!("[GFX] [Action] fscommand: {command}({args})");
            }
            bridge
                .fs_commands
                .push((command.to_string(), args.to_string()));
        }
        true
    }
}

#[derive(Default)]
struct ClipboardState {
    text: String,
    pending_write: Option<String>,
}

/// Non-blocking clipboard bridge shared between `SwtorUiBackend` and `HudThread`.
///
/// Never blocks the HUD thread on subprocesses; OS clipboard synchronization
/// (if enabled) runs asynchronously on a single bounded background worker.
#[derive(Clone, Default)]
pub struct ClipboardBridge {
    state: Arc<Mutex<ClipboardState>>,
    tx: Option<std::sync::mpsc::SyncSender<ClipboardJob>>,
    shutdown: Arc<AtomicBool>,
}

enum ClipboardJob {
    Copy(String),
    Refresh,
}

impl ClipboardBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a single bounded background worker for Wayland clipboard sync
    /// (`wl-paste` / `wl-copy`) without ever blocking the caller.
    pub fn with_wayland_worker() -> Self {
        let state = Arc::new(Mutex::new(ClipboardState::default()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::sync_channel::<ClipboardJob>(4);
        let worker_state = state.clone();
        let worker_shutdown = shutdown.clone();
        let _ = std::thread::Builder::new()
            .name("openhero-clipboard".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    if worker_shutdown.load(Ordering::Relaxed) {
                        break;
                    }
                    match job {
                        ClipboardJob::Copy(content) => {
                            if let Ok(mut child) = std::process::Command::new("wl-copy")
                                .stdin(std::process::Stdio::piped())
                                .stdout(std::process::Stdio::null())
                                .stderr(std::process::Stdio::null())
                                .spawn()
                            {
                                use std::io::Write as _;
                                if let Some(mut stdin) = child.stdin.take() {
                                    let _ = stdin.write_all(content.as_bytes());
                                }
                                let _ = child.wait();
                            }
                        }
                        ClipboardJob::Refresh => {
                            if let Ok(output) = std::process::Command::new("wl-paste")
                                .arg("--no-newline")
                                .stdout(std::process::Stdio::piped())
                                .stderr(std::process::Stdio::null())
                                .output()
                                && output.status.success()
                                && let Ok(text) = String::from_utf8(output.stdout)
                                && let Ok(mut s) = worker_state.lock()
                            {
                                s.text = text;
                            }
                        }
                    }
                }
            });
        let _ = tx.try_send(ClipboardJob::Refresh);
        Self {
            state,
            tx: Some(tx),
            shutdown,
        }
    }

    /// Signals the background clipboard worker to exit at its next wakeup.
    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
    }

    /// Updates the cached clipboard text from the host without blocking.
    pub fn set_text(&self, text: String) {
        if let Ok(mut s) = self.state.lock() {
            s.text = text;
        }
    }

    /// Drains any clipboard text written by ActionScript for host consumption.
    pub fn take_pending_write(&self) -> Option<String> {
        self.state.lock().ok()?.pending_write.take()
    }

    fn read_nonblocking(&self) -> String {
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(ClipboardJob::Refresh);
        }
        self.state
            .lock()
            .map(|s| s.text.clone())
            .unwrap_or_default()
    }

    fn write_nonblocking(&self, content: String) {
        if let Ok(mut s) = self.state.lock() {
            s.text = content.clone();
            s.pending_write = Some(content.clone());
        }
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(ClipboardJob::Copy(content));
        }
    }
}

/// Scaleform `SF_GFx_TextClipboard` bridge via Ruffle's `UiBackend`.
pub(crate) struct SwtorUiBackend {
    inner: ruffle_core::backend::ui::NullUiBackend,
    clipboard: ClipboardBridge,
}

impl SwtorUiBackend {
    pub(crate) fn new(clipboard: ClipboardBridge) -> Self {
        Self {
            inner: ruffle_core::backend::ui::NullUiBackend::new(),
            clipboard,
        }
    }
}

impl ruffle_core::backend::ui::UiBackend for SwtorUiBackend {
    fn mouse_visible(&self) -> bool {
        self.inner.mouse_visible()
    }
    fn set_mouse_visible(&mut self, visible: bool) {
        self.inner.set_mouse_visible(visible);
    }
    fn set_mouse_cursor(&mut self, cursor: ruffle_core::backend::ui::MouseCursor) {
        self.inner.set_mouse_cursor(cursor);
    }
    fn clipboard_content(&mut self) -> String {
        self.clipboard.read_nonblocking()
    }
    fn set_clipboard_content(&mut self, content: String) {
        self.clipboard.write_nonblocking(content);
    }
    fn set_fullscreen(
        &mut self,
        is_full: bool,
    ) -> Result<(), ruffle_core::backend::ui::FullscreenError> {
        self.inner.set_fullscreen(is_full)
    }
    fn display_root_movie_download_failed_message(&self, invalid_swf: bool, fetch_error: String) {
        self.inner
            .display_root_movie_download_failed_message(invalid_swf, fetch_error);
    }
    fn message(&self, message: &str) {
        self.inner.message(message);
    }
    fn display_unsupported_video(&self, url: ruffle_core::backend::ui::Url) {
        self.inner.display_unsupported_video(url);
    }
    fn load_device_font(
        &self,
        query: &ruffle_core::font::FontQuery,
        register: &mut dyn FnMut(FontDefinition),
    ) {
        self.inner.load_device_font(query, register);
    }
    fn sort_device_fonts(
        &self,
        query: &ruffle_core::font::FontQuery,
        register: &mut dyn FnMut(FontDefinition),
    ) -> Vec<ruffle_core::font::FontQuery> {
        self.inner.sort_device_fonts(query, register)
    }
    fn open_virtual_keyboard(&self) {
        self.inner.open_virtual_keyboard();
    }
    fn close_virtual_keyboard(&self) {
        self.inner.close_virtual_keyboard();
    }
    fn language(&self) -> ruffle_core::backend::ui::LanguageIdentifier {
        self.inner.language()
    }
    fn display_file_open_dialog(
        &mut self,
        filters: Vec<ruffle_core::backend::ui::FileFilter>,
    ) -> Option<ruffle_core::backend::ui::DialogResultFuture> {
        self.inner.display_file_open_dialog(filters)
    }
    fn display_file_open_dialog_multiple(
        &mut self,
        filters: Vec<ruffle_core::backend::ui::FileFilter>,
    ) -> Option<ruffle_core::backend::ui::MultiDialogResultFuture> {
        self.inner.display_file_open_dialog_multiple(filters)
    }
    fn close_file_dialog(&mut self) {
        self.inner.close_file_dialog();
    }
    fn display_file_save_dialog(
        &mut self,
        file_name: String,
        domain: String,
    ) -> Option<ruffle_core::backend::ui::DialogResultFuture> {
        self.inner.display_file_save_dialog(file_name, domain)
    }
}

/// ActionScript `trace` output and warnings formatted with Scaleform's
/// `[GFX] [<category>] ` prefixes when `OPENHERO_FLASH_TRACE` is set.
pub(crate) struct Log(pub(crate) bool);

impl LogBackend for Log {
    fn avm_trace(&self, message: &str) {
        if self.0 {
            eprintln!("[GFX] [Action] {message}");
        }
    }

    fn avm_warning(&self, message: &str) {
        if self.0 {
            let category = if message.contains("parse") || message.contains("Parse") {
                "Parse"
            } else {
                "Script"
            };
            eprintln!("[GFX] [{category}] {message}");
        }
    }
}
