//! Resolves one dumped `.fxspec` and prints every projector it holds.
//!
//! The client's projector math is driven by per-layer fresnel and angle curves,
//! so this probe shows the values the runtime receives:
//!
//! ```text
//! cargo run --release -p swtor_world --example fx_projector_probe -- \
//!     scratch/fx_dump/fxspec/04df6bbb42d1f0e7.fxspec
//! ```

fn curve_at(c: &Option<fmt_swtor::fxspec::Curve<f32>>, at: f32, duration: f32) -> String {
    match c {
        Some(c) => format!("{:.3}", c.sample_at(at, duration)),
        None => "-".to_string(),
    }
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: <file.fxspec>");
    let bytes = std::fs::read(&path).expect("read fxspec");
    let spec = swtor_combat_data::fx::resolve_with("probe", |_| Some(bytes.clone()))
        .expect("resolve fxspec");
    println!("{}: {} projector(s)", spec.name, spec.projectors.len());
    for p in &spec.projectors {
        println!("\n{}", p.name);
        println!("  shape            {}", p.projection_shape);
        println!("  additive         {}", p.additive);
        println!("  two sided        {}", p.project_two_sided);
        println!("  models in fx     {}", p.project_on_models_in_fx_only);
        println!("  characters       {}", p.project_on_characters);
        println!("  objects          {}", p.project_on_objects);
        println!("  heightmaps       {}", p.project_on_heightmaps);
        println!("  world            {}", p.project_on_world);
        println!("  attach node      {:?}", p.attach_to_node);
        println!("  scale            {:?}", p.scale);
        println!(
            "  intensity        {:.3} (curve: {:?})",
            p.color_intensity.sample(0.5),
            p.color_intensity
        );
        let d = p.duration;
        println!(
            "  angle layer 0    {:.1} -> {:.1} deg",
            p.falloff_angle_start.sample_at(0.0, d),
            p.falloff_angle_stop.sample_at(0.0, d)
        );
        if p.falloff_angle_start.keys.len() > 1 || p.falloff_angle_stop.keys.len() > 1 {
            let ages = [0.0, 0.25, 0.5, 1.0, 2.0];
            let starts: Vec<String> = ages
                .iter()
                .map(|a| format!("{:.1}", p.falloff_angle_start.sample_at(*a, d)))
                .collect();
            let stops: Vec<String> = ages
                .iter()
                .map(|a| format!("{:.1}", p.falloff_angle_stop.sample_at(*a, d)))
                .collect();
            println!("  angle0 time      start {}", starts.join(" "));
            println!("                   stop  {}", stops.join(" "));
        }
        println!(
            "  fresnel layer 0  edge {} facing {}",
            curve_at(&p.fresnel_edge, 0.0, d),
            curve_at(&p.fresnel_facing, 0.0, d)
        );
        if let Some(l1) = &p.layer1 {
            println!(
                "  angle layer 1    {:.1} -> {:.1} deg",
                l1.falloff_angle_start.sample_at(0.0, d),
                l1.falloff_angle_stop.sample_at(0.0, d)
            );
            if l1.falloff_angle_start.keys.len() > 1 || l1.falloff_angle_stop.keys.len() > 1 {
                let ages = [0.0, 0.25, 0.5, 1.0, 2.0];
                let starts: Vec<String> = ages
                    .iter()
                    .map(|a| format!("{:.1}", l1.falloff_angle_start.sample_at(*a, d)))
                    .collect();
                let stops: Vec<String> = ages
                    .iter()
                    .map(|a| format!("{:.1}", l1.falloff_angle_stop.sample_at(*a, d)))
                    .collect();
                println!("  angle1 time      start {}", starts.join(" "));
                println!("                   stop  {}", stops.join(" "));
            }
            println!(
                "  fresnel layer 1  edge {} facing {}",
                curve_at(&l1.fresnel_edge, 0.0, d),
                curve_at(&l1.fresnel_facing, 0.0, d)
            );
            let ages = [0.0, 0.25, 0.5, 1.0, 2.0];
            let edge: Vec<String> = ages
                .iter()
                .map(|a| curve_at(&l1.fresnel_edge, *a, d))
                .collect();
            let face: Vec<String> = ages
                .iter()
                .map(|a| curve_at(&l1.fresnel_facing, *a, d))
                .collect();
            println!("  over time        edge {}", edge.join(" "));
            println!("                   face {}", face.join(" "));
            println!("  layer 1 blend    {}", l1.blend_mode);
            println!("  layer 1 texture  {:?}", l1.texture);
        }
    }
}
