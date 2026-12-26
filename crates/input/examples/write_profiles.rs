//! Writes the built-in control schemes to `data/profiles/` as editable files:
//! `cargo run -p input --example write_profiles`.
fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/profiles");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, p) in [
        ("keyboard_mouse", input::Profile::keyboard_mouse()),
        ("keyboard_action", input::Profile::keyboard_action()),
        ("keyboard_tactical", input::Profile::keyboard_tactical()),
        ("gamepad_classic", input::Profile::gamepad()),
        ("gamepad_action", input::Profile::gamepad_action()),
        ("gamepad_tactical", input::Profile::gamepad_tactical()),
    ] {
        std::fs::write(dir.join(format!("{name}.txt")), p.to_text()).unwrap();
    }
}
