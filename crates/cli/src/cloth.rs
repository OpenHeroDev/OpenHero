//! `tor cloth <model.gr2>`: inspects the `.clo` beside a cloth model, binds it
//! to the body skeleton, and runs a headless simulation trace.

use std::collections::HashMap;

use fmt_swtor::gr2;
use fmt_swtor::math::V3;
use tor_vfs::Install;

use swtor_physics::cloth::{self as solver, ClothInstance, Quat, Vec3};
use swtor_world::skin;
use swtor_world::spawners::GR2_TO_METRES;

pub struct Ask {
    pub what: String,
    pub skeleton: String,
    pub seconds: f32,
}

fn cloth_path(what: &str) -> Option<String> {
    let stem = what
        .strip_suffix(".gr2")
        .or_else(|| what.strip_suffix(".GR2"))?;
    Some(format!("{stem}.clo"))
}

fn read(install: &Install, path: &str, what: &str) -> Vec<u8> {
    match swtor_world::clips::read_spec(install, path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("{what}: {error}");
            std::process::exit(1)
        }
    }
}

fn turn_about_y(m: &gr2::Mat4, degrees: f32, pivot: V3) -> gr2::Mat4 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let mut turn = [
        [cos, 0.0, sin, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [-sin, 0.0, cos, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let p = pivot.to_array();
    for j in 0..3 {
        turn[3][j] = p[j] - (0..3).map(|i| p[i] * turn[i][j]).sum::<f32>();
    }
    gr2::mul(m, &turn)
}

pub fn show(install: &Install, ask: &Ask) {
    let Some(cloth_at) = cloth_path(&ask.what) else {
        eprintln!("{}: name a .gr2 model (its .clo sits beside it)", ask.what);
        std::process::exit(1)
    };
    let model = match gr2::read(&read(install, &ask.what, &ask.what)) {
        Ok(model) => model,
        Err(error) => {
            eprintln!("{}: {error}", ask.what);
            std::process::exit(1)
        }
    };
    let file = match fmt_swtor::clo::read(&read(install, &cloth_at, &cloth_at)) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("{cloth_at}: {error}");
            std::process::exit(1)
        }
    };
    let skeleton = match gr2::read(&read(install, &ask.skeleton, &ask.skeleton)) {
        Ok(skeleton) => skeleton,
        Err(error) => {
            eprintln!("{}: {error}", ask.skeleton);
            std::process::exit(1)
        }
    };

    let vertices: Vec<V3> = model
        .meshes
        .iter()
        .flat_map(|mesh| &mesh.vertices)
        .map(|v| V3::from_array(v.position.map(|x| x * GR2_TO_METRES)))
        .collect();
    println!(
        "{}: {:?}, {} mesh(es), {} vertices",
        ask.what,
        model.kind,
        model.meshes.len(),
        vertices.len()
    );
    println!(
        "skeleton: {} ({} bones)",
        ask.skeleton,
        skeleton.skeleton.len()
    );
    let grav_m = V3::from_array(file.gravity).length() * GR2_TO_METRES;
    println!(
        "cloth: {} bones, {} particles, {} edges, {} colliders, {} angles, {} triangles, gravity {:.2} m/s^2, lod_scale {:.6}",
        file.cloth_bones.len(),
        file.particles.len(),
        file.edges.len(),
        file.colliders.len(),
        file.angle_constraints.len(),
        file.triangles.len(),
        grav_m,
        file.lod_scale
    );

    let bound = match solver::bind(&file, &skeleton) {
        Ok(bound) => bound,
        Err(error) => {
            eprintln!("{cloth_at}: {error}");
            std::process::exit(1)
        }
    };
    let mut parents: HashMap<usize, usize> = HashMap::new();
    for bone in &bound.attached_bones {
        if bone.parent_idx < skeleton.skeleton.len() {
            *parents.entry(bone.parent_idx).or_default() += 1;
        }
    }
    let names: Vec<String> = parents
        .iter()
        .map(|(parent, count)| format!("{} ({count})", skeleton.skeleton[*parent].name))
        .collect();
    println!(
        "bind: {} cloth bones on {}, {} colliders",
        bound.attached_bones.len(),
        names.join(", "),
        bound.def.colliders.len()
    );

    let rest = skin::rest_world(&skeleton);
    let mut inst = ClothInstance::new(bound);
    inst.snap_to_pose(&rest, Quat::IDENTITY, Vec3::ZERO);
    let rest_joints = inst.joint_matrices_metres(&rest);
    for (bone, jm) in inst.bound.attached_bones.iter().zip(&rest_joints) {
        let at = V3::new(jm[3][0], jm[3][1], jm[3][2]);
        let skin_err = {
            let m = gr2::mul(&bone.inverse_bind_metres, jm);
            let mut err = 0.0f32;
            for (r, row) in m.iter().enumerate() {
                for (c, &val) in row.iter().enumerate() {
                    let target = if r == c { 1.0 } else { 0.0 };
                    err = err.max((val - target).abs());
                }
            }
            err
        };
        let parent_name = skeleton
            .skeleton
            .get(bone.parent_idx)
            .map(|b| b.name.as_str())
            .unwrap_or("cloth");
        println!(
            "  {:<32} from {:<12} rest ({:6.3}, {:6.3}, {:6.3}) m, rest_skin_err {:.5}",
            bone.name, parent_name, at.x, at.y, at.z, skin_err
        );
    }

    let Some((&parent, _)) = parents.iter().max_by_key(|(_, count)| **count) else {
        println!("simulate: no skeleton parent to move");
        return;
    };
    let pivot = V3::new(rest[parent][3][0], rest[parent][3][1], rest[parent][3][2]);
    let mut posed = rest.clone();
    posed[parent] = turn_about_y(&rest[parent], 30.0, pivot);

    let run_to = 1.0f32.max(ask.seconds);
    let start: Vec<Vec3> = inst.sim.pos.clone();
    let mut moved = 0.0f32;
    let mut done = 0.0f32;
    while done + 1e-4 < run_to {
        let dt = (1.0 / 60.0f32).min(run_to - done);
        inst.step(&posed, Quat::IDENTITY, Vec3::ZERO, dt, Some(0.0));
        done += dt;
        let most = inst
            .sim
            .pos
            .iter()
            .zip(&start)
            .map(|(now, at)| (*now - *at).length() * GR2_TO_METRES)
            .fold(0.0, f32::max);
        moved = moved.max(most);
    }
    println!(
        "simulate: {} turned 30 degrees over {:.2} s, max displacement {:.3} m",
        skeleton.skeleton[parent].name, run_to, moved
    );
}
