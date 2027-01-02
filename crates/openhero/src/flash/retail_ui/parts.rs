//! The table of SWTOR's interface art, and the colours of its texts.
//!
//! Every part is one exported clip of an interface movie, or a clip inside one.
//! All numbers are in the movies' own pixels.

use bevy::prelude::*;

/// A piece of SWTOR's interface art.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    /// The black button with a blue rim of the older windows.
    ButtonPlain,
    /// The button with cut edges of the newer windows.
    ButtonNotched,
    ButtonNotchedBig,
    /// The notched button in gold, for an action that confirms something.
    ButtonGold,
    /// For an action that destroys something.
    ButtonRed,
    /// For an action that pays for something.
    ButtonGreen,
    /// A square button for a glyph.
    ButtonIcon,
    /// A main tab at the top of a newer window.
    TabTop,
    /// A small tab inside a window.
    TabSub,
    /// The small tab of the vendor window.
    TabVendor,
    /// A tab at the bottom of an older window.
    TabBottom,
    /// The light over a [`Part::TabBottom`]. It stretches as a whole, and the tab
    /// below it does not.
    TabBottomLight,
    Checkbox,
    Radio,
    SliderTrack,
    SliderKnob,
    SliderLeft,
    SliderRight,
    Dropdown,
    DropdownList,
    DropdownRow,
    TextInput,
    /// The scroll bar of the older windows.
    ScrollTrack,
    ScrollThumb,
    /// The thin scroll bar of the newer windows.
    ScrollTrackThin,
    ScrollThumbThin,
    /// A row as in the categories of the Preferences window.
    ListRow,
    /// A row as in the list of abilities.
    ListRowWide,
    SaveRow,
    ContentFrame,
    SubWindow,
    /// A panel with a header. [`Look::Header`] chooses the kind of header.
    SubWindowHeader,
    PreferencesLeft,
    PreferencesRight,
    /// A line with a bracket in its middle.
    Divider,
    /// The thin line between the rows of the key bindings.
    DividerRow,
    /// A line that fades at both ends.
    DividerFade,
    DividerVertical,
    HeaderBar,
    /// An empty item slot. [`Look::Filled`] is the slot under an item.
    SlotEmpty,
    /// An empty slot of a quickbar.
    SlotQuick,
    /// The sheen over a slot. It shows only under the pointer.
    SlotHover,
    /// The glow around a slot. It shows only when the control is selected.
    SlotSelected,
    /// The rim in the colour of a [`Look::Rarity`].
    SlotRing,
    Tooltip,
    TooltipRule,
    BarTrough,
    BarFill,
    /// The frame of a question.
    FrameDialog,
    /// The frame of the older windows.
    FrameStandard,
    /// The frame of the newer windows with one title bar.
    FrameSmall,
    /// The frame of the newer windows with tabs. Its picture is the same as
    /// that of [`Part::FrameSmall`].
    FrameLarge,
    /// The strip under the title of [`Part::FrameLarge`].
    FrameTabStrip,
    /// The close button of the newer windows.
    FrameClose,
    /// The close button of the older windows.
    FrameCloseOld,
    /// A small picture from [`GLYPHS`].
    Glyph(&'static str),
}

/// Which of its pictures a part shows, apart from the mouse states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum Look {
    #[default]
    Normal,
    /// A slot that holds something.
    Filled,
    Rarity(Quality),
    Header(Header),
    /// A window frame with a cable at its left or its right side.
    DongleLeft,
    DongleRight,
}

/// The kinds of header of [`Part::SubWindowHeader`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Header {
    Plain,
    Button,
    Tabs,
    Thin,
    /// No header, and a panel that fades out.
    FrameFade,
    Fade,
}

impl Header {
    const ALL: [Self; 6] = [
        Self::Plain,
        Self::Button,
        Self::Tabs,
        Self::Thin,
        Self::FrameFade,
        Self::Fade,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Plain => "window_sub_header",
            Self::Button => "window_sub_header_btn",
            Self::Tabs => "window_sub_header_tabs",
            Self::Thin => "window_sub_header_thin",
            Self::FrameFade => "window_sub_frame_fade",
            Self::Fade => "window_sub_header_fade",
        }
    }
}

/// The quality of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Quality {
    Cheap,
    Standard,
    Premium,
    Prototype,
    Artifact,
    Legendary,
    Legacy,
    Mission,
    Currency,
    Moddable,
}

impl Quality {
    pub(crate) const ALL: [Self; 10] = [
        Self::Cheap,
        Self::Standard,
        Self::Premium,
        Self::Prototype,
        Self::Artifact,
        Self::Legendary,
        Self::Legacy,
        Self::Mission,
        Self::Currency,
        Self::Moddable,
    ];

    /// The quality that the game's number stands for. The sixth one is that of
    /// items whose parts can be changed. An item without a quality counts as an
    /// ordinary one.
    pub(crate) fn from_number(number: u32) -> Self {
        match number {
            1 => Self::Cheap,
            3 => Self::Premium,
            4 => Self::Prototype,
            5 => Self::Artifact,
            6 => Self::Moddable,
            7.. => Self::Legendary,
            _ => Self::Standard,
        }
    }

    /// The name that the movies use.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Cheap => "cheap",
            Self::Standard => "standard",
            Self::Premium => "premium",
            Self::Prototype => "prototype",
            Self::Artifact => "artifact",
            Self::Legendary => "legendary",
            Self::Legacy => "legacy",
            Self::Mission => "mission",
            Self::Currency => "currency",
            Self::Moddable => "moddable",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|quality| quality.name().eq_ignore_ascii_case(name))
    }
}

/// What the pointer does with a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum PointerState {
    #[default]
    Up,
    Over,
    Down,
}

/// The state of a control that decides its picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct Face {
    pub(crate) selected: bool,
    pub(crate) disabled: bool,
    pub(crate) pointer: PointerState,
}

impl Face {
    /// Every state. A disabled control does not follow the pointer.
    pub(super) const ALL: [Self; 8] = {
        const fn face(selected: bool, disabled: bool, pointer: PointerState) -> Face {
            Face {
                selected,
                disabled,
                pointer,
            }
        }
        [
            face(false, false, PointerState::Up),
            face(false, false, PointerState::Over),
            face(false, false, PointerState::Down),
            face(false, true, PointerState::Up),
            face(true, false, PointerState::Up),
            face(true, false, PointerState::Over),
            face(true, false, PointerState::Down),
            face(true, true, PointerState::Up),
        ]
    };

    /// The place of the state in [`Face::ALL`].
    pub(super) fn index(self) -> usize {
        let state = if self.disabled {
            3
        } else {
            self.pointer as usize
        };
        state + if self.selected { 4 } else { 0 }
    }

    /// The name of the state on a new control's timeline.
    fn name(self) -> &'static str {
        match (self.disabled, self.pointer) {
            (true, _) => "disabled",
            (_, PointerState::Up) => "up",
            (_, PointerState::Over) => "over",
            (_, PointerState::Down) => "down",
        }
    }

    /// The label of the clip that an old control lays over its background.
    fn old_state(self) -> &'static str {
        match (self.disabled, self.pointer) {
            (true, _) => "disabledState",
            (_, PointerState::Up) => "defaultState",
            (_, PointerState::Over) => "hoverState",
            (_, PointerState::Down) => "pressState",
        }
    }
}

/// Labels for clips inside a part.
pub(super) type ClipLabels = Vec<(&'static str, &'static str)>;

/// How a part shows a state.
#[derive(Clone, Copy)]
pub(super) enum States {
    /// One picture for all states, at this label. Without a label it is the
    /// clip's first frame.
    Still(&'static str),
    /// The label, but only under the pointer.
    OnlyOver(&'static str),
    /// The label, but only for a selected control.
    OnlySelected(&'static str),
    /// The states are labels of the part's own timeline. The text stands in
    /// front of each label's name.
    Timeline(&'static str),
    /// An old control. Clips inside it have the states.
    Clips(fn(Face) -> ClipLabels),
}

/// The sheet that holds a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    Controls,
    /// The large pictures. They are only read once a window needs one.
    Frames,
}

/// Left, top, right and bottom.
pub(super) type Sides = [f32; 4];

/// Where a part's art is and how it stretches.
#[derive(Clone, Copy)]
pub(super) struct Art {
    pub(super) movie: &'static str,
    /// The exported name. An empty name is the movie's main timeline.
    pub(super) export: &'static str,
    /// The way to a clip inside the exported one, as
    /// `Library::nested` takes it.
    pub(super) path: &'static str,
    /// The box that is cut out of the clip's space.
    pub(super) area: Sides,
    /// The box in the clip's space that covers the interface node. What `area`
    /// has beyond it hangs over the node's edge.
    pub(super) body: Sides,
    /// How much of each side of `area` keeps its size. Art without any is
    /// stretched as a whole.
    pub(super) insets: Sides,
    /// The bands of `area`, across and down, that are drawn only [`SQUEEZED`]
    /// pixels long, each as its start and its end. Bevy shrinks the corners of a
    /// picture that is larger than its node, so the middle of a large frame has
    /// to be small. It is the part that stretches, so it gets its length back.
    pub(super) squeeze: [[f32; 2]; 2],
    pub(super) states: States,
    /// Labels for clips inside the part that are the same in every state.
    pub(super) poses: &'static [(&'static str, &'static str)],
    /// Clips inside the part that do not belong on the sheet. Text fields never
    /// do and are not named here.
    pub(super) hide: &'static [&'static str],
    /// Clips inside the part that get another place and size.
    pub(super) fits: &'static [(&'static str, Sides)],
    /// How many frames a still part runs before its picture is taken.
    pub(super) ticks: u32,
    /// How large SWTOR shows the clip inside its windows.
    pub(super) zoom: f32,
    pub(super) group: Group,
}

/// The length of a squeezed band in the picture.
const SQUEEZED: f32 = 16.0;

const BASE: Art = Art {
    movie: "",
    export: "",
    path: "",
    area: [0.0; 4],
    body: [0.0; 4],
    insets: [0.0; 4],
    squeeze: [[0.0; 2]; 2],
    states: States::Still(""),
    poses: &[],
    hide: &[],
    fits: &[],
    ticks: 0,
    zoom: 1.0,
    group: Group::Controls,
};

const fn size(sides: Sides) -> Vec2 {
    Vec2::new(sides[2] - sides[0], sides[3] - sides[1])
}

impl Art {
    /// The size of the cut box.
    pub(super) fn size(&self) -> Vec2 {
        size(self.area)
    }

    /// The size of the picture on the sheet, where the squeezed bands are small.
    pub(super) fn drawn_size(&self) -> Vec2 {
        let less = |[from, to]: [f32; 2]| (to - from - SQUEEZED).max(0.0);
        self.size() - Vec2::new(less(self.squeeze[0]), less(self.squeeze[1]))
    }

    /// The pieces that a picture with squeezed bands is made of: each one's box
    /// in the area, measured from the area's corner, and its box in the
    /// picture. Other art has none.
    pub(super) fn pieces(&self) -> Vec<(Rect, Rect)> {
        if self.squeeze == [[0.0; 2]; 2] {
            return Vec::new();
        }
        let size = self.size();
        let spans = |[from, to]: [f32; 2], end: f32| {
            if to > from {
                let on = from + SQUEEZED;
                vec![
                    ([0.0, from], [0.0, from]),
                    ([from, to], [from, on]),
                    ([to, end], [on, on + end - to]),
                ]
            } else {
                vec![([0.0, end], [0.0, end])]
            }
        };
        let mut pieces = Vec::new();
        for (down, y) in spans(self.squeeze[1], size.y) {
            for (across, x) in spans(self.squeeze[0], size.x) {
                let shape = |x: [f32; 2], y: [f32; 2]| Rect::new(x[0], y[0], x[1], y[1]);
                pieces.push((shape(across, down), shape(x, y)));
            }
        }
        pieces
    }

    /// The size of the box that covers the node.
    pub(super) fn body_size(&self) -> Vec2 {
        size(self.body)
    }

    /// How far the art reaches beyond the node at each side.
    pub(super) fn overhang(&self) -> Sides {
        [
            self.body[0] - self.area[0],
            self.body[1] - self.area[1],
            self.area[2] - self.body[2],
            self.area[3] - self.body[3],
        ]
    }

    pub(super) fn stretches_whole(&self) -> bool {
        self.insets.iter().all(|inset| *inset <= 0.0)
    }
}

/// What a clip has to show for one state.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Pose {
    Blank,
    Labels {
        /// The label on the clip's own timeline.
        own: Option<String>,
        /// Whether the clip plays from that label to its next stop.
        plays: bool,
        clips: ClipLabels,
    },
}

impl States {
    /// What to show for a state. `has` says whether the clip's own timeline has
    /// a label.
    pub(super) fn pose(&self, face: Face, has: &dyn Fn(&str) -> bool) -> Pose {
        let still = |label: &str| Pose::Labels {
            own: (!label.is_empty()).then(|| label.to_string()),
            plays: false,
            clips: Vec::new(),
        };
        match self {
            Self::Still(label) => still(label),
            Self::OnlyOver(label) => {
                if face.disabled || face.pointer == PointerState::Up {
                    Pose::Blank
                } else {
                    still(label)
                }
            }
            Self::OnlySelected(label) => {
                if face.selected {
                    still(label)
                } else {
                    Pose::Blank
                }
            }
            Self::Clips(labels) => Pose::Labels {
                own: None,
                plays: false,
                clips: labels(face),
            },
            Self::Timeline(front) => {
                let mut names: Vec<String> = Vec::new();
                if face.selected {
                    names.push(format!("{front}selected_{}", face.name()));
                    names.push(format!("{front}selected_up"));
                    // A text box calls this state by another name.
                    names.push("focused".into());
                }
                names.push(format!("{front}{}", face.name()));
                // The thumb of the old scroll bar has other names.
                match (face.disabled, face.pointer) {
                    (false, PointerState::Over) => names.push("hover".into()),
                    (false, PointerState::Down) => names.push("press".into()),
                    _ => {}
                }
                names.push(format!("{front}up"));
                names.push("default".into());
                Pose::Labels {
                    own: names.into_iter().find(|name| has(name)),
                    plays: true,
                    clips: Vec::new(),
                }
            }
        }
    }
}

fn old_button(face: Face) -> ClipLabels {
    let back = if face.selected {
        "selectedBG"
    } else {
        "defaultBG"
    };
    vec![("m_buttonBG", back), ("m_buttonMC", face.old_state())]
}

/// A button whose background has one picture.
fn old_button_state(face: Face) -> ClipLabels {
    vec![("m_buttonMC", face.old_state())]
}

fn old_tab(face: Face) -> ClipLabels {
    let back = if face.selected { "selected" } else { "default" };
    vec![("m_background", back)]
}

/// The light over a tab. SWTOR has no picture of its own for a selected tab. It
/// keeps the one that the tab has under the pointer.
fn old_tab_light(face: Face) -> ClipLabels {
    let state = if face.selected && !face.disabled {
        "hoverState"
    } else {
        face.old_state()
    };
    vec![("mc_stateGraphics", state)]
}

fn old_choice(face: Face) -> ClipLabels {
    let back = if face.selected {
        "selectedFrame"
    } else {
        "defaultFrame"
    };
    vec![("mc_background", back), ("mc_states", face.old_state())]
}

/// The checkbox without its mark. SWTOR's picture with the mark is so small and
/// coarse that it shows blocks, so `widgets::checkbox` draws the mark.
fn old_checkbox(face: Face) -> ClipLabels {
    vec![
        ("mc_background", "defaultFrame"),
        ("mc_states", face.old_state()),
    ]
}

fn old_slider(face: Face) -> ClipLabels {
    // The track has no picture of its own for a disabled slider.
    let state = if face.disabled {
        "defaultState"
    } else {
        face.old_state()
    };
    vec![("mc_states", state)]
}

const BLUE: &[(&str, &str)] = &[
    ("btnFrame", "blue"),
    ("btnBackground", "blue"),
    ("btnHover", "blue"),
];
const GOLD: &[(&str, &str)] = &[
    ("btnFrame", "gold"),
    ("btnBackground", "gold"),
    ("btnHover", "gold"),
];

const NOTCHED: Art = Art {
    movie: "bwaui_lib_buttons",
    export: "btn_notched",
    area: [-2.0, -3.0, 85.0, 34.0],
    body: [-1.0, -1.0, 83.0, 32.0],
    // Chosen. The clip's own grid keeps the cut corners, but it lets the whole
    // height stretch.
    insets: [41.0, 16.0, 42.0, 17.0],
    states: States::Timeline(""),
    poses: BLUE,
    ..BASE
};

const SMALL_BUTTON: Art = Art {
    movie: "bwaui_lib_buttons",
    export: "btn_small",
    area: [0.0, 0.0, 39.0, 39.0],
    body: [5.0, 5.0, 34.0, 34.0],
    insets: [13.2, 12.85, 12.8, 13.05],
    states: States::Timeline(""),
    poses: &[("btnFrame", "blue")],
    hide: &["mcSizeGuide", "hitArea", "icon"],
    ..BASE
};

const WINDOW: Art = Art {
    movie: "bwaui_lib_containers",
    export: "window_small",
    path: "background",
    area: [0.0, 0.0, 634.0, 727.0],
    body: [0.0, 0.0, 634.0, 727.0],
    // The right inset is chosen. The clip's own grid keeps 466 pixels there, but
    // most of them are an even band that can stretch.
    insets: [44.0, 314.0, 180.0, 167.0],
    squeeze: [[44.0, 454.0], [314.0, 560.0]],
    states: States::Still("dongle_none"),
    group: Group::Frames,
    ..BASE
};

const SLIDER_HIDES: &[&str] = &[
    "mc_knobButton",
    "mc_leftButton",
    "mc_rightButton",
    "mc_ticksContainer",
    "mc_valueTextbox",
    "mc_labelTextbox",
    "mc_hotspot",
];

/// Every part without the glyphs.
const PARTS: [Part; 54] = [
    Part::ButtonPlain,
    Part::ButtonNotched,
    Part::ButtonNotchedBig,
    Part::ButtonGold,
    Part::ButtonRed,
    Part::ButtonGreen,
    Part::ButtonIcon,
    Part::TabTop,
    Part::TabSub,
    Part::TabVendor,
    Part::TabBottom,
    Part::TabBottomLight,
    Part::Checkbox,
    Part::Radio,
    Part::SliderTrack,
    Part::SliderKnob,
    Part::SliderLeft,
    Part::SliderRight,
    Part::Dropdown,
    Part::DropdownList,
    Part::DropdownRow,
    Part::TextInput,
    Part::ScrollTrack,
    Part::ScrollThumb,
    Part::ScrollTrackThin,
    Part::ScrollThumbThin,
    Part::ListRow,
    Part::ListRowWide,
    Part::SaveRow,
    Part::ContentFrame,
    Part::SubWindow,
    Part::SubWindowHeader,
    Part::PreferencesLeft,
    Part::PreferencesRight,
    Part::Divider,
    Part::DividerRow,
    Part::DividerFade,
    Part::DividerVertical,
    Part::HeaderBar,
    Part::SlotEmpty,
    Part::SlotQuick,
    Part::SlotHover,
    Part::SlotSelected,
    Part::SlotRing,
    Part::Tooltip,
    Part::TooltipRule,
    Part::BarTrough,
    Part::BarFill,
    Part::FrameDialog,
    Part::FrameStandard,
    Part::FrameSmall,
    Part::FrameTabStrip,
    Part::FrameClose,
    Part::FrameCloseOld,
];

impl Part {
    /// Every part that has a picture of its own.
    pub(super) fn all() -> impl Iterator<Item = Part> {
        PARTS
            .into_iter()
            .chain(GLYPHS.iter().map(|name| Part::Glyph(name)))
    }

    /// The part whose picture this one shows.
    pub(super) fn drawn_as(self) -> Part {
        match self {
            Part::FrameLarge => Part::FrameSmall,
            part => part,
        }
    }

    /// The looks that the part has pictures for.
    pub(super) fn looks(self) -> Vec<Look> {
        match self {
            Part::SlotEmpty => vec![Look::Normal, Look::Filled],
            Part::SlotRing => Quality::ALL.into_iter().map(Look::Rarity).collect(),
            Part::SubWindowHeader => Header::ALL.into_iter().map(Look::Header).collect(),
            Part::FrameSmall | Part::FrameLarge => {
                vec![Look::Normal, Look::DongleLeft, Look::DongleRight]
            }
            _ => vec![Look::Normal],
        }
    }

    /// The look to show when a node asks for one that the part may not have.
    pub(super) fn known_look(self, look: Look) -> Look {
        let known = self.looks();
        if known.contains(&look) {
            look
        } else {
            known[0]
        }
    }

    /// The size of a control that shows the part's art unstretched, in design
    /// pixels.
    pub(crate) fn natural_size(self) -> Vec2 {
        let art = self.art(Look::Normal);
        art.body_size() * art.zoom
    }

    pub(super) fn art(self, look: Look) -> Art {
        match self {
            // The state clip is as large as the background in SWTOR's code.
            Part::ButtonPlain => Art {
                movie: "bwaui_buttons",
                export: "ButtonWithText",
                area: [0.0, 0.0, 37.0, 37.0],
                body: [4.0, 4.0, 33.0, 33.0],
                insets: [17.25, 16.5, 18.0, 19.0],
                states: States::Clips(old_button),
                hide: &["m_hotspot"],
                fits: &[("m_buttonMC", [0.0, 0.0, 37.0, 37.0])],
                ..BASE
            },
            Part::ButtonNotched => NOTCHED,
            Part::ButtonGold => Art {
                states: States::Timeline("special_"),
                poses: GOLD,
                ..NOTCHED
            },
            Part::ButtonNotchedBig => Art {
                export: "btn_notched_big",
                area: [-9.0, -8.0, 181.0, 49.0],
                body: [-2.0, -2.0, 174.0, 43.0],
                // Chosen from top to bottom, as for the smaller one.
                insets: [93.0, 26.0, 93.0, 27.0],
                ..NOTCHED
            },
            // Chosen. The clip's own grid is broken, because its bottom is
            // lower than the picture.
            Part::ButtonRed => Art {
                movie: "bwaui_buttons",
                export: "ButtonWithTextRed",
                area: [0.0, 0.0, 64.0, 35.0],
                body: [1.0, 1.0, 63.0, 34.0],
                insets: [20.0, 14.0, 20.0, 14.0],
                states: States::Clips(old_button_state),
                hide: &["m_hotspot"],
                fits: &[("m_buttonMC", [0.0, 0.0, 64.0, 35.0])],
                ..BASE
            },
            Part::ButtonGreen => Art {
                export: "btn_notched_credit",
                area: [-2.0, -2.0, 85.0, 34.0],
                // Chosen from top to bottom, as for the blue one.
                insets: [39.0, 16.0, 38.5, 17.0],
                poses: &[],
                hide: &["icon", "hitArea"],
                ..NOTCHED
            },
            Part::ButtonIcon => SMALL_BUTTON,
            Part::TabTop => Art {
                movie: "bwaui_lib_buttons",
                export: "btn_bar_tab1",
                area: [0.0, 0.0, 146.0, 40.0],
                body: [1.0, 2.0, 145.0, 40.0],
                insets: [34.75, 0.0, 34.8, 0.0],
                states: States::Timeline(""),
                ..BASE
            },
            Part::TabSub => Art {
                movie: "bwaui_lib_buttons",
                export: "btn_bar_tab_sub",
                area: [0.0, 0.0, 130.0, 30.0],
                body: [0.0, 0.0, 130.0, 30.0],
                insets: [7.0, 0.0, 9.0, 0.0],
                states: States::Timeline(""),
                ..BASE
            },
            Part::TabVendor => Art {
                movie: "bwaui_lib_buttons",
                export: "btn_bar_tab_sub_new",
                area: [0.0, 0.0, 100.0, 33.0],
                body: [1.0, 1.0, 99.0, 33.0],
                insets: [24.75, 0.0, 35.0, 0.0],
                states: States::Timeline(""),
                ..BASE
            },
            Part::TabBottom => Art {
                movie: "bwaui_tabs",
                export: "DefaultTab",
                area: [0.0, 0.0, 26.0, 32.0],
                body: [4.0, 0.0, 22.0, 28.0],
                insets: [11.0, 4.1, 14.0, 10.9],
                states: States::Clips(old_tab),
                hide: &["m_hotspot", "mc_stateGraphics"],
                ..BASE
            },
            Part::TabBottomLight => Art {
                movie: "bwaui_tabs",
                export: "DefaultTab",
                area: [0.0, 0.0, 26.0, 32.0],
                body: [4.0, 0.0, 22.0, 28.0],
                states: States::Clips(old_tab_light),
                hide: &["m_hotspot", "m_background"],
                fits: &[("mc_stateGraphics", [0.0, 0.0, 26.0, 32.0])],
                ..BASE
            },
            Part::Checkbox => Art {
                movie: "bwaui_selectable_component",
                export: "CheckboxWithoutLabel",
                // The picture of a disabled box is larger than the others.
                area: [-2.0, -4.0, 26.0, 24.0],
                body: [0.0, 0.0, 24.0, 22.0],
                states: States::Clips(old_checkbox),
                hide: &["mc_hotspot"],
                ..BASE
            },
            Part::Radio => Art {
                movie: "bwaui_selectable_component",
                export: "RadioButton",
                area: [0.0, 0.0, 23.0, 22.0],
                body: [0.0, 0.0, 23.0, 22.0],
                states: States::Clips(old_choice),
                hide: &["mc_hotspot", "mc_labelTextbox"],
                ..BASE
            },
            Part::SliderTrack => Art {
                movie: "bwaui_slider",
                export: "Slider",
                area: [22.0, 2.0, 57.0, 22.0],
                body: [24.0, 4.0, 55.0, 20.0],
                insets: [11.25, 9.25, 11.5, 9.75],
                states: States::Clips(old_slider),
                hide: SLIDER_HIDES,
                fits: &[("mc_background", [22.0, 2.0, 57.0, 22.0])],
                ..BASE
            },
            Part::SliderKnob => Art {
                movie: "bwaui_slider",
                export: "Slider",
                path: "mc_knobButton",
                area: [-23.0, -23.0, 23.0, 23.0],
                body: [-5.0, -5.0, 6.0, 6.0],
                states: States::Clips(old_button_state),
                hide: &["m_hotspot"],
                ..BASE
            },
            Part::SliderLeft => Art {
                movie: "bwaui_buttons",
                export: "smallButtonLeft",
                area: [-2.0, 0.0, 25.0, 25.0],
                body: [0.0, 1.0, 23.0, 24.0],
                states: States::Clips(old_button_state),
                hide: &["m_hotspot"],
                ..BASE
            },
            Part::SliderRight => Art {
                export: "smallButtonRight",
                ..Part::SliderLeft.art(look)
            },
            // The clip is 170 pixels wide. It is laid out narrower here, so
            // that a short menu does not shrink its corners. The insets keep
            // the arrow whole.
            Part::Dropdown => Art {
                movie: "bwaui_lib_lists",
                export: "dropDownMenuWithLabel",
                area: [0.0, 0.0, 80.0, 30.0],
                body: [2.0, 2.0, 78.0, 29.0],
                insets: [9.5, 19.25, 47.0, 9.75],
                states: States::Timeline(""),
                fits: &[
                    ("#1", [0.0, 0.0, 80.0, 30.0]),
                    ("#3", [54.6, 5.6, 74.6, 25.6]),
                    ("#6", [0.0, 0.0, 80.0, 30.0]),
                ],
                ..BASE
            },
            Part::DropdownList => Art {
                movie: "bwaui_lib_lists",
                export: "dropDownList",
                path: "bg",
                area: [0.0, 0.0, 25.0, 48.0],
                body: [2.0, 4.0, 23.0, 47.0],
                insets: [10.0, 12.0, 12.0, 12.0],
                ..BASE
            },
            // The insets are chosen. The clip has no grid.
            Part::DropdownRow => Art {
                movie: "bwaui_lib_lists",
                export: "dropDownItemRenderer",
                area: [0.0, 0.0, 150.0, 31.0],
                body: [0.0, 0.0, 150.0, 30.0],
                insets: [20.0, 0.0, 20.0, 0.0],
                states: States::Timeline(""),
                ..BASE
            },
            // The insets at the top and the bottom are chosen.
            Part::TextInput => Art {
                movie: "bwaui_lib_textboxes",
                export: "TextInput",
                area: [0.0, 0.0, 28.0, 28.0],
                body: [1.0, 2.0, 27.0, 27.0],
                insets: [9.0, 13.0, 9.0, 13.0],
                states: States::Timeline(""),
                ..BASE
            },
            Part::ScrollTrack => Art {
                movie: "bwaui_scrollbar",
                export: "Scrollbar",
                path: "m_background",
                area: [0.0, 0.0, 20.0, 17.0],
                body: [2.0, 2.0, 18.0, 15.0],
                insets: [9.0, 7.0, 10.0, 9.0],
                ..BASE
            },
            Part::ScrollThumb => Art {
                movie: "bwaui_scrollbar",
                export: "Scrollbar",
                path: "m_slider",
                area: [0.0, 0.0, 22.0, 21.0],
                body: [1.0, 1.0, 21.0, 20.0],
                insets: [11.0, 10.0, 10.0, 10.0],
                states: States::Timeline(""),
                ..BASE
            },
            Part::ScrollTrackThin => Art {
                movie: "bwaui_lib_lists",
                export: "scrollbarMedTrack",
                area: [0.0, 0.0, 11.0, 20.0],
                body: [0.0, 0.0, 11.0, 20.0],
                insets: [5.15, 6.0, 4.85, 7.75],
                ..BASE
            },
            // The insets are chosen. The clip's own grid goes by its hit area.
            Part::ScrollThumbThin => Art {
                movie: "bwaui_lib_lists",
                export: "scrollbarMedThumb",
                area: [0.0, 4.0, 7.0, 15.0],
                body: [0.0, 4.0, 7.0, 15.0],
                insets: [3.0, 5.0, 3.0, 5.0],
                states: States::Timeline(""),
                ..BASE
            },
            // The insets are chosen. They keep the arrow of a selected row.
            Part::ListRow => Art {
                movie: "bwaui_preferences_window",
                export: "OldListItemRendererCategories",
                area: [0.0, -7.0, 318.0, 37.0],
                body: [0.0, 0.0, 318.0, 30.0],
                insets: [30.0, 0.0, 30.0, 0.0],
                states: States::Timeline(""),
                ..BASE
            },
            // The insets are chosen. The left one ends where the band behind
            // the text begins.
            Part::ListRowWide => Art {
                movie: "bwaui_panel_abilitylist",
                export: "AbilityRenderer",
                area: [-4.0, -2.0, 452.0, 60.0],
                body: [0.0, 0.0, 441.0, 58.0],
                insets: [76.0, 25.0, 76.0, 25.0],
                states: States::Timeline(""),
                hide: &["mcDefault", "mcFavorite", "tfLevel", "hitArea"],
                ..BASE
            },
            // The insets are smaller than the clip's own grid, which goes far
            // into the even middle.
            Part::SaveRow => Art {
                movie: "bwaui_dialog",
                export: "characterSlotBg",
                area: [0.0, 0.0, 423.0, 86.0],
                body: [7.0, 4.0, 417.0, 82.0],
                insets: [40.0, 38.0, 40.0, 38.0],
                ..BASE
            },
            Part::ContentFrame => Art {
                movie: "bwaui_lib_containers",
                export: "StandardContentFrame",
                area: [0.0, 0.0, 19.0, 19.0],
                body: [1.0, 1.0, 18.0, 18.0],
                insets: [7.6, 7.85, 8.5, 8.15],
                ..BASE
            },
            Part::SubWindow => Art {
                movie: "bwaui_lib_containers",
                export: "subWindowContainer",
                area: [0.0, 0.0, 60.0, 60.0],
                body: [4.0, 4.0, 56.0, 56.0],
                insets: [22.5, 24.25, 23.75, 22.0],
                ..BASE
            },
            Part::SubWindowHeader => Art {
                movie: "bwaui_lib_containers",
                export: "window_sub",
                area: [0.0, 0.0, 169.0, 101.0],
                body: [5.0, 5.0, 164.0, 96.0],
                insets: [80.0, 72.45, 84.0, 13.5],
                states: States::Still(match look {
                    Look::Header(header) => header.label(),
                    _ => Header::Plain.label(),
                }),
                ..BASE
            },
            Part::PreferencesLeft => Art {
                movie: "bwaui_preferences_window",
                path: "preferencesWindow.#7",
                area: [0.0, 0.0, 376.0, 103.0],
                body: [3.0, 3.0, 373.0, 99.0],
                insets: [94.0, 53.0, 94.0, 38.0],
                squeeze: [[94.0, 282.0], [0.0; 2]],
                group: Group::Frames,
                ..BASE
            },
            Part::PreferencesRight => Art {
                movie: "bwaui_preferences_window",
                path: "preferencesWindow.#9",
                area: [0.0, 0.0, 500.0, 123.0],
                body: [3.0, 3.0, 496.0, 119.0],
                insets: [78.0, 45.7, 52.05, 58.4],
                group: Group::Frames,
                ..BASE
            },
            Part::Divider => Art {
                movie: "bwaui_lib_containers",
                export: "hr",
                area: [0.0, 0.0, 112.0, 13.0],
                body: [5.0, 6.0, 107.0, 7.0],
                insets: [50.0, 0.0, 58.0, 0.0],
                ..BASE
            },
            Part::DividerRow => Art {
                movie: "bwaui_preferences_window",
                export: "hr",
                area: [0.0, 0.0, 32.0, 3.0],
                body: [0.0, 1.0, 32.0, 2.0],
                insets: [2.5, 0.0, 23.0, 0.0],
                ..BASE
            },
            Part::DividerFade => Art {
                movie: "bwaui_lib_containers",
                export: "hrFadeBoth",
                area: [0.0, 0.0, 104.0, 6.0],
                body: [2.0, 3.0, 103.0, 4.0],
                insets: [50.0, 0.0, 52.0, 0.0],
                ..BASE
            },
            Part::DividerVertical => Art {
                movie: "bwaui_lib_icons",
                export: "divider",
                area: [0.0, 0.0, 5.0, 26.0],
                body: [2.0, 0.0, 3.0, 26.0],
                insets: [0.0, 6.5, 0.0, 6.5],
                ..BASE
            },
            Part::HeaderBar => Art {
                movie: "bwaui_lib_containers",
                export: "gridHeaderBar",
                area: [0.0, 0.0, 55.0, 36.0],
                body: [4.0, 4.0, 51.0, 32.0],
                insets: [16.45, 14.95, 15.6, 9.0],
                ..BASE
            },
            Part::SlotEmpty => Art {
                movie: "bwaui_slot",
                export: "emptySlotGraphic",
                area: [-6.0, -5.0, 56.0, 57.0],
                body: [0.0, 0.0, 50.0, 50.0],
                states: States::Still(if look == Look::Filled {
                    "filled"
                } else {
                    "blank"
                }),
                ..BASE
            },
            Part::SlotQuick => Art {
                movie: "bwaui_slot",
                export: "emptySlotGraphicQuickslots",
                area: [-3.0, -3.0, 53.0, 53.0],
                body: [0.0, 0.0, 50.0, 50.0],
                ..BASE
            },
            // The clip inside plays for ever. Its sheen is brightest after 11
            // frames.
            Part::SlotHover => Art {
                movie: "bwaui_slot",
                export: "ConversionIconButton",
                path: "mc_stateGraphics",
                area: [0.0, 0.0, 50.0, 50.0],
                body: [0.0, 0.0, 50.0, 50.0],
                states: States::OnlyOver("hoverState"),
                ticks: 11,
                ..BASE
            },
            // SWTOR shows the clip about half as large again, from 6 pixels to
            // the left of the icon and 5 above it.
            Part::SlotSelected => Art {
                movie: "bwaui_slot",
                export: "EffectSelection",
                area: [0.0, 0.0, 41.0, 41.0],
                body: [3.97, 3.25, 37.08, 35.7],
                states: States::OnlySelected(""),
                zoom: 1.51,
                ..BASE
            },
            Part::SlotRing => Art {
                movie: "bwaui_slot",
                export: "QualityRing",
                area: [-1.0, -1.0, 51.0, 51.0],
                body: [0.0, 0.0, 50.0, 50.0],
                states: States::Still(match look {
                    Look::Rarity(quality) => quality.name(),
                    _ => Quality::Standard.name(),
                }),
                ..BASE
            },
            Part::Tooltip => Art {
                movie: "bwaui_tooltip",
                export: "tooltipObject",
                path: "mc_background",
                area: [0.0, 0.0, 30.0, 44.0],
                body: [3.0, 3.0, 27.0, 42.0],
                insets: [14.0, 29.0, 14.0, 13.0],
                ..BASE
            },
            Part::TooltipRule => Art {
                movie: "bwaui_tooltip_window",
                export: "tooltipHRRenderer",
                area: [0.0, 2.0, 320.0, 8.0],
                body: [0.0, 4.4, 320.0, 5.6],
                ..BASE
            },
            Part::BarTrough => Art {
                movie: "bwaui_lib_bars",
                export: "barBg",
                area: [0.0, 0.0, 16.0, 10.0],
                body: [1.0, 1.0, 15.0, 9.0],
                insets: [7.25, 4.35, 6.15, 4.55],
                ..BASE
            },
            Part::BarFill => Art {
                movie: "bwaui_lib_bars",
                export: "objectiveBarFill",
                area: [0.0, 0.0, 16.0, 10.0],
                body: [2.0, 2.0, 14.0, 8.0],
                insets: [7.3, 4.7, 7.0, 4.6],
                ..BASE
            },
            Part::FrameDialog => Art {
                movie: "bwaui_standard_window",
                export: "common_dialog_window",
                area: [0.0, 0.0, 161.0, 91.0],
                body: [0.0, 0.0, 161.0, 91.0],
                insets: [29.0, 55.0, 124.0, 28.0],
                hide: &["mc_depthMC", "mc_dragArea"],
                group: Group::Frames,
                ..BASE
            },
            Part::FrameStandard => Art {
                movie: "bwaui_standard_window",
                export: "StandardWindowFrame",
                area: [0.0, 0.0, 458.0, 520.0],
                body: [0.0, 0.0, 458.0, 520.0],
                insets: [129.35, 328.0, 312.75, 179.6],
                group: Group::Frames,
                ..BASE
            },
            Part::FrameSmall | Part::FrameLarge => Art {
                states: States::Still(match look {
                    Look::DongleLeft => "dongle_left",
                    Look::DongleRight => "dongle_right",
                    _ => "dongle_none",
                }),
                ..WINDOW
            },
            Part::FrameTabStrip => Art {
                movie: "bwaui_lib_containers",
                export: "tabFrame",
                area: [1.0, 6.0, 162.0, 56.0],
                body: [1.0, 6.0, 162.0, 56.0],
                insets: [33.0, 29.0, 68.0, 17.0],
                ..BASE
            },
            Part::FrameClose => Art {
                poses: &[("btnFrame", "blue"), ("icon", "x")],
                hide: &["mcSizeGuide", "hitArea"],
                insets: [0.0; 4],
                zoom: 0.92189,
                ..SMALL_BUTTON
            },
            Part::FrameCloseOld => Art {
                movie: "bwaui_buttons",
                export: "smallButtonClose",
                area: [-2.0, -2.0, 30.0, 30.0],
                body: [1.0, 2.0, 27.0, 27.0],
                states: States::Clips(old_button_state),
                hide: &["m_hotspot"],
                ..BASE
            },
            Part::Glyph(name) => Art {
                movie: "bwaui_lib_icons",
                export: "smallButtonIcon",
                area: [-10.0, -10.0, 10.0, 10.0],
                body: [-10.0, -10.0, 10.0, 10.0],
                states: States::Still(name),
                ..BASE
            },
        }
    }
}

/// The small pictures that [`Part::Glyph`] can show.
pub(crate) const GLYPHS: &[&str] = &[
    "hideHead",
    "rename",
    "outfitter",
    "copy",
    "title",
    "arrow_left",
    "arrow_right",
    "crew",
    "alliance",
    "star_on",
    "star_off",
    "x",
    "search",
    "zoom_in",
    "zoom_out",
    "who",
    "arrow_up",
    "arrow_down",
    "meeples",
    "meeple",
    "meeples_glow",
    "recal",
    "locked",
    "unlocked",
    "seasons_white",
    "seasons_green",
    "conquest_green",
    "inventory_expand",
    "draw",
    "play",
    "stop",
    "spin_left",
    "spin_right",
    "reset",
    "plus",
    "minus",
    "mail_ignore",
    "mail_return",
    "mail_report",
    "appearance",
    "alert_yellow",
    "creditGreen",
    "purchase_cancel",
    "creditRed",
    "creditRedWithCartel",
    "creditGreenWithCartel",
    "cartel",
    "galaxy",
    "loadouts",
    "newly_listed",
    "popular",
    "mtx",
    "claim",
    "mini_bronze",
    "mini_silver",
    "mini_gold",
    "mini-silver",
    "alert_orange",
    "filters",
    "lock",
    "lock_gold",
    "check",
    "fastforward",
    "ico_logout",
    "ico_era",
    "ico_worldmap",
    "credits",
    "trophy",
    "server",
    "travel",
    "link",
];

/// A colour from its red, green and blue as the movies write them.
const fn rgb(value: u32) -> Color {
    Color::srgb(
        ((value >> 16) & 255) as f32 / 255.0,
        ((value >> 8) & 255) as f32 / 255.0,
        (value & 255) as f32 / 255.0,
    )
}

/// The text of the older windows and their buttons.
pub(crate) const TEXT: Color = rgb(0xB2EAFF);
/// The text of lists.
pub(crate) const TEXT_BRIGHT: Color = rgb(0xB0E8FD);
/// Headings, and the chosen row of a list.
pub(crate) const HEADING: Color = rgb(0xFFBB29);
/// Numbers that the player can change.
pub(crate) const VALUE: Color = rgb(0xF5C413);
pub(crate) const TITLE_BLUE: Color = rgb(0x21BDDF);
pub(crate) const MONEY: Color = rgb(0x69D88E);
pub(crate) const CAN_PAY: Color = rgb(0x63F578);
pub(crate) const CANNOT_PAY: Color = rgb(0xFF4E4E);
pub(crate) const DISABLED: Color = rgb(0x666666);
/// A row of a list that cannot be chosen.
pub(crate) const DISABLED_ROW: Color = rgb(0x224D6F);
/// The text of notched buttons.
const TEXT_BUTTON: Color = rgb(0xB5E3F0);
/// The text of dropdowns, and the same while one is pressed or disabled.
const TEXT_DROPDOWN: Color = rgb(0xAEF1FC);
/// On the bright picture of a large button that is selected.
const TEXT_BUTTON_LIT: Color = Color::srgba(0.0, 0.0, 0.0, 0.8);
const TEXT_TAB_SUB: Color = Color::srgba(1.0, 1.0, 1.0, 0.8);
const TEXT_TAB_SUB_DISABLED: Color = Color::srgba(0.6, 0.6, 0.6, 0.8);
const TEXT_TAB_BOTTOM_OVER: Color = rgb(0x71D9FF);
/// The letters of a selected tab, and the glow around them.
const TEXT_TAB_SELECTED: Color = rgb(0x001C27);
pub(super) const GLOW_TAB_SELECTED: Color = rgb(0x3EB6E2);
const TEXT_TAB_BOTTOM_DISABLED: Color = rgb(0x001C27);
const TEXT_TAB_OVER: Color = rgb(0x6DD1FF);
const TEXT_TAB_DISABLED: Color = Color::srgba(0.129, 0.741, 0.875, 0.3);
const TEXT_DROPDOWN_DOWN: Color = rgb(0x2D5263);

/// The sizes of texts, in design pixels.
pub(crate) const SIZE_BODY: f32 = 14.0;
pub(crate) const SIZE_HEADING: f32 = 16.0;
pub(crate) const SIZE_TITLE: f32 = 20.0;
pub(crate) const SIZE_SMALL: f32 = 12.0;

/// The colour of an item's name.
pub(crate) fn quality_colour(quality: Quality) -> Color {
    rgb(match quality {
        Quality::Cheap => 0x959494,
        Quality::Standard => 0xFFFFFF,
        Quality::Premium => 0x00FE00,
        Quality::Prototype => 0x1D8CFE,
        Quality::Artifact => 0xBF00FD,
        Quality::Legendary => 0xFFDF5E,
        Quality::Legacy => 0xEBCE5B,
        Quality::Mission => 0xF5F537,
        Quality::Currency => 0xEFBC55,
        Quality::Moddable => 0xDC5D00,
    })
}

/// The colour of a control's label. Selected tabs have black letters on a
/// bright picture. Without that picture (`dressed`) the letters stay light.
pub(crate) fn label_colour(part: Option<Part>, face: Face, dressed: bool) -> Color {
    let dark = face.selected && dressed;
    match part {
        Some(Part::ListRow | Part::ListRowWide) => {
            if face.disabled {
                DISABLED_ROW
            } else if face.selected {
                HEADING
            } else {
                TEXT_BRIGHT
            }
        }
        Some(Part::Dropdown | Part::DropdownRow) => {
            if face.disabled || (face.pointer == PointerState::Down && dressed) {
                TEXT_DROPDOWN_DOWN
            } else {
                TEXT_DROPDOWN
            }
        }
        // The selected small tab is nearly black, so its letters stay light.
        Some(Part::TabSub) if face.disabled => TEXT_TAB_SUB_DISABLED,
        Some(Part::TabSub) => TEXT_TAB_SUB,
        Some(Part::ButtonGreen) if dark => Color::BLACK,
        Some(Part::TabTop | Part::TabVendor | Part::TabBottom) if dark => TEXT_TAB_SELECTED,
        Some(Part::ButtonNotchedBig) if dark => TEXT_BUTTON_LIT,
        Some(Part::TabTop | Part::TabVendor) => {
            if face.disabled {
                TEXT_TAB_DISABLED
            } else if face.pointer == PointerState::Over {
                if part == Some(Part::TabTop) {
                    TEXT_DROPDOWN
                } else {
                    TEXT_TAB_OVER
                }
            } else {
                TITLE_BLUE
            }
        }
        Some(Part::TabBottom) => {
            if face.disabled {
                TEXT_TAB_BOTTOM_DISABLED
            } else if face.pointer == PointerState::Over || !dressed {
                TEXT_TAB_BOTTOM_OVER
            } else {
                DISABLED_ROW
            }
        }
        _ if face.disabled => DISABLED,
        Some(
            Part::ButtonNotched | Part::ButtonNotchedBig | Part::ButtonGold | Part::ButtonGreen,
        ) => TEXT_BUTTON,
        _ => TEXT,
    }
}
