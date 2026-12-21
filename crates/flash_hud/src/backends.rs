//! Ruffle backend adapters for Scaleform `fscommand`, clipboard UI, and `[GFX]` logging.

use std::cell::RefCell;
use std::rc::Rc;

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

/// Scaleform `SF_GFx_TextClipboard` bridge via Ruffle's `UiBackend`.
pub(crate) struct SwtorUiBackend {
    inner: ruffle_core::backend::ui::NullUiBackend,
    clipboard: String,
}

impl SwtorUiBackend {
    pub(crate) fn new() -> Self {
        Self {
            inner: ruffle_core::backend::ui::NullUiBackend::new(),
            clipboard: String::new(),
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
        const PASTE_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(150);
        if let Ok(mut child) = std::process::Command::new("wl-paste")
            .arg("--no-newline")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            && let Some(mut stdout) = child.stdout.take()
        {
            let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(1);
            let _ = std::thread::Builder::new()
                .name("openhero-wl-paste".into())
                .spawn(move || {
                    use std::io::Read as _;
                    let mut buf = Vec::new();
                    if stdout.read_to_end(&mut buf).is_ok() {
                        let _ = tx.send(buf);
                    }
                });
            match rx.recv_timeout(PASTE_TIMEOUT) {
                Ok(buf) => {
                    if child.wait().is_ok_and(|status| status.success())
                        && let Ok(text) = String::from_utf8(buf)
                    {
                        self.clipboard = text;
                    }
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
        self.clipboard.clone()
    }
    fn set_clipboard_content(&mut self, content: String) {
        self.clipboard = content.clone();
        let _ = std::thread::Builder::new()
            .name("openhero-wl-copy".into())
            .spawn(move || {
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
            });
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
