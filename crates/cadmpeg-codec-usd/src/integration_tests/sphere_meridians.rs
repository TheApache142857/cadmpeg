// SPDX-License-Identifier: Apache-2.0
//! Sphere faces bounded by arcs through the poles, written and read back,
//! with expectations from geometry.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::pcurve::{
    Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::test_support::round_trip::measured;

use crate::test_support::{decode, encode};

const RADIUS: f64 = 10.0;

/// Allowance of a measured area, per unit of the expected area.
const AREA_FLOOR: f64 = 1e-6;
/// Allowance of a box side, per unit of the radius.
const BOX_FLOOR: f64 = 1e-9;

fn id<T>(mint: fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>, key: &str) -> T {
    mint(format!("test:model:sphere#{key}")).expect("identity grammar")
}

/// One edge of a loop: a circle arc from vertex `from` to vertex `to` over
/// `range`, its coedge sense, and the corners of its polyline pcurve on the
/// sphere, in the direction of the edge.
struct Arc {
    center: [f64; 3],
    axis: [f64; 3],
    reference: [f64; 3],
    radius: f64,
    range: [f64; 2],
    ends: [&'static str; 2],
    sense: Sense,
    corners: Vec<([f64; 2], f64)>,
}

fn vector([x, y, z]: [f64; 3]) -> Vector3 {
    Vector3::new(x, y, z)
}

/// A sheet with one face, of sense `sense`, on the sphere of [`RADIUS`] about
/// the origin with its poles on Z and `u = 0` on X, bounded by one loop of
/// `arcs` at `vertices`.
fn sheet(vertices: &[(&str, [f64; 3])], arcs: &[Arc], sense: Sense) -> CadIr {
    let mut ir = CadIr::empty();
    for (key, [x, y, z]) in vertices {
        ir.geometry.points.push(Point::new(
            id(PointId::mint, key),
            FinitePoint3::new(Point3::new(*x, *y, *z)).expect("finite"),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: id(VertexId::mint, key),
            point: id(PointId::mint, key),
            tolerance: None,
        });
    }
    let mut coedges = Vec::new();
    for (index, arc) in arcs.iter().enumerate() {
        let key = format!("arc-{index}");
        let [cx, cy, cz] = arc.center;
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: id(CurveId::mint, &key),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                CircleCurve::try_new(
                    Point3::new(cx, cy, cz),
                    vector(arc.axis),
                    vector(arc.reference),
                    arc.radius,
                )
                .expect("circle"),
            )),
            source_object: None,
        });
        ir.geometry.edges.push(Edge {
            id: id(EdgeId::mint, &key),
            carrier: EdgeCarrier::new(Some(id(CurveId::mint, &key)), Some(arc.range))
                .expect("carrier"),
            ends: Some(EdgeEnds::new(
                id(VertexId::mint, arc.ends[0]),
                id(VertexId::mint, arc.ends[1]),
            )),
            tolerance: None,
        });
        let mut knots = vec![arc.corners[0].1];
        knots.extend(arc.corners.iter().map(|(_, knot)| *knot));
        knots.push(arc.corners[arc.corners.len() - 1].1);
        let poles = PcurveNurbsPoles::from_lanes(
            arc.corners
                .iter()
                .map(|([u, v], _)| Point2::new(*u, *v))
                .collect(),
            None,
        )
        .expect("pcurve poles");
        ir.geometry.pcurves.push(Pcurve {
            id: id(PcurveId::mint, &key),
            geometry: PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::new(1, knots, poles, false).expect("pcurve"),
            },
            metadata: PcurveMetadata::general(None, None, None),
        });
        let range = if arc.sense == Sense::Forward {
            arc.range
        } else {
            [arc.range[1], arc.range[0]]
        };
        ir.geometry.coedges.push(Coedge {
            id: id(CoedgeId::mint, &key),
            owner_loop: id(LoopId::mint, "loop"),
            edge: id(EdgeId::mint, &key),
            radial_next: id(CoedgeId::mint, &key),
            sense: arc.sense,
            pcurves: vec![PcurveUse {
                pcurve: id(PcurveId::mint, &key),
                isoparametric: None,
                parameter_range: Some(DirectedParameterRange::new(range).expect("range")),
            }],
            use_curve: None,
        });
        coedges.push(id(CoedgeId::mint, &key));
    }
    ir.geometry.surfaces.push(Surface {
        id: id(SurfaceId::mint, "sphere"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                vector([0.0, 0.0, 1.0]),
                vector([1.0, 0.0, 0.0]),
                RADIUS,
            )
            .expect("sphere"),
        )),
        source_object: None,
    });
    ir.geometry.loops.push(Loop {
        id: id(LoopId::mint, "loop"),
        face: id(FaceId::mint, "face"),
        boundary: LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).expect("ring")),
    });
    ir.geometry.faces.push(Face {
        id: id(FaceId::mint, "face"),
        shell: id(ShellId::mint, "shell"),
        surface: id(SurfaceId::mint, "sphere"),
        sense,
        loops: FaceLoops::classified(id(LoopId::mint, "loop"), Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    ir.geometry.shells.push(Shell::new(
        id(ShellId::mint, "shell"),
        id(RegionId::mint, "region"),
    ));
    ir.geometry.regions.push(Region::new(
        id(RegionId::mint, "region"),
        id(BodyId::mint, "sheet"),
        vec![id(ShellId::mint, "shell")],
    ));
    ir.geometry.bodies.push(Body {
        id: id(BodyId::mint, "sheet"),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    ir
}

const SOUTH: [f64; 3] = [0.0, 0.0, -RADIUS];
const NORTH: [f64; 3] = [0.0, 0.0, RADIUS];

/// The great circle through both poles in the plane `y = 0`, from the
/// south pole: up `u = 0` and down `u = -π` when `up_first`, else up
/// `u = -π` and down `u = 0`. The pcurve states the second meridian at
/// `u = -π`.
fn meridian(up_first: bool, sense: Sense) -> CadIr {
    let side = if up_first { 1.0 } else { -1.0 };
    let (near, far) = if up_first { (0.0, -PI) } else { (-PI, 0.0) };
    let arc = Arc {
        center: [0.0; 3],
        axis: [0.0, -side, 0.0],
        reference: [0.0, 0.0, -1.0],
        radius: RADIUS,
        range: [0.0, TAU],
        ends: ["south", "south"],
        sense: Sense::Forward,
        corners: vec![
            ([near, -FRAC_PI_2], 0.0),
            ([near, FRAC_PI_2], PI),
            ([far, FRAC_PI_2], PI),
            ([far, -FRAC_PI_2], TAU),
        ],
    };
    let arc = Arc { sense, ..arc };
    sheet(&[("south", SOUTH)], &[arc], Sense::Forward)
}

/// The area and box of the only body of `ir` read back from its USD layer.
fn read_back(ir: &CadIr) -> (f64, [[f64; 3]; 2]) {
    let (text, _) = encode(ir);
    assert!(text.contains("BrepArray"), "{text}");
    let result = decode(&text);
    let report = measured("sphere", result.ir()).expect("measured");
    let [body] = report.bodies().as_slice() else {
        panic!("one body");
    };
    assert_eq!(*body.orientation().consistent(), Some(true));
    let area = body
        .area()
        .as_ref()
        .and_then(|area| area.measured())
        .expect("a measured area")
        .value()
        .value
        .get();
    let bbox = body.bbox().measured().expect("a measured box").value();
    let (low, high) = (bbox.min.get(), bbox.max.get());
    (area, [[low.x, low.y, low.z], [high.x, high.y, high.z]])
}

fn assert_area(found: f64, expected: f64) {
    assert!(
        (found - expected).abs() <= AREA_FLOOR * expected,
        "area {found}, expected {expected}"
    );
}

/// Asserts that `found` holds `inner` and lies within `outer`, within
/// [`BOX_FLOOR`] times [`RADIUS`].
fn assert_box(found: [[f64; 3]; 2], inner: [[f64; 3]; 2], outer: [[f64; 3]; 2]) {
    let slack = BOX_FLOOR * RADIUS;
    for axis in 0..3 {
        let [low, high] = [found[0][axis], found[1][axis]];
        assert!(
            low >= outer[0][axis] - slack && low <= inner[0][axis] + slack,
            "box {found:?} on axis {axis}"
        );
        assert!(
            high <= outer[1][axis] + slack && high >= inner[1][axis] - slack,
            "box {found:?} on axis {axis}"
        );
    }
}

/// The half sphere on the side `y` of sign `side` of the plane `y = 0`:
/// area `2πR²`, and a box on that side of the plane.
fn assert_half(ir: &CadIr, side: f64) {
    let (area, bbox) = read_back(ir);
    assert_area(area, TAU * RADIUS * RADIUS);
    let half = if side > 0.0 {
        [0.0, RADIUS]
    } else {
        [-RADIUS, 0.0]
    };
    let tight = [[-RADIUS, half[0], -RADIUS], [RADIUS, half[1], RADIUS]];
    assert_box(bbox, tight, tight);
}

fn with_face_sense(mut ir: CadIr, sense: Sense) -> CadIr {
    ir.geometry.faces[0].sense = sense;
    ir
}

#[test]
fn a_meridian_loop_up_u_zero_bounds_the_half_at_smaller_u() {
    assert_half(&meridian(true, Sense::Forward), -1.0);
}

#[test]
fn a_reversed_face_on_a_meridian_loop_is_the_half_at_larger_u() {
    let ir = with_face_sense(meridian(true, Sense::Forward), Sense::Reversed);
    assert_half(&ir, 1.0);
}

#[test]
fn a_meridian_loop_up_u_minus_pi_bounds_the_half_at_larger_u() {
    assert_half(&meridian(false, Sense::Forward), 1.0);
}

#[test]
fn a_reversed_coedge_on_a_meridian_loop_bounds_the_other_half() {
    assert_half(&meridian(true, Sense::Reversed), 1.0);
    let ir = with_face_sense(meridian(true, Sense::Reversed), Sense::Reversed);
    assert_half(&ir, -1.0);
}

/// A lune between the meridians `u = 0` and `u = π/2`: up `u = π/2`, down
/// `u = 0`. Its area is `πR²`, and its box holds the quadrant of the sphere
/// at `x, y >= 0` and lies there.
#[test]
fn a_lune_on_two_meridians_a_quarter_turn_apart_keeps_its_range() {
    let up = Arc {
        center: [0.0; 3],
        axis: [1.0, 0.0, 0.0],
        reference: [0.0, 0.0, -1.0],
        radius: RADIUS,
        range: [0.0, PI],
        ends: ["south", "north"],
        sense: Sense::Forward,
        corners: vec![([FRAC_PI_2, -FRAC_PI_2], 0.0), ([FRAC_PI_2, FRAC_PI_2], PI)],
    };
    let down = Arc {
        center: [0.0; 3],
        axis: [0.0, 1.0, 0.0],
        reference: [0.0, 0.0, 1.0],
        radius: RADIUS,
        range: [0.0, PI],
        ends: ["north", "south"],
        sense: Sense::Forward,
        corners: vec![([0.0, FRAC_PI_2], 0.0), ([0.0, -FRAC_PI_2], PI)],
    };
    let ir = sheet(
        &[("south", SOUTH), ("north", NORTH)],
        &[up, down],
        Sense::Forward,
    );
    let (area, bbox) = read_back(&ir);
    assert_area(area, PI * RADIUS * RADIUS);
    let reach = 2.0 * RADIUS;
    assert_box(
        bbox,
        [[0.0, 0.0, -RADIUS], [RADIUS, RADIUS, RADIUS]],
        [[0.0, 0.0, -reach], [reach, reach, reach]],
    );
}

/// A cap about `+X` of half angle `α`, bounded by a circle that passes no
/// pole. Its area is `2πR²(1 - cos α)`, and its box holds the cap and lies
/// at `x >= 0`.
#[test]
fn a_cap_bounded_by_a_circle_off_the_poles_keeps_its_range() {
    let alpha: f64 = 0.6;
    let (sin, cos) = alpha.sin_cos();
    let steps = 16;
    let corners = (0..=steps)
        .map(|step| {
            let t = TAU * f64::from(step) / f64::from(steps);
            let point = [
                RADIUS * cos,
                -RADIUS * sin * t.sin(),
                RADIUS * sin * t.cos(),
            ];
            let u = point[1].atan2(point[0]);
            let v = (point[2] / RADIUS).asin();
            ([u, v], t)
        })
        .collect();
    let top = [RADIUS * cos, 0.0, RADIUS * sin];
    let cap = Arc {
        center: [RADIUS * cos, 0.0, 0.0],
        axis: [1.0, 0.0, 0.0],
        reference: [0.0, 0.0, 1.0],
        radius: RADIUS * sin,
        range: [0.0, TAU],
        ends: ["top", "top"],
        sense: Sense::Forward,
        corners,
    };
    let ir = sheet(&[("top", top)], &[cap], Sense::Forward);
    let (area, bbox) = read_back(&ir);
    assert_area(area, TAU * RADIUS * RADIUS * (1.0 - cos));
    let rim = RADIUS * sin;
    assert_box(
        bbox,
        [[RADIUS * cos, -rim, -rim], [RADIUS, rim, rim]],
        [[0.0, -2.0 * RADIUS, -2.0 * RADIUS], [2.0 * RADIUS; 3]],
    );
}
