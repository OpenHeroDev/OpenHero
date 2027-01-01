//! Notices when the player closes the Interface Editor with its X.
//!
//! The host opens the editor, and the host closes it for Escape, B and Start.
//! The X belongs to the movie, and the movie closes the editor without asking
//! the host. The host counts the editor as open until it hears of that, and a
//! window that counts as open keeps the gamepad and the mouse. The movie has a
//! message for it, `cmdEditWindowClosed`. The HUD also looks at the editor's
//! window itself, so that a missing message does no harm.
//!
//! For a second after the X, the HUD looks whether something that came up with
//! the editor is still open. That would keep the gamepad and the mouse too.

use ruffle_core::context::UpdateContext;
use ruffle_core::display_object::TDisplayObject;

use crate::focus_parts::clip_at;
use crate::open_windows::{OpenKind, OpenWindow};

/// The movie's name for the editor's window. Its clip is inside another one
/// with the same name.
const EDITOR: &str = "EditLayoutWindow";

/// For how many ticks the window has to be missing before the editor counts as
/// closed. A tick is a thirtieth of a second.
const MISSING_FOR: u32 = 8;
/// A window that opens within this many ticks after the editor came up with the
/// editor. The player opened those that come later.
const OPENING: u32 = 30;
/// Every how many ticks to look what else is open while the editor is.
const LOOK_EVERY: u32 = 10;
/// How many ticks after the X to look what is still open.
const LOOKS: [u32; 4] = [6, 12, 20, 30];

/// Where the editor's window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    OnScreen,
    /// The movie has it, but it is out of sight.
    Hidden,
    Gone,
}

pub(crate) fn place(ctx: &UpdateContext<'_>) -> Place {
    let outer = format!("_level0.{EDITOR}");
    let inner = format!("{outer}.{EDITOR}");
    let clips = [outer, inner].map(|path| clip_at(ctx, &path));
    let mut place = Place::OnScreen;
    for clip in clips {
        match clip {
            None => return Place::Gone,
            Some((clip, _)) if !clip.visible() || clip.alpha() <= 0.0 => place = Place::Hidden,
            Some(_) => {}
        }
    }
    place
}

/// What the HUD has to do after a look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Act {
    /// The movie said itself that the X was clicked, so there is nothing to do.
    MovieSaidIt,
    /// The X was clicked, and the host has to hear of it.
    TellHost,
    /// This came up with the editor and has to go too.
    Close(OpenWindow),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The host has not opened the editor, or it has closed it.
    #[default]
    Closed,
    Open {
        ticks: u32,
        /// Its window was on the screen.
        seen: bool,
        /// For how many ticks it has been missing.
        missing: u32,
    },
    /// The player closed it with its X this many ticks ago.
    ClosedByX(u32),
}

/// Follows the editor from the moment the host opens it.
#[derive(Debug, Default)]
pub(crate) struct Watch {
    phase: Phase,
    /// The ids of the windows that came up with the editor.
    with_editor: Vec<String>,
    /// The ids of all other windows. They stay open.
    others: Vec<String>,
}

impl Watch {
    /// The host opens the editor, and until now this is open.
    pub(crate) fn start(open: &[OpenWindow]) -> Self {
        Self {
            phase: Phase::Open {
                ticks: 0,
                seen: false,
                missing: 0,
            },
            with_editor: Vec::new(),
            others: open
                .iter()
                .filter(|w| w.id != EDITOR)
                .map(|w| w.id.clone())
                .collect(),
        }
    }

    pub(crate) fn is_over(&self) -> bool {
        self.phase == Phase::Closed
    }

    /// One tick. `said` is whether the movie said that the X was clicked, and
    /// `there` whether the editor's window still is. `windows` lists what is
    /// open, with what is on top last.
    pub(crate) fn tick(
        &mut self,
        said: bool,
        there: bool,
        windows: impl FnOnce() -> Vec<OpenWindow>,
    ) -> Option<Act> {
        match &mut self.phase {
            Phase::Closed => None,
            Phase::Open {
                ticks,
                seen,
                missing,
            } => {
                *ticks += 1;
                *seen |= there;
                *missing = if there { 0 } else { *missing + 1 };
                let ticks = *ticks;
                if said || (*seen && *missing >= MISSING_FOR) {
                    self.phase = Phase::ClosedByX(0);
                    return Some(if said {
                        Act::MovieSaidIt
                    } else {
                        Act::TellHost
                    });
                }
                if ticks.is_multiple_of(LOOK_EVERY) {
                    self.note(windows(), ticks <= OPENING);
                }
                None
            }
            Phase::ClosedByX(ticks) => {
                *ticks += 1;
                let ticks = *ticks;
                if LOOKS.last().is_some_and(|last| ticks >= *last) {
                    self.phase = Phase::Closed;
                }
                if !LOOKS.contains(&ticks) {
                    return None;
                }
                let top = windows().pop()?;
                self.came_with_editor(&top).then_some(Act::Close(top))
            }
        }
    }

    fn note(&mut self, windows: Vec<OpenWindow>, opening: bool) {
        for OpenWindow { id, .. } in windows {
            if id == EDITOR || self.others.contains(&id) || self.with_editor.contains(&id) {
                continue;
            }
            if opening {
                self.with_editor.push(id);
            } else {
                self.others.push(id);
            }
        }
    }

    /// Whether this is open only because of the editor. A question waits for
    /// its answer, so it never counts.
    fn came_with_editor(&self, window: &OpenWindow) -> bool {
        match window.kind {
            OpenKind::Window => window.clicked && !self.others.contains(&window.id),
            OpenKind::ContextMenu => true,
            OpenKind::Dialog | OpenKind::Screen => false,
        }
    }
}

#[cfg(test)]
mod tests;
