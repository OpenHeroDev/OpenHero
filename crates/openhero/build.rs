//! Windows gives the main thread of a program a stack of 1 MB, and Linux gives
//! it 8 MB. With OpenHero's copy of `bevy_ecs`, most of Bevy's systems run on
//! the main thread. So the program asks for 8 MB on Windows too.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = |key: &str| std::env::var(key).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") != "windows" {
        return;
    }
    if target("CARGO_CFG_TARGET_ENV") == "msvc" {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    } else {
        println!("cargo:rustc-link-arg-bins=-Wl,--stack,8388608");
    }
}
