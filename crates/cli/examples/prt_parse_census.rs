//! Reads every dumped particle file through the client parameter model and
//! counts the non-empty properties that give no parameter.
use fmt_swtor::fxparam::{ColorParam, ScalarParam, VectorParam};
use std::collections::BTreeMap;

fn main() {
    let dir = std::env::args().nth(1).expect("dump folder");
    let scalars = [
        "EmitFrequency",
        "WithinRadius",
        "CapsuleRadius",
        "Height",
        "PosZRadius",
        "NegZRadius",
        "DomeAmount",
        "SprayAngle",
        "ShellThickness",
        "InitialParticleVelocity",
        "AttractorStrength",
        "LifeSpan",
        "Drag",
        "Buoyancy",
        "UniformScale3D",
        "Size2D",
        "XScale2D",
        "YScale2D",
        "InitialRotation2D",
        "DeltaRotation2D",
        "UPivotOffset",
        "VPivotOffset",
        "SoftParticle_MaxDepth",
        "SoftParticle_Sharpness",
    ];
    let vectors = [
        "EmitterRadius",
        "BoxSize",
        "EllipsoidRadii",
        "AttractorPosition",
        "InitialRotation3D",
        "DeltaRotation3D",
        "Trajectory",
        "Motion",
        "Scale3D",
    ];
    let colors = ["DiffuseColor", "AnimatedTintColor", "ParticleHueColors"];
    let mut bad: BTreeMap<String, (u32, String)> = BTreeMap::new();
    let mut files = 0;
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        let Ok(bytes) = std::fs::read(&p) else {
            continue;
        };
        let Ok(spec) = fmt_swtor::fxspec::read(&bytes) else {
            continue;
        };
        files += 1;
        let _ = fmt_swtor::fxparticle::ParticleSpec::from_properties(&spec.properties);
        for (k, v) in &spec.properties {
            let k = k.trim_start_matches('.');
            if v.trim().is_empty() {
                continue;
            }
            let ok = if scalars.contains(&k) {
                ScalarParam::parse(v).is_some()
            } else if vectors.contains(&k) {
                VectorParam::parse(v).is_some()
            } else if colors.contains(&k) {
                ColorParam::parse(v).is_some()
            } else {
                true
            };
            if !ok {
                let ent = bad
                    .entry(k.to_string())
                    .or_insert((0, v.chars().take(80).collect()));
                ent.0 += 1;
            }
        }
    }
    println!("files {files}");
    for (k, (n, ex)) in bad {
        println!("{k}: {n} unparsed, e.g. {ex}");
    }
}
