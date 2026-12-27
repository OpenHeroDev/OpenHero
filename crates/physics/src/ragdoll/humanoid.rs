//! KOTOR's humanoid skeleton (the player bodies and every humanoid
//! creature share it) as a ragdoll: pelvis, belly, chest and head, upper
//! and lower arms (the hand with the forearm), thighs, shins and feet.
//! Ranges are a person's, a little loose: a body thrown down should look
//! hurt, not broken.

use crate::ragdoll::body::{Group, JointPlan, PartPlan, Plan, Shape, Way};

/// A grown body's mass (kg).
pub const MASS: f32 = 75.0;

const fn arm(side: Group, names: [&'static str; 5]) -> [PartPlan; 2] {
    let [upper, lower, bicep, forearm, hand] = names;
    [
        PartPlan {
            name: upper,
            node: bicep,
            parent: Some("chest"),
            shape: Shape::To {
                node: forearm,
                past: 0.0,
            },
            // Hanging down and a little forward is the middle of a
            // shoulder's reach.
            joint: JointPlan::Ball {
                cone: 85.0,
                twist: 70.0,
                lean: Some([0.45, 0.35, -0.8]),
            },
            mass: 0.028,
            thickness: [0.035, 0.065],
            group: side,
        },
        PartPlan {
            name: lower,
            node: forearm,
            parent: Some(upper),
            shape: Shape::To {
                node: hand,
                past: 0.09,
            },
            joint: JointPlan::Hinge {
                toward: [0.0, 1.0, 0.0],
                max: 145.0,
            },
            mass: 0.022,
            thickness: [0.03, 0.05],
            group: side,
        },
    ]
}

const fn leg(side: Group, names: [&'static str; 6]) -> [PartPlan; 3] {
    let [upper, lower, end, thigh, shin, foot] = names;
    [
        PartPlan {
            name: upper,
            node: thigh,
            parent: Some("pelvis"),
            shape: Shape::To {
                node: shin,
                past: 0.0,
            },
            // Forward far, back a little, out some.
            joint: JointPlan::Ball {
                cone: 62.0,
                twist: 35.0,
                lean: Some([0.15, 0.55, -0.85]),
            },
            mass: 0.1,
            thickness: [0.06, 0.095],
            group: side,
        },
        PartPlan {
            name: lower,
            node: shin,
            parent: Some(upper),
            shape: Shape::To {
                node: foot,
                past: 0.0,
            },
            joint: JointPlan::Hinge {
                toward: [0.0, -1.0, 0.0],
                max: 150.0,
            },
            mass: 0.045,
            thickness: [0.045, 0.07],
            group: side,
        },
        PartPlan {
            name: end,
            node: foot,
            parent: Some(lower),
            shape: Shape::Along {
                way: Way::Forward,
                length: 0.14,
            },
            joint: JointPlan::Ball {
                cone: 30.0,
                twist: 15.0,
                lean: None,
            },
            mass: 0.015,
            thickness: [0.035, 0.05],
            group: side,
        },
    ]
}

const LEFT_ARM: [PartPlan; 2] = arm(
    Group::ArmLeft,
    [
        "upper arm left",
        "forearm left",
        "lbicep_g",
        "lforearm_g",
        "lhand_g",
    ],
);
const RIGHT_ARM: [PartPlan; 2] = arm(
    Group::ArmRight,
    [
        "upper arm right",
        "forearm right",
        "rbicep_g",
        "rforearm_g",
        "rhand_g",
    ],
);
const LEFT_LEG: [PartPlan; 3] = leg(
    Group::LegLeft,
    [
        "thigh left",
        "shin left",
        "foot left",
        "lthigh_g",
        "lshin_g",
        "lfoot_g",
    ],
);
const RIGHT_LEG: [PartPlan; 3] = leg(
    Group::LegRight,
    [
        "thigh right",
        "shin right",
        "foot right",
        "rthigh_g",
        "rshin_g",
        "rfoot_g",
    ],
);

const CORE: [PartPlan; 4] = [
    PartPlan {
        name: "pelvis",
        node: "pelvis_g",
        parent: None,
        shape: Shape::Between {
            ends: ("lthigh_g", "rthigh_g"),
            aim: "torso_g",
        },
        joint: JointPlan::Root,
        mass: 0.15,
        thickness: [0.08, 0.13],
        group: Group::Core,
    },
    PartPlan {
        name: "belly",
        node: "torso_g",
        parent: Some("pelvis"),
        shape: Shape::To {
            node: "torsoupr_g",
            past: 0.0,
        },
        joint: JointPlan::Ball {
            cone: 30.0,
            twist: 25.0,
            lean: None,
        },
        mass: 0.13,
        thickness: [0.09, 0.14],
        group: Group::Core,
    },
    PartPlan {
        name: "chest",
        node: "torsoupr_g",
        parent: Some("belly"),
        shape: Shape::Between {
            ends: ("lbicep_g", "rbicep_g"),
            aim: "neck_g",
        },
        joint: JointPlan::Ball {
            cone: 25.0,
            twist: 25.0,
            lean: None,
        },
        mass: 0.2,
        thickness: [0.09, 0.13],
        group: Group::Core,
    },
    PartPlan {
        name: "head",
        node: "head_g",
        parent: Some("chest"),
        shape: Shape::Along {
            way: Way::Up,
            length: 0.2,
        },
        joint: JointPlan::Ball {
            cone: 50.0,
            twist: 65.0,
            lean: None,
        },
        mass: 0.08,
        thickness: [0.1, 0.11],
        group: Group::Head,
    },
];

/// Parents first.
const PARTS: [PartPlan; 14] = [
    CORE[0],
    CORE[1],
    CORE[2],
    CORE[3],
    LEFT_ARM[0],
    LEFT_ARM[1],
    RIGHT_ARM[0],
    RIGHT_ARM[1],
    LEFT_LEG[0],
    LEFT_LEG[1],
    LEFT_LEG[2],
    RIGHT_LEG[0],
    RIGHT_LEG[1],
    RIGHT_LEG[2],
];

pub const PLAN: Plan = Plan {
    parts: &PARTS,
    mass: MASS,
    hips: ("lthigh_g", "rthigh_g"),
    // A body whose head is a model of its own (appearance model type B: the
    // commoners, the Republic's soldiers, the player's bodies) has no neck
    // or head nodes; its head hangs at `headhook`, at the neck's base.
    stand_ins: &[("head_g", "headhook"), ("neck_g", "headhook")],
};

const SWTOR_LEFT_ARM: [PartPlan; 2] = arm(
    Group::ArmLeft,
    [
        "upper arm left",
        "forearm left",
        "LeftShoulder",
        "LeftElbow",
        "LeftHand",
    ],
);
const SWTOR_RIGHT_ARM: [PartPlan; 2] = arm(
    Group::ArmRight,
    [
        "upper arm right",
        "forearm right",
        "RightShoulder",
        "RightElbow",
        "RightHand",
    ],
);
const SWTOR_LEFT_LEG: [PartPlan; 3] = leg(
    Group::LegLeft,
    [
        "thigh left",
        "shin left",
        "foot left",
        "LeftHip",
        "LeftKnee",
        "LeftAnkle",
    ],
);
const SWTOR_RIGHT_LEG: [PartPlan; 3] = leg(
    Group::LegRight,
    [
        "thigh right",
        "shin right",
        "foot right",
        "RightHip",
        "RightKnee",
        "RightAnkle",
    ],
);

const SWTOR_CORE: [PartPlan; 4] = [
    PartPlan {
        name: "pelvis",
        node: "Pelvis",
        parent: None,
        shape: Shape::Between {
            ends: ("LeftHip", "RightHip"),
            aim: "LowerBack",
        },
        joint: JointPlan::Root,
        mass: 0.15,
        thickness: [0.08, 0.13],
        group: Group::Core,
    },
    PartPlan {
        name: "belly",
        node: "LowerBack",
        parent: Some("pelvis"),
        shape: Shape::To {
            node: "Chest",
            past: 0.0,
        },
        joint: JointPlan::Ball {
            cone: 30.0,
            twist: 25.0,
            lean: None,
        },
        mass: 0.13,
        thickness: [0.09, 0.14],
        group: Group::Core,
    },
    PartPlan {
        name: "chest",
        node: "Chest",
        parent: Some("belly"),
        shape: Shape::Between {
            ends: ("LeftShoulder", "RightShoulder"),
            aim: "Neck",
        },
        joint: JointPlan::Ball {
            cone: 25.0,
            twist: 25.0,
            lean: None,
        },
        mass: 0.2,
        thickness: [0.09, 0.13],
        group: Group::Core,
    },
    PartPlan {
        name: "head",
        node: "Head",
        parent: Some("chest"),
        shape: Shape::Along {
            way: Way::Up,
            length: 0.2,
        },
        joint: JointPlan::Ball {
            cone: 50.0,
            twist: 65.0,
            lean: None,
        },
        mass: 0.08,
        thickness: [0.1, 0.11],
        group: Group::Head,
    },
];

const SWTOR_PARTS: [PartPlan; 14] = [
    SWTOR_CORE[0],
    SWTOR_CORE[1],
    SWTOR_CORE[2],
    SWTOR_CORE[3],
    SWTOR_LEFT_ARM[0],
    SWTOR_LEFT_ARM[1],
    SWTOR_RIGHT_ARM[0],
    SWTOR_RIGHT_ARM[1],
    SWTOR_LEFT_LEG[0],
    SWTOR_LEFT_LEG[1],
    SWTOR_LEFT_LEG[2],
    SWTOR_RIGHT_LEG[0],
    SWTOR_RIGHT_LEG[1],
    SWTOR_RIGHT_LEG[2],
];

/// Ragdoll plan for SWTOR's GR2 humanoid skeletons (`b*new_skeleton.gr2`).
pub const SWTOR_PLAN: Plan = Plan {
    parts: &SWTOR_PARTS,
    mass: MASS,
    hips: ("LeftHip", "RightHip"),
    // The game's own skeletons call the hands wrists.
    stand_ins: &[
        ("Head", "Neck"),
        ("Chest", "Chest1"),
        ("LeftHand", "LeftWrist"),
        ("RightHand", "RightWrist"),
    ],
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ragdoll::{Frame, Muscles, Node, Skeleton, Template, World};
    use glam::{Quat, Vec3};
    use std::sync::Arc;

    fn swtor_test_nodes() -> Vec<Node> {
        let mk = |name: &str, parent: Option<usize>, pos: [f32; 3]| Node {
            name: name.to_string(),
            parent,
            rest: Frame::new(Vec3::from_array(pos), Quat::IDENTITY),
        };
        vec![
            mk("Pelvis", None, [0.0, 0.0, 0.95]),
            mk("LowerBack", Some(0), [0.0, 0.0, 1.12]),
            mk("Chest", Some(1), [0.0, 0.0, 1.38]),
            mk("Neck", Some(2), [0.0, 0.0, 1.54]),
            mk("Head", Some(3), [0.0, 0.0, 1.66]),
            mk("LeftShoulder", Some(2), [-0.20, 0.0, 1.44]),
            mk("LeftElbow", Some(5), [-0.46, 0.0, 1.40]),
            mk("LeftHand", Some(6), [-0.70, 0.0, 1.38]),
            mk("RightShoulder", Some(2), [0.20, 0.0, 1.44]),
            mk("RightElbow", Some(8), [0.46, 0.0, 1.40]),
            mk("RightHand", Some(9), [0.70, 0.0, 1.38]),
            mk("LeftHip", Some(0), [-0.11, 0.0, 0.90]),
            mk("LeftKnee", Some(11), [-0.11, 0.02, 0.48]),
            mk("LeftAnkle", Some(12), [-0.11, 0.0, 0.08]),
            mk("RightHip", Some(0), [0.11, 0.0, 0.90]),
            mk("RightKnee", Some(14), [0.11, 0.02, 0.48]),
            mk("RightAnkle", Some(15), [0.11, 0.0, 0.08]),
        ]
    }

    #[test]
    fn swtor_plan_has_fourteen_parent_ordered_parts() {
        assert_eq!(SWTOR_PLAN.parts.len(), 14);
        assert_eq!(SWTOR_PLAN.parts[0].node, "Pelvis");
        for (i, part) in SWTOR_PLAN.parts.iter().enumerate() {
            if let Some(parent) = part.parent {
                assert!(
                    SWTOR_PLAN.parts[..i].iter().any(|p| p.name == parent),
                    "part {} references parent {parent} that is not listed before it",
                    part.name
                );
            }
        }
    }

    #[test]
    fn swtor_plan_fits_humanoid_skeleton_and_steps_world() {
        let nodes = swtor_test_nodes();
        let skel = Skeleton {
            nodes: &nodes,
            skin: &[],
        };
        let template = Arc::new(Template::fit(&SWTOR_PLAN, &skel).expect("SWTOR_PLAN fits"));
        assert_eq!(template.parts.len(), 14);

        let mut world = World::new();
        world.add_ground_patch(1, [0.0, 0.0], 0.0, 10.0);
        let start_places: Vec<Frame> = template.parts.iter().map(|p| p.rest).collect();
        let id = world.spawn(template, &start_places, Vec3::ZERO, false);
        world.apply_fatal_impulse(id, Vec3::new(0.0, -140.0, 20.0), 2);

        let m0 = Muscles::death_schedule(0.0);
        assert!(m0.hold > 0.0 && m0.tone > 0.0);
        assert_eq!(Muscles::death_schedule(0.5), Muscles::LIMP);

        for step in 0..90 {
            let t = step as f32 * (1.0 / 60.0);
            world.drive(id, &start_places, Muscles::death_schedule(t), t as f64);
            world.step(1.0 / 60.0);
        }
        let after = world.places(id).expect("ragdoll places");
        assert_eq!(after.len(), 14);
        assert!(
            after[0].translation.z < start_places[0].translation.z - 0.15,
            "pelvis should fall toward the floor under gravity (start={}, after={})",
            start_places[0].translation.z,
            after[0].translation.z
        );
    }
}
