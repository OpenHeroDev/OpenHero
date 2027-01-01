//! The ability wheel: a ring of the player's hotbar abilities and items that
//! shows while its key is held. The pointer lights an entry, and letting go
//! chooses it. An entry can hold several items of one kind, which stand on a
//! rim outside it.
//!
//! This is only the logic. It counts entries and items, and does not know
//! what they are. Lengths are fractions of the screen's height, measured from
//! the wheel's middle, with x to the right and y down. Angles are in degrees
//! clockwise from straight up.

/// The most entries the ring shows at once. A longer list turns the ring.
pub const RING_SHOWN: usize = 28;
/// The most items the rim shows at once.
pub const RIM_SHOWN: usize = 7;
/// The side of an entry or a rim item at scale 1.
pub const ENTRY_SIZE: f32 = 0.056;
/// The scale of the lit entry and of the rim item that letting go uses.
pub const LIT_SCALE: f32 = 1.2;
/// How far apart two neighbours stand, from middle to middle.
const SPACING: f32 = 0.064;
/// The extra room between two groups, as a share of [`SPACING`].
const GROUP_GAP: f32 = 0.7;
/// The ring's smallest radius. A ring of many entries is larger.
const MIN_RADIUS: f32 = 0.15;
/// The pointer lights an entry from this length on.
pub const DEAD_IN: f32 = 0.08;
/// A lit entry stays lit until the pointer is shorter than this.
pub const DEAD_OUT: f32 = 0.07;
/// How far outside the ring the rim's items stand.
const RIM_BEYOND: f32 = 0.10;
/// How far outside the ring the pointer reaches the rim.
const RIM_IN: f32 = 0.06;
/// The pointer leaves the rim when it is less than this far outside the ring.
const RIM_OUT: f32 = 0.04;
/// How far past the rim's items the pointer can go.
const PAST_RIM: f32 = 0.04;
/// How many degrees nearer another entry has to be than the lit one before it
/// takes over. A crowded ring uses a quarter of its own step instead.
const KEEP_DEG: f32 = 6.0;
/// How many items past the end of the rim the pointer can turn before the lit
/// entry lets go.
const PAST_END: f32 = 1.5;
/// How far from the chosen rim item, in items, the pointer has to be before
/// another one takes over.
const KEEP_ITEM: f32 = 0.65;
/// A stick pushed less than this counts as let go.
pub const STICK_CENTRE: f32 = 0.35;
/// How long a stick that was let go still keeps the entry lit, in seconds.
/// The player's thumb often leaves the stick just before the wheel's key.
pub const STICK_REST_SECS: f32 = 0.15;

/// The wheel's state. The client opens it, moves the pointer and lets go. The
/// drawing code sets the entries, draws [`Wheel::ring`] and takes `chosen`.
#[derive(Debug, Clone, Default)]
pub struct Wheel {
    pub open: bool,
    /// Where the pointer is.
    pub pointer: [f32; 2],
    /// The lit entry, by its index in the whole list.
    pub lit: Option<usize>,
    /// The item of the lit entry that letting go uses. `None` for an entry
    /// that holds no items.
    pub rim: Option<usize>,
    /// The entry at the top of the ring. It is 0 unless the ring turned.
    pub first: usize,
    /// How many entries each group has.
    pub groups: Vec<usize>,
    /// How many items each entry holds. An ability holds 0.
    pub rims: Vec<usize>,
    /// What the player let go on: the entry, and its item if it holds any.
    /// Whoever uses it takes it out.
    pub chosen: Option<(usize, Option<usize>)>,
    /// The lit entry stays lit when a stick at rest puts the pointer back in
    /// the middle. Opening or closing the wheel switches this off.
    pub stays_lit: bool,
    /// The pointer is out on the rim.
    on_rim: bool,
    /// The first item the rim shows.
    rim_first: usize,
    /// Where the stick reached the rim, and the item chosen there.
    anchor: Option<(f32, usize)>,
    /// The stick moved the pointer last, not the mouse.
    by_stick: bool,
    /// The stick is pushed now.
    pushed: bool,
    /// Seconds since the stick was let go.
    rested: f32,
}

/// One entry or rim item to draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// The entry's index in the whole list, or the item's index in its entry.
    pub index: usize,
    /// Its middle, from the wheel's middle.
    pub centre: [f32; 2],
    /// What to multiply [`ENTRY_SIZE`] by.
    pub scale: f32,
    pub lit: bool,
}

/// What the wheel shows now.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ring {
    /// From the wheel's middle to each entry's middle.
    pub radius: f32,
    pub entries: Vec<Place>,
    /// The lit entry's items, if it holds two or more.
    pub rim: Vec<Place>,
    /// There are more entries than the ring shows, so scrolling turns it.
    pub turns: bool,
}

/// The ring's radius and the angle of each place on it.
struct Shape {
    radius: f32,
    angles: Vec<f32>,
}

impl Shape {
    fn rim_radius(&self) -> f32 {
        self.radius + RIM_BEYOND
    }

    /// The angle between two rim items.
    fn rim_step(&self) -> f32 {
        (SPACING / self.rim_radius()).to_degrees()
    }

    /// The place nearest to `toward`. The place `kept` stays the answer until
    /// another is clearly nearer, so the light does not flicker between two.
    fn nearest(&self, toward: f32, kept: Option<usize>) -> Option<usize> {
        let far = |place: usize| apart(toward, self.angles[place]).abs();
        let near = (0..self.angles.len()).min_by(|a, b| far(*a).total_cmp(&far(*b)))?;
        let margin = KEEP_DEG.min(90.0 / self.angles.len() as f32);
        Some(
            kept.filter(|k| far(*k) - far(near) <= margin)
                .unwrap_or(near),
        )
    }
}

/// How far angle `a` is from angle `b`, from -180 to 180.
fn apart(a: f32, b: f32) -> f32 {
    (a - b + 180.0).rem_euclid(360.0) - 180.0
}

fn bearing([x, y]: [f32; 2]) -> f32 {
    x.atan2(-y).to_degrees()
}

fn at(angle: f32, radius: f32) -> [f32; 2] {
    let (s, c) = angle.to_radians().sin_cos();
    [radius * s, -radius * c]
}

fn length([x, y]: [f32; 2]) -> f32 {
    (x * x + y * y).sqrt()
}

impl Wheel {
    /// Opens the wheel with the pointer in the middle and nothing lit.
    pub fn open(&mut self) {
        self.reset();
        self.open = true;
    }

    /// Closes the wheel. The lit choice goes to `chosen`, and with nothing
    /// lit there is no new choice.
    pub fn release(&mut self) {
        if !self.open {
            return;
        }
        if let Some(entry) = self.lit {
            self.chosen = Some((entry, self.rim));
        }
        self.reset();
    }

    /// Closes the wheel and uses nothing, not even a choice that nobody took
    /// yet.
    pub fn cancel(&mut self) {
        self.reset();
        self.chosen = None;
    }

    /// Back to a closed wheel. The entries and `chosen` stay.
    fn reset(&mut self) {
        *self = Wheel {
            groups: std::mem::take(&mut self.groups),
            rims: std::mem::take(&mut self.rims),
            chosen: self.chosen.take(),
            ..Wheel::default()
        };
    }

    /// Sets how many entries each group has and how many items each entry
    /// holds. It can be called every frame. When the numbers change while the
    /// wheel is open, the pointer lights what now stands under it.
    pub fn set_entries(&mut self, groups: Vec<usize>, rims: Vec<usize>) {
        if self.groups == groups && self.rims == rims {
            return;
        }
        self.groups = groups;
        self.rims = rims;
        let total = self.total();
        self.first = if total > RING_SHOWN {
            self.first % total
        } else {
            0
        };
        if self.lit.is_some_and(|entry| self.place_of(entry).is_none()) {
            self.light(None);
        }
        let items = self.items();
        self.rim = items
            .checked_sub(1)
            .map(|last| self.rim.unwrap_or(0).min(last));
        self.anchor = None;
        self.show_rim_item();
        if self.open {
            self.aim();
        }
    }

    /// Moves the pointer by the mouse's motion.
    pub fn point(&mut self, dx: f32, dy: f32) {
        let moves = dx.is_finite() && dy.is_finite() && (dx, dy) != (0.0, 0.0);
        if !self.open || !moves {
            return;
        }
        let reach = self.shape().rim_radius() + PAST_RIM;
        let to = [self.pointer[0] + dx, self.pointer[1] + dy];
        let shrink = reach / length(to).max(reach);
        self.pointer = to.map(|v| v * shrink);
        self.by_stick = false;
        self.pushed = false;
        self.anchor = None;
        self.aim();
    }

    /// Puts the pointer where the stick is, y down. A full push reaches the
    /// rim. Call it every frame, also with a stick at rest, and call
    /// [`Wheel::tick`] too.
    pub fn stick(&mut self, x: f32, y: f32) {
        if !self.open {
            return;
        }
        let push = length([x, y]);
        self.pushed = push.is_finite() && push >= STICK_CENTRE;
        if !self.pushed {
            return;
        }
        self.by_stick = true;
        self.rested = 0.0;
        let scale = self.shape().rim_radius() / push.max(1.0);
        self.pointer = [x * scale, y * scale];
        self.aim();
    }

    /// Passes `dt` seconds of real time. A stick at rest for
    /// [`STICK_REST_SECS`] puts the pointer back in the middle.
    pub fn tick(&mut self, dt: f32) {
        self.tick_for(dt, STICK_REST_SECS);
    }

    /// Does the same as [`Wheel::tick`], but the stick has to be at rest for
    /// `rest` seconds. With 0 the pointer goes back at once.
    pub fn tick_for(&mut self, dt: f32, rest: f32) {
        if !self.open || !self.by_stick || self.pushed {
            return;
        }
        self.rested += dt;
        if self.rested >= rest {
            self.by_stick = false;
            self.pointer = [0.0; 2];
            if !self.stays_lit {
                self.aim();
            }
        }
    }

    /// Lights an entry that the ring shows, with the pointer in the middle. It
    /// stays lit until the pointer moves.
    pub fn choose(&mut self, entry: usize) {
        if !self.open || self.place_of(entry).is_none() {
            return;
        }
        self.pointer = [0.0; 2];
        self.by_stick = false;
        self.pushed = false;
        self.light(Some(entry));
    }

    /// The mouse wheel. It steps through the lit entry's items if it holds
    /// two or more, and turns a ring that does not show every entry.
    pub fn scroll(&mut self, steps: i32) {
        if !self.open || steps == 0 {
            return;
        }
        let stepped = |from: usize, count: usize| {
            (from as i64 + i64::from(steps)).rem_euclid(count as i64) as usize
        };
        let (items, total) = (self.items(), self.total());
        if items >= 2 {
            let item = stepped(self.rim.unwrap_or(0), items);
            self.rim = Some(item);
            // The stick counts on from here.
            self.anchor = self.anchor.map(|_| (bearing(self.pointer), item));
            self.show_rim_item();
        } else if total > RING_SHOWN {
            let place = self.lit.and_then(|entry| self.place_of(entry));
            self.first = stepped(self.first, total);
            // The pointer has not moved, so the same place stays lit.
            self.light(place.map(|place| self.entry_at(place)));
        }
    }

    /// Where everything stands now.
    pub fn ring(&self) -> Ring {
        let shape = self.shape();
        let place = |index, angle, radius, lit| Place {
            index,
            centre: at(angle, radius),
            scale: if lit { LIT_SCALE } else { 1.0 },
            lit,
        };
        let entries = shape
            .angles
            .iter()
            .enumerate()
            .map(|(i, angle)| {
                let entry = self.entry_at(i);
                place(entry, *angle, shape.radius, self.lit == Some(entry))
            })
            .collect();
        let items = self.items();
        let lit = self.lit.and_then(|entry| self.place_of(entry));
        let rim = match lit {
            Some(lit) if items >= 2 => {
                let shown = items.min(RIM_SHOWN);
                (0..shown)
                    .map(|i| {
                        let item = self.rim_first + i;
                        let angle =
                            shape.angles[lit] + (i as f32 - middle_of(shown)) * shape.rim_step();
                        place(item, angle, shape.rim_radius(), self.rim == Some(item))
                    })
                    .collect()
            }
            _ => vec![],
        };
        Ring {
            radius: shape.radius,
            entries,
            rim,
            turns: self.total() > RING_SHOWN,
        }
    }

    fn total(&self) -> usize {
        self.groups.iter().sum()
    }

    /// How many items the lit entry holds.
    fn items(&self) -> usize {
        self.lit
            .and_then(|entry| self.rims.get(entry))
            .copied()
            .unwrap_or(0)
    }

    /// The entry at a place of the ring. The list must not be empty.
    fn entry_at(&self, place: usize) -> usize {
        (self.first + place) % self.total()
    }

    /// The place of an entry on the ring, if the ring shows it.
    fn place_of(&self, entry: usize) -> Option<usize> {
        let total = self.total();
        if entry >= total {
            return None;
        }
        let place = (entry + total - self.first) % total;
        (place < RING_SHOWN).then_some(place)
    }

    fn group_of(&self, entry: usize) -> usize {
        let mut end = 0;
        self.groups
            .iter()
            .position(|count| {
                end += count;
                entry < end
            })
            .unwrap_or(self.groups.len())
    }

    /// The first place is at the top, and the others follow clockwise with a
    /// gap where the group changes.
    fn shape(&self) -> Shape {
        let shown = self.total().min(RING_SHOWN);
        let groups: Vec<usize> = (0..shown)
            .map(|place| self.group_of(self.entry_at(place)))
            .collect();
        let mut steps = Vec::with_capacity(shown);
        let mut along = 0.0_f32;
        for (place, group) in groups.iter().enumerate() {
            steps.push(along);
            let gap = *group != groups[(place + 1) % shown];
            along += if gap { 1.0 + GROUP_GAP } else { 1.0 };
        }
        Shape {
            radius: (along * SPACING / std::f32::consts::TAU).max(MIN_RADIUS),
            angles: steps.iter().map(|s| s * 360.0 / along).collect(),
        }
    }

    /// Lights another entry, or none. Its first item is chosen.
    fn light(&mut self, entry: Option<usize>) {
        self.lit = entry;
        self.rim = (self.items() > 0).then_some(0);
        self.rim_first = 0;
        self.on_rim = false;
        self.anchor = None;
    }

    /// Lights what the pointer is on.
    fn aim(&mut self) {
        let shape = self.shape();
        let long = length(self.pointer);
        let lit = self.lit.and_then(|entry| self.place_of(entry));
        let dead = if lit.is_some() { DEAD_OUT } else { DEAD_IN };
        let toward = bearing(self.pointer);
        let near = shape.nearest(toward, lit).filter(|_| long >= dead);
        let Some(near) = near else {
            self.light(None);
            return;
        };
        let edge = shape.radius + if self.on_rim { RIM_OUT } else { RIM_IN };
        if let Some(lit) = lit
            && self.items() >= 2
            && long >= edge
        {
            let item = self.item_toward(&shape, shape.angles[lit], toward);
            let past = item < -PAST_END || item > (self.items() - 1) as f32 + PAST_END;
            // The rim can be wider than the entry's share of the ring, so the
            // entry stays lit until the pointer is clearly past its items.
            if near == lit || !past {
                self.on_rim = true;
                self.choose_on_rim(item, toward);
                return;
            }
        }
        self.on_rim = false;
        self.anchor = None;
        let entry = self.entry_at(near);
        if self.lit != Some(entry) {
            self.light(Some(entry));
        }
    }

    /// Which rim item the pointer is on, as a number that can lie between two
    /// items or past the last. The mouse is on the item it points at. The
    /// stick starts on the item already chosen, so that a quick push to the
    /// edge does not change it, and turning it goes on from there.
    fn item_toward(&self, shape: &Shape, entry_angle: f32, toward: f32) -> f32 {
        let step = shape.rim_step();
        if self.by_stick {
            return match self.anchor {
                Some((from, item)) => item as f32 + apart(toward, from) / step,
                None => self.rim.unwrap_or(0) as f32,
            };
        }
        let shown = self.items().min(RIM_SHOWN);
        self.rim_first as f32 + middle_of(shown) + apart(toward, entry_angle) / step
    }

    fn choose_on_rim(&mut self, item: f32, toward: f32) {
        let items = self.items();
        let chosen = self.rim.unwrap_or(0);
        if self.by_stick && self.anchor.is_none() {
            self.anchor = Some((toward, chosen));
        }
        if (item - chosen as f32).abs() <= KEEP_ITEM {
            return;
        }
        // The mouse can only point at the items that show.
        let (low, high) = if self.by_stick {
            (0, items - 1)
        } else {
            (self.rim_first, self.rim_first + items.min(RIM_SHOWN) - 1)
        };
        self.rim = Some(item.round().clamp(low as f32, high as f32) as usize);
        self.show_rim_item();
    }

    /// Moves the rim just far enough to show the chosen item.
    fn show_rim_item(&mut self) {
        let items = self.items();
        if items == 0 {
            self.rim_first = 0;
            return;
        }
        let shown = items.min(RIM_SHOWN);
        let chosen = self.rim.unwrap_or(0);
        self.rim_first = self
            .rim_first
            .clamp((chosen + 1).saturating_sub(shown), chosen)
            .min(items - shown);
    }
}

/// The middle of `shown` items in a row, as a place among them.
fn middle_of(shown: usize) -> f32 {
    (shown as f32 - 1.0) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An open wheel of these groups, whose entries hold these items.
    fn wheel(groups: &[usize], rims: &[(usize, usize)]) -> Wheel {
        let mut held = vec![0; groups.iter().sum()];
        for (entry, items) in rims {
            held[*entry] = *items;
        }
        let mut w = Wheel::default();
        w.set_entries(groups.to_vec(), held);
        w.open();
        w
    }

    /// Moves the mouse's pointer to `angle` and `radius`.
    fn point_to(w: &mut Wheel, angle: f32, radius: f32) {
        let to = at(angle, radius);
        let [x, y] = w.pointer;
        w.point(to[0] - x, to[1] - y);
    }

    /// The angle of an entry the ring shows.
    fn angle_of(w: &Wheel, entry: usize) -> f32 {
        let ring = w.ring();
        let place = ring.entries.iter().find(|p| p.index == entry).unwrap();
        bearing(place.centre)
    }

    fn assert_near(a: [f32; 2], b: [f32; 2]) {
        assert!(length([a[0] - b[0], a[1] - b[1]]) < 1e-4, "{a:?} {b:?}");
    }

    #[test]
    fn the_ring_goes_clockwise_from_the_top_with_gaps_between_groups() {
        let ring = wheel(&[4], &[]).ring();
        for (place, to) in ring.entries.iter().zip([0.0, 90.0, 180.0, 270.0]) {
            assert_near(place.centre, at(to, MIN_RADIUS));
            assert_eq!(place.scale, 1.0);
        }
        assert!(
            ring.entries[1].centre[0] > 0.0,
            "the second is at the right"
        );
        assert!(ring.entries[0].centre[1] < 0.0, "the first is at the top");

        let w = wheel(&[2, 2], &[]);
        let inside = angle_of(&w, 1) - angle_of(&w, 0);
        let across = apart(angle_of(&w, 2), angle_of(&w, 1));
        assert!((across / inside - (1.0 + GROUP_GAP)).abs() < 1e-3);
        // An empty group changes nothing.
        assert_eq!(wheel(&[2, 0, 2], &[]).ring(), w.ring());
    }

    #[test]
    fn a_full_ring_fits_the_screen_without_overlap() {
        let mut w = wheel(&[12, 10, 6], &[(0, 9)]);
        let ring = w.ring();
        assert_eq!(ring.entries.len(), RING_SHOWN);
        assert!(!ring.turns);
        for pair in ring.entries.windows(2) {
            let ([ax, ay], [bx, by]) = (pair[0].centre, pair[1].centre);
            assert!(length([ax - bx, ay - by]) >= ENTRY_SIZE);
        }
        point_to(&mut w, 0.0, 0.1);
        let ring = w.ring();
        assert_eq!(ring.rim.len(), RIM_SHOWN);
        for p in ring.rim {
            assert!(p.centre[1].abs() + ENTRY_SIZE * LIT_SCALE / 2.0 <= 0.5);
        }
    }

    #[test]
    fn letting_go_uses_what_is_lit_and_the_middle_uses_nothing() {
        let mut w = wheel(&[4], &[]);
        point_to(&mut w, 90.0, 0.05);
        assert_eq!(w.lit, None);
        w.release();
        assert!(!w.open);
        assert_eq!(w.chosen, None);

        w.open();
        point_to(&mut w, 90.0, 0.12);
        assert_eq!(w.lit, Some(1));
        let lit: Vec<_> = w.ring().entries.into_iter().filter(|p| p.lit).collect();
        assert_eq!((lit.len(), lit[0].index, lit[0].scale), (1, 1, LIT_SCALE));
        w.release();
        assert_eq!(w.chosen.take(), Some((1, None)));
        assert_eq!((w.lit, w.pointer), (None, [0.0; 2]));
        // A second release does nothing.
        w.release();
        assert_eq!(w.chosen, None);
    }

    #[test]
    fn the_dead_zone_is_smaller_on_the_way_in() {
        let mut w = wheel(&[4], &[]);
        point_to(&mut w, 0.0, 0.075);
        assert_eq!(w.lit, None);
        point_to(&mut w, 0.0, 0.085);
        assert_eq!(w.lit, Some(0));
        point_to(&mut w, 0.0, 0.075);
        assert_eq!(w.lit, Some(0));
        point_to(&mut w, 0.0, 0.065);
        assert_eq!(w.lit, None);
    }

    #[test]
    fn the_light_does_not_flicker_between_neighbours() {
        let mut w = wheel(&[4], &[]);
        point_to(&mut w, 0.0, 0.12);
        // Halfway is 45 degrees.
        point_to(&mut w, 47.0, 0.12);
        assert_eq!(w.lit, Some(0));
        point_to(&mut w, 50.0, 0.12);
        assert_eq!(w.lit, Some(1));
        point_to(&mut w, 43.0, 0.12);
        assert_eq!(w.lit, Some(1));
    }

    #[test]
    fn cancelling_uses_nothing() {
        let mut w = wheel(&[4], &[]);
        point_to(&mut w, 0.0, 0.12);
        w.cancel();
        assert!(!w.open && w.lit.is_none() && w.chosen.is_none());
        // A closed wheel ignores the mouse and the stick.
        w.point(0.2, 0.0);
        w.stick(1.0, 0.0);
        w.scroll(1);
        assert_eq!((w.lit, w.pointer), (None, [0.0; 2]));
        // A choice that nobody took yet goes too.
        w.open();
        point_to(&mut w, 0.0, 0.12);
        w.release();
        w.cancel();
        assert_eq!(w.chosen, None);
        assert_eq!(w.groups, [4], "the entries stay");
    }

    #[test]
    fn the_mouse_picks_an_item_on_the_rim() {
        let mut w = wheel(&[4, 1], &[(1, 3), (4, 1)]);
        let angle = angle_of(&w, 1);
        point_to(&mut w, angle, 0.12);
        assert_eq!((w.lit, w.rim), (Some(1), Some(0)));
        let rim = w.ring().rim;
        assert_eq!(rim.len(), 3);
        assert!(rim[0].lit && !rim[1].lit);
        // Each item is chosen by pointing at it.
        for item in [2, 0, 1] {
            let [x, y] = rim[item].centre;
            w.point(x - w.pointer[0], y - w.pointer[1]);
            assert_eq!((w.lit, w.rim), (Some(1), Some(item)));
        }
        // Back on the ring the item stays chosen.
        point_to(&mut w, angle, 0.12);
        assert_eq!((w.lit, w.rim), (Some(1), Some(1)));
        w.release();
        assert_eq!(w.chosen, Some((1, Some(1))));
        // An entry of one item names it and has no rim.
        w.open();
        let angle = angle_of(&w, 4);
        point_to(&mut w, angle, 0.12);
        assert_eq!((w.lit, w.rim), (Some(4), Some(0)));
        assert!(w.ring().rim.is_empty());
    }

    #[test]
    fn turning_past_the_rims_end_lights_the_next_entry() {
        let mut w = wheel(&[4], &[(0, 2)]);
        let out = MIN_RADIUS + RIM_BEYOND;
        point_to(&mut w, 0.0, 0.12);
        point_to(&mut w, 20.0, out);
        assert_eq!((w.lit, w.rim), (Some(0), Some(1)));
        point_to(&mut w, 80.0, out);
        assert_eq!((w.lit, w.rim), (Some(1), None));
    }

    #[test]
    fn a_flick_of_the_stick_keeps_the_first_item_and_turning_moves_on() {
        let mut w = wheel(&[4], &[(1, 4)]);
        let push = |w: &mut Wheel, angle: f32| {
            let [x, y] = at(angle, 1.0);
            w.stick(x, y);
        };
        for _ in 0..3 {
            push(&mut w, 100.0);
            assert_eq!((w.lit, w.rim), (Some(1), Some(0)));
        }
        let step = w.shape().rim_step();
        push(&mut w, 100.0 + step);
        assert_eq!(w.rim, Some(1));
        push(&mut w, 100.0 + step * 1.4);
        assert_eq!(w.rim, Some(1), "a trembling stick changes nothing");
        push(&mut w, 100.0 + step * 2.0);
        assert_eq!(w.rim, Some(2));
        // The mouse wheel steps on, and the stick held still keeps that.
        w.scroll(1);
        push(&mut w, 100.0 + step * 2.0);
        assert_eq!(w.rim, Some(3));
    }

    #[test]
    fn a_stick_let_go_keeps_its_entry_for_a_moment() {
        let mut w = wheel(&[4], &[]);
        w.stick(0.2, 0.0);
        assert_eq!(w.lit, None, "a small push is the middle");
        w.stick(0.6, 0.0);
        assert_eq!(w.lit, Some(1));
        w.stick(0.0, 0.0);
        w.tick(STICK_REST_SECS / 2.0);
        assert_eq!(w.lit, Some(1));
        w.tick(STICK_REST_SECS);
        assert_eq!((w.lit, w.pointer), (None, [0.0; 2]));
        // Another caller can choose the time, also none at all.
        w.stick(0.6, 0.0);
        w.stick(0.0, 0.0);
        w.tick_for(STICK_REST_SECS, STICK_REST_SECS * 2.0);
        assert_eq!(w.lit, Some(1));
        w.stick(0.6, 0.0);
        w.stick(0.0, 0.0);
        w.tick_for(0.001, 0.0);
        assert_eq!((w.lit, w.pointer), (None, [0.0; 2]));
        // A stick at rest leaves the mouse's pointer alone.
        point_to(&mut w, 180.0, 0.12);
        w.stick(0.0, 0.0);
        w.tick(10.0);
        assert_eq!(w.lit, Some(2));
    }

    #[test]
    fn a_wheel_can_keep_its_entry_lit_with_the_pointer_in_the_middle() {
        let mut w = Wheel::default();
        w.set_entries(vec![12], vec![0; 12]);
        w.open();
        w.stays_lit = true;
        w.stick(1.0, 0.0);
        let lit = w.lit;
        assert!(lit.is_some());
        w.stick(0.0, 0.0);
        w.tick(STICK_REST_SECS);
        assert_eq!((w.pointer, w.lit), ([0.0; 2], lit));
        // A step to another entry does not move the pointer either.
        w.choose(7);
        w.tick(10.0);
        assert_eq!((w.pointer, w.lit), ([0.0; 2], Some(7)));
        // The ring does not have this one.
        w.choose(12);
        assert_eq!(w.lit, Some(7));
        // The stick and the mouse take over from there.
        w.stick(1.0, 0.0);
        assert_eq!(w.lit, lit);
        w.choose(7);
        w.point(0.01, 0.0);
        assert_eq!(w.lit, None);
        w.release();
        w.open();
        assert!(!w.stays_lit);
    }

    #[test]
    fn scrolling_steps_through_items_and_turns_a_long_ring() {
        let mut w = wheel(&[4], &[(0, 9)]);
        point_to(&mut w, 0.0, 0.12);
        w.scroll(-1);
        assert_eq!(w.rim, Some(8));
        let rim = w.ring().rim;
        assert!(rim.iter().any(|p| p.index == 8 && p.lit));
        assert_eq!(rim.len(), RIM_SHOWN);
        w.scroll(1);
        assert_eq!(w.rim, Some(0));
        assert_eq!(w.ring().rim[0].index, 0);

        let mut w = wheel(&[20, 20], &[]);
        assert!(w.ring().turns);
        let angle = angle_of(&w, 3);
        point_to(&mut w, angle, 0.12);
        w.scroll(2);
        assert_eq!((w.first, w.lit), (2, Some(5)));
        w.scroll(-3);
        assert_eq!((w.first, w.lit), (39, Some(2)));
        let ring = w.ring();
        assert_eq!(ring.entries.len(), RING_SHOWN);
        assert_eq!((ring.entries[0].index, ring.entries[1].index), (39, 0));
        // A ring that shows everything does not turn.
        let mut w = wheel(&[5], &[]);
        w.scroll(1);
        assert_eq!(w.first, 0);
    }

    /// Everything the wheel names has to exist.
    fn assert_valid(w: &Wheel) {
        let total: usize = w.groups.iter().sum();
        let ring = w.ring();
        assert_eq!(ring.entries.len(), total.min(RING_SHOWN));
        assert!(w.first == 0 || w.first < total);
        let Some(lit) = w.lit else {
            assert!(w.rim.is_none() && ring.rim.is_empty());
            return;
        };
        assert!(ring.entries.iter().any(|p| p.index == lit && p.lit));
        let items = w.rims.get(lit).copied().unwrap_or(0);
        assert_eq!(w.rim.is_some(), items > 0);
        assert!(w.rim.is_none_or(|item| item < items));
        assert!(ring.rim.iter().all(|p| p.index < items));
    }

    #[test]
    fn what_is_lit_stays_valid_when_the_entries_change() {
        let lists: [(Vec<usize>, Vec<usize>); 7] = [
            (vec![30, 10], vec![9; 40]),
            (vec![], vec![]),
            (vec![3, 0, 2], vec![0, 8, 1, 2, 0]),
            (vec![1], vec![2]),
            (vec![29], vec![1; 29]),
            // Fewer counts than entries.
            (vec![6], vec![3]),
            (vec![40], vec![0; 40]),
        ];
        for before in &lists {
            for after in &lists {
                for angle in [0.0, 100.0, 200.0, 350.0] {
                    for by_stick in [false, true] {
                        let mut w = Wheel::default();
                        let (groups, rims) = before.clone();
                        w.set_entries(groups, rims);
                        w.open();
                        w.scroll(-2);
                        for _ in 0..2 {
                            if by_stick {
                                let [x, y] = at(angle, 1.0);
                                w.stick(x, y);
                            } else {
                                point_to(&mut w, angle, 0.4);
                            }
                            assert_valid(&w);
                        }
                        w.scroll(-1);
                        assert_valid(&w);
                        w.set_entries(after.0.clone(), after.1.clone());
                        assert_valid(&w);
                        w.scroll(3);
                        assert_valid(&w);
                        w.point(0.01, 0.0);
                        assert_valid(&w);
                    }
                }
            }
        }
    }

    #[test]
    fn setting_the_same_entries_again_keeps_the_choice() {
        let mut w = wheel(&[4], &[(0, 3)]);
        point_to(&mut w, 0.0, 0.12);
        w.scroll(2);
        w.set_entries(vec![4], vec![3, 0, 0, 0]);
        assert_eq!((w.lit, w.rim), (Some(0), Some(2)));
        // One item is used up, so the last one left is chosen.
        w.set_entries(vec![4], vec![2, 0, 0, 0]);
        assert_eq!((w.lit, w.rim), (Some(0), Some(1)));
    }
}
