//! Travel requests from mission scripts, and the travel rules scripts change.
//!
//! The script runner puts taxi and bind point requests here. The `openhero`
//! crate's taxi and Quick Travel code takes them, because it holds the
//! character's saved travel record.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a script asks of the taxis. Terminals are `tax.*` record names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaxiRequest {
    /// The ride starts at once.
    Take { from: String, to: String },
    /// The ride waits until the player boards.
    Queue { from: String, to: String },
    /// The character can fly to the terminal from now on.
    Unlock(String),
    /// The character cannot fly to the terminal until a script unlocks it.
    Lock(String),
}

/// What a script asks of the bind points, by map note record name (`mpn.*`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindRequest {
    Discover(String),
    Bind(String),
}

static TAXI: Mutex<Vec<TaxiRequest>> = Mutex::new(Vec::new());
static BINDS: Mutex<Vec<BindRequest>> = Mutex::new(Vec::new());
/// Where the medical centers that scripts closed stand, in metres.
static CLOSED_CENTERS: Mutex<Vec<[f32; 3]>> = Mutex::new(Vec::new());
static ON_TAXI: AtomicBool = AtomicBool::new(false);
static IN_EXHAUSTION: AtomicBool = AtomicBool::new(false);

pub fn push_taxi(request: TaxiRequest) {
    if let Ok(mut q) = TAXI.lock() {
        q.push(request);
    }
}

pub fn push_bind(request: BindRequest) {
    if let Ok(mut q) = BINDS.lock() {
        q.push(request);
    }
}

fn is_ride(request: &TaxiRequest) -> bool {
    matches!(
        request,
        TaxiRequest::Take { .. } | TaxiRequest::Queue { .. }
    )
}

fn take_taxi(wanted: impl Fn(&TaxiRequest) -> bool) -> Vec<TaxiRequest> {
    let Ok(mut q) = TAXI.lock() else {
        return Vec::new();
    };
    let (taken, left) = std::mem::take(&mut *q).into_iter().partition(wanted);
    *q = left;
    taken
}

/// Takes the rides scripts asked for, in order.
pub fn take_rides() -> Vec<TaxiRequest> {
    take_taxi(is_ride)
}

/// Takes the terminal unlocks and locks scripts asked for, in order.
pub fn take_terminal_changes() -> Vec<TaxiRequest> {
    take_taxi(|r| !is_ride(r))
}

pub fn take_binds() -> Vec<BindRequest> {
    BINDS
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

/// Reads the two terminals of a taxi route argument (`tax.a;tax.b`).
pub fn route_of(arg: &str) -> Option<(String, String)> {
    let (from, to) = arg.split_once(';')?;
    let (from, to) = (from.trim(), to.trim());
    (!from.is_empty() && !to.is_empty()).then(|| (from.to_string(), to.to_string()))
}

/// Whether the player is on a taxi, which area hazards do not reach.
pub fn on_taxi() -> bool {
    ON_TAXI.load(Ordering::Relaxed)
}

pub fn set_on_taxi(on: bool) {
    ON_TAXI.store(on, Ordering::Relaxed);
}

/// Whether the player stands in an active exhaustion zone, which rules out
/// Quick Travel.
pub fn in_exhaustion() -> bool {
    IN_EXHAUSTION.load(Ordering::Relaxed)
}

pub fn set_in_exhaustion(inside: bool) {
    IN_EXHAUSTION.store(inside, Ordering::Relaxed);
}

fn near(a: [f32; 3], b: [f32; 3], reach: f32) -> bool {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>() <= reach * reach
}

/// Notes that the medical center at `at` (metres) is closed or open again.
pub fn set_center_closed(at: [f32; 3], closed: bool) {
    if let Ok(mut all) = CLOSED_CENTERS.lock() {
        all.retain(|c| !near(*c, at, 0.1));
        if closed {
            all.push(at);
        }
    }
}

/// Whether a closed medical center stands within `reach` metres of `at`.
pub fn closed_center_near(at: [f32; 3], reach: f32) -> bool {
    CLOSED_CENTERS
        .lock()
        .is_ok_and(|all| all.iter().any(|c| near(*c, at, reach)))
}

/// Forgets what belongs to the area the player leaves. Unlocks, locks and
/// bind points belong to the character, so they stay until they are saved.
pub fn leave_area() {
    let _ = take_rides();
    if let Ok(mut all) = CLOSED_CENTERS.lock() {
        all.clear();
    }
    set_in_exhaustion(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaving_an_area_drops_rides_and_keeps_unlocks() {
        let _guard = crate::hydra_runner::test_guard();
        let _ = take_taxi(|_| true);
        let unlock = TaxiRequest::Unlock("tax.tython.poi_jedi_temple".into());
        push_taxi(TaxiRequest::Take {
            from: "tax.a".into(),
            to: "tax.b".into(),
        });
        push_taxi(unlock.clone());
        set_center_closed([1.0, 2.0, 3.0], true);
        assert!(closed_center_near([1.0, 2.0, 8.0], 15.0));
        leave_area();
        assert!(take_rides().is_empty());
        assert_eq!(take_terminal_changes(), [unlock]);
        assert!(!closed_center_near([1.0, 2.0, 3.0], 15.0));
    }

    #[test]
    fn a_route_names_two_terminals() {
        assert_eq!(
            route_of("tax.elom_library.rappel_source;tax.elom_library.rappel_destination"),
            Some((
                "tax.elom_library.rappel_source".into(),
                "tax.elom_library.rappel_destination".into()
            ))
        );
        assert_eq!(route_of("tax.a"), None);
        assert_eq!(route_of("tax.a;"), None);
    }
}
