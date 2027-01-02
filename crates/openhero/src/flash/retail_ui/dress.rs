//! Puts SWTOR's art behind interface nodes and keeps it in step with the state
//! of each control.

use bevy::prelude::*;
use bevy::sprite::{BorderRect, SliceScaleMode, TextureSlicer};
use bevy::ui::FocusPolicy;
use bevy::ui::widget::NodeImageMode;
use bevy::window::{PrimaryWindow, RequestRedraw};

use super::parts::{Art, Face, Group, Look, Part, PointerState, label_colour};
use super::sheet::{Cell, RetailSheets, Sheet, finest_for};

/// The art of a node. The node's size is that of the control itself. Glows
/// reach beyond it and do not change the layout.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[require(RetailDress)]
pub(crate) struct RetailPart {
    pub(crate) part: Part,
    pub(crate) look: Look,
    /// Logical pixels for each of the movie's pixels. The corners and the glow
    /// get this size.
    pub(crate) scale: f32,
}

impl RetailPart {
    pub(crate) fn new(part: Part, scale: f32) -> Self {
        Self {
            part,
            look: Look::Normal,
            scale,
        }
    }

    pub(crate) fn with_look(mut self, look: Look) -> Self {
        self.look = look;
        self
    }
}

/// The sounds of a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ControlSound {
    /// For windows that play their own sounds.
    #[default]
    None,
    Button,
    SmallButton,
    Tab,
    Dropdown,
}

/// A control that changes with the pointer.
#[derive(Component, Debug, Clone, PartialEq, Default)]
pub(crate) struct RetailControl {
    pub(crate) selected: bool,
    pub(crate) disabled: bool,
    /// Set by windows that find out themselves what the pointer is over.
    /// Otherwise the node's `Interaction` decides.
    pub(crate) pointer: Option<PointerState>,
    pub(crate) sound: ControlSound,
}

impl RetailControl {
    pub(crate) fn selected(selected: bool) -> Self {
        Self {
            selected,
            ..Default::default()
        }
    }

    pub(crate) fn disabled(disabled: bool) -> Self {
        Self {
            disabled,
            ..Default::default()
        }
    }

    pub(crate) fn with_sound(mut self, sound: ControlSound) -> Self {
        self.sound = sound;
        self
    }

    pub(super) fn face(&self, interaction: Option<&Interaction>) -> Face {
        let pointer = self.pointer.unwrap_or(match interaction {
            Some(Interaction::Pressed) => PointerState::Down,
            Some(Interaction::Hovered) => PointerState::Over,
            _ => PointerState::Up,
        });
        Face {
            selected: self.selected,
            disabled: self.disabled,
            // A disabled control does not answer to the pointer.
            pointer: if self.disabled {
                PointerState::Up
            } else {
                pointer
            },
        }
    }
}

/// Marks a text whose colour follows the state of the nearest node above it
/// with a [`RetailControl`].
#[derive(Component, Debug, Default)]
pub(crate) struct RetailLabel;

/// Marks the glow behind a tab's text. It shows while the tab is selected and
/// has its art.
#[derive(Component, Debug, Default)]
pub(super) struct RetailGlow;

/// Marks a child that always has the state of its parent's [`RetailControl`],
/// such as the box of a checkbox. It needs a `RetailControl` of its own.
#[derive(Component, Debug, Default)]
pub(crate) struct RetailFollows;

/// What a node inside a control from [`super::widgets`] is for.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RetailPiece {
    /// The text that the control shows.
    Text,
    /// The box of a checkbox or a radio button.
    Box,
    /// The track of a slider.
    Track,
    /// The knob of a slider or the thumb of a scroll bar.
    Knob,
    Left,
    Right,
    /// The full part of a progress bar.
    Fill,
}

/// The value of a slider from 0 to 1. A change moves its knob.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) struct RetailSlider(pub(crate) f32);

/// The place of a scroll bar's thumb. A change moves it.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) struct RetailScroll {
    /// How far the list is scrolled, from 0 to 1.
    pub(crate) at: f32,
    /// How much of the list fits into its window, from 0 to 1.
    pub(crate) shown: f32,
}

impl RetailScroll {
    /// A list that fits into its window.
    pub(crate) const FITS: Self = Self {
        at: 0.0,
        shown: 1.0,
    };

    /// The height of the thumb, as a part of the track. It is never so small
    /// that the mouse cannot take it.
    fn height(self) -> f32 {
        self.shown.clamp(0.05, 1.0)
    }

    /// Where the mouse takes hold of the thumb after a press at `y`, which goes
    /// from 0 to 1 down the track. A press beside the thumb takes it in the
    /// middle.
    pub(crate) fn hold(self, y: f32) -> f32 {
        let height = self.height();
        let on_thumb = y - self.at * (1.0 - height);
        if (0.0..=height).contains(&on_thumb) {
            on_thumb
        } else {
            height * 0.5
        }
    }

    /// How far the list is scrolled, from 0 to 1, with the mouse at `y`. It
    /// holds the thumb at `held`.
    pub(crate) fn dragged(self, held: f32, y: f32) -> f32 {
        let room = 1.0 - self.height();
        if room > 0.0 {
            ((y - held) / room).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// The thumb's upper edge and its height, in percent of the track.
    pub(super) fn thumb(&self) -> (f32, f32) {
        let height = self.height();
        (
            self.at.clamp(0.0, 1.0) * (1.0 - height) * 100.0,
            height * 100.0,
        )
    }
}

/// What a dressed node shows now.
#[derive(Component, Debug, Clone, PartialEq, Default)]
pub(crate) struct RetailDress {
    pub(super) art: Option<Entity>,
    part: Option<RetailPart>,
    cell: Option<Cell>,
    sheet: u32,
    face: Face,
}

/// The node with the picture. It is the first child of its owner.
#[derive(Component, Debug)]
pub(crate) struct RetailArt {
    owner: Entity,
}

/// A change from one picture to another. The old one lies over the new one.
#[derive(Component, Debug)]
pub(super) struct RetailFade {
    passed: f32,
    length: f32,
    old: Entity,
}

/// The nodes whose art was despawned, as by a window that despawns all children
/// of a control and spawns them again.
#[derive(Resource, Default)]
pub(super) struct LostArt(Vec<Entity>);

pub(super) fn note_lost_art(
    lost: On<Remove, RetailArt>,
    arts: Query<&RetailArt>,
    mut list: ResMut<LostArt>,
) {
    if let Ok(art) = arts.get(lost.entity) {
        list.0.push(art.owner);
    }
}

/// Hand the state of a control to the children that follow it.
pub(super) fn follow(
    changed: Query<
        (&Children, &RetailControl, Option<&Interaction>),
        (
            Without<RetailFollows>,
            Or<(
                Changed<RetailControl>,
                Changed<Interaction>,
                Changed<Children>,
            )>,
        ),
    >,
    mut followers: Query<&mut RetailControl, With<RetailFollows>>,
) {
    for (children, control, interaction) in &changed {
        let face = control.face(interaction);
        for child in children {
            if let Ok(mut follower) = followers.get_mut(*child) {
                follower.set_if_neq(RetailControl {
                    selected: face.selected,
                    disabled: face.disabled,
                    pointer: Some(face.pointer),
                    sound: ControlSound::None,
                });
            }
        }
    }
}

/// Move the knobs of sliders and the thumbs of scroll bars.
pub(super) fn place_knobs(
    sliders: Query<(Entity, &RetailSlider), Changed<RetailSlider>>,
    scrolls: Query<(Entity, &RetailScroll), Changed<RetailScroll>>,
    children: Query<&Children>,
    mut pieces: Query<(&RetailPiece, &mut Node)>,
) {
    let mut knob = |owner: Entity, set: &dyn Fn(&mut Node)| {
        for child in children.iter_descendants(owner) {
            if let Ok((RetailPiece::Knob, mut node)) = pieces.get_mut(child) {
                set(&mut node);
            }
        }
    };
    for (owner, slider) in &sliders {
        let left = Val::Percent(slider.0.clamp(0.0, 1.0) * 100.0);
        knob(owner, &|node| node.left = left);
    }
    for (owner, scroll) in &scrolls {
        let (top, height) = scroll.thumb();
        knob(owner, &|node| {
            node.top = Val::Percent(top);
            node.height = Val::Percent(height);
        });
    }
}

/// The art's node. An absolute child starts inside its parent's border, so the
/// border is added to the overhang.
pub(super) fn art_node(owner: &Node, art: &Art, scale: f32) -> Node {
    let border = |side: Val| match side {
        Val::Px(width) => width,
        _ => 0.0,
    };
    let scale = scale * art.zoom;
    let [left, top, right, bottom] = art.overhang();
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(-(border(owner.border.left) + left * scale)),
        top: Val::Px(-(border(owner.border.top) + top * scale)),
        right: Val::Px(-(border(owner.border.right) + right * scale)),
        bottom: Val::Px(-(border(owner.border.bottom) + bottom * scale)),
        ..default()
    }
}

fn picture(sheet: &Sheet, cell: &Cell, art: &Art, scale: f32) -> ImageNode {
    if cell.blank {
        // Bevy's default picture is fully clear.
        return ImageNode {
            image_mode: NodeImageMode::Stretch,
            ..default()
        };
    }
    let image_mode = if art.stretches_whole() {
        NodeImageMode::Stretch
    } else {
        let [left, top, right, bottom] = art.insets;
        NodeImageMode::Sliced(TextureSlicer {
            border: BorderRect {
                min_inset: Vec2::new(left, top) * sheet.step,
                max_inset: Vec2::new(right, bottom) * sheet.step,
            },
            center_scale_mode: SliceScaleMode::Stretch,
            sides_scale_mode: SliceScaleMode::Stretch,
            max_corner_scale: scale * art.zoom / sheet.step,
        })
    };
    ImageNode {
        image: sheet.image.clone(),
        rect: Some(cell.rect),
        image_mode,
        ..default()
    }
}

/// Play the sound of a change. Bevy buttons already have a rollover sound from
/// `bevy_button_rollover_sound`.
fn play(sound: ControlSound, before: Face, now: Face, has_rollover: bool) {
    use PointerState::{Down, Over, Up};
    if sound == ControlSound::None || now.disabled {
        return;
    }
    let event = match (before.pointer, now.pointer) {
        (Up, Over) if !has_rollover => "play_gui_interface_rollover",
        (Up | Over, Down) => match sound {
            ControlSound::None => return,
            ControlSound::Button => "play_gui_interface_buttonclick",
            ControlSound::SmallButton => "play_gui_interface_buttonclick_small",
            ControlSound::Tab => "play_gui_interface_windowtab",
            ControlSound::Dropdown => "play_gui_interface_dropdown",
        },
        (Down, Over) if sound == ControlSound::Button => "play_gui_interface_buttonrelease",
        _ => return,
    };
    crate::ui_sound::request(event);
}

type Changes = Or<(
    Changed<RetailPart>,
    Changed<RetailControl>,
    Changed<Interaction>,
    Changed<Node>,
)>;

/// Give every node that is new or changed its picture.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn dress(
    mut commands: Commands,
    mut sheets: ResMut<RetailSheets>,
    mut lost: ResMut<LostArt>,
    ui_scale: Option<Res<UiScale>>,
    window: Query<&Window, With<PrimaryWindow>>,
    changed: Query<Entity, (With<RetailPart>, Changes)>,
    resized: Query<(), Changed<RetailPart>>,
    all: Query<(Entity, &RetailPart)>,
    mut owners: Query<(
        &RetailPart,
        Option<&RetailControl>,
        Option<&Interaction>,
        Has<Button>,
        &Node,
        &mut RetailDress,
    )>,
    mut arts: Query<
        (&mut Node, &mut ImageNode, Option<&RetailFade>),
        (With<RetailArt>, Without<RetailPart>),
    >,
    mut seen: Local<([u32; 2], f32)>,
) {
    let numbers = [Group::Controls, Group::Frames]
        .map(|group| sheets.sheet(group).map_or(0, |sheet| sheet.number));
    let device =
        ui_scale.map_or(1.0, |scale| scale.0) * window.single().map_or(1.0, Window::scale_factor);
    let (new_sheet, new_scale) = (numbers != seen.0, device != seen.1);
    *seen = (numbers, device);

    let mut todo: Vec<Entity> = if new_sheet {
        all.iter().map(|(entity, _)| entity).collect()
    } else {
        changed.iter().collect()
    };
    // A minimized window has no height. It must not ask for a coarser sheet. A
    // test has no window.
    let height = window
        .single()
        .map_or(1080.0, |window| window.physical_height() as f32);
    if height > 0.0 && (new_scale || !resized.is_empty()) {
        // The largest control decides how fine the sheet is.
        let mut largest = [0.0f32; 2];
        for (_, part) in &all {
            let art = part.part.art(part.look);
            let scale = &mut largest[art.group as usize];
            *scale = scale.max(part.scale * art.zoom * device);
        }
        for group in [Group::Controls, Group::Frames] {
            if largest[group as usize] > 0.0 {
                sheets.bypass_change_detection().want(
                    group,
                    largest[group as usize],
                    finest_for(height),
                );
            }
        }
    }
    // A node can be in both lists, and it must not get two pictures.
    todo.append(&mut lost.0);
    todo.sort_unstable();
    todo.dedup();

    for entity in todo {
        let Ok((part, control, interaction, button, node, mut dress)) = owners.get_mut(entity)
        else {
            continue;
        };
        let face = control.map_or(Face::default(), |control| control.face(interaction));
        if let Some(control) = control
            && dress.face != face
        {
            let has_rollover = button && control.pointer.is_none();
            play(control.sound, dress.face, face, has_rollover);
        }
        let Some((sheet, cell)) = sheets.cell(part.part, part.look, face) else {
            // The node keeps its plain colours.
            if dress.face != face {
                dress.face = face;
            }
            continue;
        };
        let art = part.part.art(part.look);
        let place = art_node(node, &art, part.scale);
        let mut now = RetailDress {
            art: dress.art,
            part: Some(*part),
            cell: Some(cell),
            sheet: sheet.number,
            face,
        };
        if let Some(art_entity) = dress.art
            && let Ok((mut at, mut image, fade)) = arts.get_mut(art_entity)
        {
            if *at != place {
                *at = place;
            }
            let same_part = dress.part == now.part && dress.sheet == now.sheet;
            if !same_part || dress.cell != now.cell {
                if let Some(fade) = fade {
                    commands.entity(fade.old).try_despawn();
                    commands.entity(art_entity).try_remove::<RetailFade>();
                }
                let new = picture(sheet, &cell, &art, part.scale);
                let mut old = std::mem::replace(&mut *image, new);
                // SWTOR's newer controls play an animation when their state
                // changes. Fading from the last picture of the old state to
                // that of the new one, over the same time, is our stand-in for
                // it. The older controls change at once.
                if same_part && cell.fade > 0.0 {
                    image.color = Color::WHITE.with_alpha(0.0);
                    old.color = Color::WHITE;
                    let old = commands
                        .spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(0.0),
                                top: Val::Px(0.0),
                                right: Val::Px(0.0),
                                bottom: Val::Px(0.0),
                                ..default()
                            },
                            old,
                            FocusPolicy::Pass,
                            ChildOf(art_entity),
                        ))
                        .id();
                    commands.entity(art_entity).try_insert(RetailFade {
                        passed: 0.0,
                        length: cell.fade,
                        old,
                    });
                }
            }
        } else {
            let art_entity = commands
                .spawn((
                    RetailArt { owner: entity },
                    place,
                    picture(sheet, &cell, &art, part.scale),
                    FocusPolicy::Pass,
                ))
                .id();
            now.art = Some(art_entity);
            commands.queue(move |world: &mut World| {
                if let Ok(mut owner) = world.get_entity_mut(entity) {
                    owner.insert_child(0, art_entity);
                } else if let Ok(art) = world.get_entity_mut(art_entity) {
                    art.despawn();
                }
            });
        }
        dress.set_if_neq(now);
    }
}

/// Move the changes of pictures on.
pub(super) fn run_fades(
    mut commands: Commands,
    time: Res<Time>,
    mut fades: Query<(Entity, &mut RetailFade, &mut ImageNode), With<RetailArt>>,
    mut others: Query<&mut ImageNode, Without<RetailArt>>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (entity, mut fade, mut image) in &mut fades {
        fade.passed += time.delta_secs();
        let done = (fade.passed / fade.length).clamp(0.0, 1.0);
        // The new picture comes faster than the old one goes, so that the
        // window behind them hardly shows through.
        image.color = Color::WHITE.with_alpha(1.0 - (1.0 - done) * (1.0 - done));
        if let Ok(mut old) = others.get_mut(fade.old) {
            old.color = Color::WHITE.with_alpha(1.0 - done);
        }
        if done >= 1.0 {
            commands.entity(fade.old).try_despawn();
            commands.entity(entity).try_remove::<RetailFade>();
        }
        redraw.write(RequestRedraw);
    }
}

/// Take the plain colours away from nodes that have their art.
#[allow(clippy::type_complexity)]
pub(super) fn clear_fallbacks(
    mut nodes: Query<
        (
            &RetailDress,
            Option<&mut BackgroundColor>,
            Option<&mut BorderColor>,
            Option<&mut BackgroundGradient>,
            Option<&mut BorderGradient>,
            Option<&mut BoxShadow>,
        ),
        Or<(
            Changed<RetailDress>,
            Changed<BackgroundColor>,
            Changed<BorderColor>,
            Changed<BackgroundGradient>,
            Changed<BorderGradient>,
            Changed<BoxShadow>,
        )>,
    >,
) {
    for (dress, back, border, back_gradient, border_gradient, shadow) in &mut nodes {
        if dress.art.is_none() {
            continue;
        }
        if let Some(mut back) = back {
            back.set_if_neq(BackgroundColor(Color::NONE));
        }
        if let Some(mut border) = border {
            border.set_if_neq(BorderColor::all(Color::NONE));
        }
        if let Some(mut gradient) = back_gradient
            && !gradient.0.is_empty()
        {
            gradient.0.clear();
        }
        if let Some(mut gradient) = border_gradient
            && !gradient.0.is_empty()
        {
            gradient.0.clear();
        }
        if let Some(mut shadow) = shadow
            && !shadow.0.is_empty()
        {
            shadow.0.clear();
        }
    }
}

/// Colour the labels of controls that are new or changed.
#[allow(clippy::type_complexity)]
pub(super) fn colour_labels(
    changed: Query<
        Entity,
        (
            With<RetailControl>,
            Or<(
                Changed<RetailControl>,
                Changed<Interaction>,
                Changed<RetailPart>,
                Changed<RetailDress>,
            )>,
        ),
    >,
    added: Query<Entity, Or<(Added<RetailLabel>, Added<RetailGlow>)>>,
    controls: Query<(
        &RetailControl,
        Option<&Interaction>,
        Option<&RetailPart>,
        Option<&RetailDress>,
    )>,
    children: Query<&Children>,
    parents: Query<&ChildOf>,
    mut labels: Query<&mut TextColor, With<RetailLabel>>,
    mut glows: Query<&mut Visibility, With<RetailGlow>>,
) {
    let colour = |owner: Entity| {
        let (control, interaction, part, dress) = controls.get(owner).ok()?;
        let dressed = dress.is_some_and(|dress| dress.art.is_some());
        let part = part.map(|part| part.part);
        let face = control.face(interaction);
        let glow = if dressed && face.selected {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        Some((label_colour(part, face, dressed), glow))
    };
    for owner in &changed {
        let Some((colour, glow)) = colour(owner) else {
            continue;
        };
        let mut open = vec![owner];
        while let Some(at) = open.pop() {
            if let Ok(mut label) = labels.get_mut(at) {
                label.set_if_neq(TextColor(colour));
            }
            if let Ok(mut shown) = glows.get_mut(at) {
                shown.set_if_neq(glow);
            }
            if let Ok(inside) = children.get(at) {
                // A control inside this one colours its own labels.
                open.extend(inside.iter().filter(|child| !controls.contains(*child)));
            }
        }
    }
    for entity in &added {
        let owner = std::iter::once(entity)
            .chain(parents.iter_ancestors(entity))
            .find(|above| controls.contains(*above));
        let Some((colour, glow)) = owner.and_then(colour) else {
            continue;
        };
        if let Ok(mut label) = labels.get_mut(entity) {
            label.set_if_neq(TextColor(colour));
        }
        if let Ok(mut shown) = glows.get_mut(entity) {
            shown.set_if_neq(glow);
        }
    }
}
