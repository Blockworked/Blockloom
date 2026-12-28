//! Decisions over a made-up physics world, then whole characters in a real one.

use super::*;
use blockloom_core::physics::query::{QueryHit, QueryOutcome, QueryService};

/// A world with one thing on the sight line, at `distance`.
struct Along(Option<(&'static str, f32)>);

impl QueryService for Along {
    fn run(&self, request: &QueryRequest, filter: &QueryFilter, limit: usize) -> QueryOutcome {
        // The enemy asks as itself and never for triggers.
        assert_eq!(filter.as_actor.as_deref(), Some("enemy"));
        assert_eq!(filter.triggers, TriggerPolicy::Ignore);
        assert!(matches!(request, QueryRequest::Ray { all: false, .. }));
        let hits = self
            .0
            .map(|(actor, distance)| QueryHit {
                actor: actor.to_string(),
                body: None,
                collider: "c".into(),
                subshape: 0,
                point: [distance, 0.0, 0.0],
                normal: [-1.0, 0.0, 0.0],
                distance,
                fraction: distance / 5.0,
                started_inside: false,
                trigger: false,
            })
            .into_iter()
            .collect();
        QueryOutcome::finish(hits, limit)
    }
}

fn sees(world: &Along, facing: Vec3) -> bool {
    let brain = BrainSpec {
        target: "player".to_string(),
        sight: 10.0,
        fov: 90.0,
        ..Default::default()
    };
    let decision = Decision {
        actor: "enemy",
        target_id: Some("player"),
        from: Vec3::ZERO,
        to: Some(Vec3::X * 5.0),
        facing,
        brain: &brain,
        mode: Mode::TwoD,
        occlusion: &Occlusion::default(),
        heard: OnceCell::new(),
        ready: true,
        sight: OnceCell::new(),
        seen: None,
        approach: None,
        walking: Cell::new(None),
    };
    query::with_service(world, 1, || decision.visible())
}

#[test]
fn sight_respects_range_cone_and_occlusion() {
    let clear = Along(Some(("player", 5.0)));
    assert!(sees(&clear, Vec3::X));
    // Behind the enemy, outside its cone.
    assert!(!sees(&clear, -Vec3::X));
    // Something solid stands in the way.
    assert!(!sees(&Along(Some(("wall", 2.0))), Vec3::X));
    // An empty line (the target has no collider) is a clear one.
    assert!(sees(&Along(None), Vec3::X));
}

#[test]
fn selector_discards_failed_branch_effects() {
    let brain = BrainSpec::default();
    let decision = Decision {
        actor: "enemy",
        target_id: None,
        from: Vec3::ZERO,
        to: None,
        facing: Vec3::X,
        brain: &brain,
        mode: Mode::TwoD,
        occlusion: &Occlusion::default(),
        heard: OnceCell::new(),
        ready: true,
        sight: OnceCell::new(),
        seen: None,
        approach: None,
        walking: Cell::new(None),
    };
    let tree = BehaviorNode::Selector {
        children: vec![
            BehaviorNode::Sequence {
                children: vec![BehaviorNode::Idle, BehaviorNode::NavigateToTarget],
            },
            BehaviorNode::Idle,
        ],
    };
    let mut effects = Vec::new();
    assert!(decision.eval(&tree, &mut effects, 0));
    assert!(effects.is_empty());
}

/// A wall along x = 2 in 3D with a gap above z = 1, between the enemy at
/// the origin and the player at x = 4.
struct Doorway {
    open: bool,
}

impl QueryService for Doorway {
    fn run(&self, request: &QueryRequest, _: &QueryFilter, limit: usize) -> QueryOutcome {
        let QueryRequest::Ray { from, to, .. } = request else {
            return QueryOutcome::failed("rays only");
        };
        let (a, b) = (Vec3::from_array(*from), Vec3::from_array(*to));
        let mut hits = Vec::new();
        if (a.x < 2.0) != (b.x < 2.0) {
            let t = (2.0 - a.x) / (b.x - a.x);
            let point = a.lerp(b, t);
            if !self.open || point.z < 1.0 {
                hits.push(QueryHit {
                    actor: "wall".into(),
                    body: None,
                    collider: "w".into(),
                    subshape: 0,
                    point: point.to_array(),
                    normal: [-(b.x - a.x).signum(), 0.0, 0.0],
                    distance: a.distance(b) * t,
                    fraction: t,
                    started_inside: false,
                    trigger: false,
                });
            }
        }
        QueryOutcome::finish(hits, limit)
    }
}

#[test]
fn hearing_follows_the_opening_and_the_loudness_bar() {
    let brain = BrainSpec {
        target: "player".to_string(),
        ..Default::default()
    };
    let occlusion = Occlusion {
        enabled: true,
        ..Occlusion::default()
    };
    let decide = |open: bool, node: BehaviorNode| {
        let decision = Decision {
            actor: "enemy",
            target_id: Some("player"),
            from: Vec3::ZERO,
            to: Some(Vec3::X * 4.0),
            facing: Vec3::X,
            brain: &brain,
            mode: Mode::ThreeD,
            occlusion: &occlusion,
            heard: OnceCell::new(),
            ready: true,
            sight: OnceCell::new(),
            seen: None,
            approach: None,
            walking: Cell::new(None),
        };
        let mut effects = Vec::new();
        let ok = query::with_service(&Doorway { open }, 1, || {
            decision.eval(&node, &mut effects, 0)
        });
        (ok, effects)
    };
    let hear = |loudness| BehaviorNode::CanHearTarget { loudness };
    // Through the wall it is muffled and quiet; round the opening, louder.
    assert!(decide(false, hear(40.0)).0);
    assert!(!decide(false, hear(60.0)).0);
    assert!(decide(true, hear(60.0)).0);
    // Walking toward the sound heads through the opening, not the wall.
    let (ok, effects) = decide(true, BehaviorNode::NavigateToSound);
    assert!(ok);
    let Some(Effect::NavigateTo { target, .. }) = effects.first() else {
        panic!("expected a NavigateTo, got {effects:?}");
    };
    assert!(
        (target[0] - 2.0).abs() < 0.5 && target[2] >= 1.0,
        "{target:?}"
    );
}

mod world;

mod doorway;
