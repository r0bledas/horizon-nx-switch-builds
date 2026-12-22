//! Pure kinetic rules for Create Reborn slice 1: a motor seeds rotation, shafts
//! carry it straight along their axis, and two cogwheels meshing side by side
//! reverse it. No game types here — the glue reads block states into
//! [`Node`]s, calls [`solve`], and writes the resulting speed class back.

/// The direction a shaft or cogwheel spins around.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    /// The unit step along this axis in the positive direction.
    #[must_use]
    pub const fn step(self) -> [i32; 3] {
        match self {
            Axis::X => [1, 0, 0],
            Axis::Y => [0, 1, 0],
            Axis::Z => [0, 0, 1],
        }
    }

    /// The perpendicular axes, for mesh neighbours.
    #[must_use]
    pub const fn perpendicular(self) -> [Axis; 2] {
        match self {
            Axis::X => [Axis::Y, Axis::Z],
            Axis::Y => [Axis::X, Axis::Z],
            Axis::Z => [Axis::X, Axis::Y],
        }
    }

    /// Whether `dir` (a unit step) lies along this axis, either way round.
    #[must_use]
    pub const fn contains(self, dir: [i32; 3]) -> bool {
        match self {
            Axis::X => (dir[0] == 1 || dir[0] == -1) && dir[1] == 0 && dir[2] == 0,
            Axis::Y => dir[0] == 0 && (dir[1] == 1 || dir[1] == -1) && dir[2] == 0,
            Axis::Z => dir[0] == 0 && dir[1] == 0 && (dir[2] == 1 || dir[2] == -1),
        }
    }
}

/// One kinetic block in the solved network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub pos: [i32; 3],
    pub kind: Kind,
    pub axis: Axis,
}

/// Which kinetic part a [`Node`] is. The motor is the only source; shafts and
/// cogwheels only carry what reaches them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Shaft,
    Cogwheel,
    Motor,
}

/// Speed a creative motor outputs, in RPM. Slice 1 has this one source speed;
/// the sign carries the direction.
pub const MOTOR_RPM: i64 = 32;

/// Solves every node's speed in RPM (0 when no motor reaches it), in input
/// order. Straight propagation along a shared axis keeps the speed; a cogwheel
/// meshing beside another cogwheel reverses it. A node reached twice keeps the
/// first assignment (slice-1 simplification: no conflict status).
#[must_use]
pub fn solve(nodes: &[Node]) -> Vec<i64> {
    use std::collections::{HashMap, VecDeque};

    let mut speeds = vec![0_i64; nodes.len()];
    let mut assigned = vec![false; nodes.len()];
    let by_pos: HashMap<[i32; 3], usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, node)| (node.pos, i))
        .collect();

    let mut queue: VecDeque<usize> = VecDeque::new();
    for (i, node) in nodes.iter().enumerate() {
        if node.kind == Kind::Motor {
            speeds[i] = MOTOR_RPM;
            assigned[i] = true;
            queue.push_back(i);
        }
    }

    while let Some(i) = queue.pop_front() {
        let from = nodes[i];
        let speed = speeds[i];

        // Straight drive: a neighbour one step along the shared axis, both
        // parts aligned with that step, turns at the same speed.
        for sign in [1_i32, -1] {
            let step = from.axis.step();
            let dir = [step[0] * sign, step[1] * sign, step[2] * sign];
            let at = add(from.pos, dir);
            if let Some(&j) = by_pos.get(&at) {
                let to = nodes[j];
                if to.axis.contains(dir) && !assigned[j] {
                    speeds[j] = speed;
                    assigned[j] = true;
                    queue.push_back(j);
                }
            }
        }

        // Mesh drive: a cogwheel beside this cogwheel, one step along a
        // perpendicular axis and turning on the same axis, reverses.
        if from.kind == Kind::Cogwheel {
            for perp in from.axis.perpendicular() {
                for sign in [1_i32, -1] {
                    let step = perp.step();
                    let dir = [step[0] * sign, step[1] * sign, step[2] * sign];
                    let at = add(from.pos, dir);
                    if let Some(&j) = by_pos.get(&at) {
                        let to = nodes[j];
                        if to.kind == Kind::Cogwheel && to.axis == from.axis && !assigned[j] {
                            speeds[j] = -speed;
                            assigned[j] = true;
                            queue.push_back(j);
                        }
                    }
                }
            }
        }
    }

    speeds
}

fn add(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// The block-state speed class for a solved RPM: the three values slice 1 can
/// produce, named so the state string reads `speed=fwd` in game. Any other
/// magnitude (none today) reads `stop`, so an unknown speed never poses as
/// driven.
#[must_use]
pub const fn speed_class(rpm: i64) -> &'static str {
    if rpm == MOTOR_RPM {
        "fwd"
    } else if rpm == -MOTOR_RPM {
        "rev"
    } else {
        "stop"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shaft(x: i32, axis: Axis) -> Node {
        Node {
            pos: [x, 100, 0],
            kind: Kind::Shaft,
            axis,
        }
    }

    fn cog(x: i32, y: i32, axis: Axis) -> Node {
        Node {
            pos: [x, y, 0],
            kind: Kind::Cogwheel,
            axis,
        }
    }

    fn motor(axis: Axis) -> Node {
        Node {
            pos: [0, 100, 0],
            kind: Kind::Motor,
            axis,
        }
    }

    #[test]
    fn straight_shaft_line_carries_motor_speed_to_the_end() {
        let nodes = [motor(Axis::X), shaft(1, Axis::X), shaft(2, Axis::X)];
        assert_eq!(solve(&nodes), [MOTOR_RPM, MOTOR_RPM, MOTOR_RPM]);
    }

    #[test]
    fn disconnected_shaft_stays_stopped() {
        let nodes = [motor(Axis::X), shaft(9, Axis::X)];
        assert_eq!(solve(&nodes), [MOTOR_RPM, 0]);
    }

    #[test]
    fn meshed_cogwheel_reverses_speed() {
        // Motor and first cog share the x axis coaxially; the second cog sits
        // beside the first (along z), teeth meshed, so it turns the other way.
        let nodes = [
            motor(Axis::X),
            cog(1, 100, Axis::X),
            Node {
                pos: [1, 100, 1],
                kind: Kind::Cogwheel,
                axis: Axis::X,
            },
        ];
        assert_eq!(solve(&nodes), [MOTOR_RPM, MOTOR_RPM, -MOTOR_RPM]);
    }

    #[test]
    fn a_second_mesh_reverses_back() {
        let nodes = [
            motor(Axis::X),
            cog(1, 100, Axis::X),
            Node {
                pos: [1, 100, 1],
                kind: Kind::Cogwheel,
                axis: Axis::X,
            },
            Node {
                pos: [1, 100, 2],
                kind: Kind::Cogwheel,
                axis: Axis::X,
            },
        ];
        assert_eq!(solve(&nodes), [MOTOR_RPM, MOTOR_RPM, -MOTOR_RPM, MOTOR_RPM]);
    }

    #[test]
    fn axis_mismatch_does_not_connect() {
        // A z-axis shaft beside an x-axis shaft along x: the faces never meet.
        let nodes = [
            motor(Axis::X),
            shaft(1, Axis::X),
            Node {
                pos: [2, 100, 0],
                kind: Kind::Shaft,
                axis: Axis::Z,
            },
        ];
        assert_eq!(solve(&nodes), [MOTOR_RPM, MOTOR_RPM, 0]);
    }

    #[test]
    fn motor_drives_both_coaxial_sides() {
        let nodes = [
            Node {
                pos: [-1, 100, 0],
                kind: Kind::Shaft,
                axis: Axis::X,
            },
            motor(Axis::X),
            shaft(1, Axis::X),
        ];
        assert_eq!(solve(&nodes), [MOTOR_RPM, MOTOR_RPM, MOTOR_RPM]);
    }

    #[test]
    fn shaft_beside_cogwheel_sideways_does_not_mesh() {
        // Only cog-to-cog contact meshes; a shaft alongside a cog is inert.
        let nodes = [
            motor(Axis::X),
            cog(1, 100, Axis::X),
            Node {
                pos: [1, 100, 1],
                kind: Kind::Shaft,
                axis: Axis::X,
            },
        ];
        assert_eq!(solve(&nodes)[2], 0);
    }

    #[test]
    fn speed_class_names_each_slice1_speed() {
        assert_eq!(speed_class(MOTOR_RPM), "fwd");
        assert_eq!(speed_class(0), "stop");
        assert_eq!(speed_class(-MOTOR_RPM), "rev");
    }
}
