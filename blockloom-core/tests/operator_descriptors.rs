//! Blockloom's sensing reporters as blockstitch describes them, and the
//! copy the editor's Blocks.qml carries (`BLESS=1` rewrites it).

use blockloom_core::value::{
    host_operator_descriptors, register_blockloom_operators, render_descriptors_qml,
    replace_generated,
};

#[test]
fn every_reporter_has_a_slot_per_arg() {
    register_blockloom_operators();
    for d in host_operator_descriptors() {
        assert_eq!(d.args.len(), d.arity, "{}", d.kind);
    }
}

#[test]
fn player_keys_use_the_selected_seat_and_ignore_disconnected_controls() {
    use blockloom_core::{
        input::ActionSense,
        sense::{self, Sensors},
        value::{Evaluated, Op, Value},
    };
    register_blockloom_operators();
    let descriptor = host_operator_descriptors()
        .into_iter()
        .find(|d| d.kind == "PlayerKeyDown")
        .unwrap();
    let down = |n, key: &str| {
        Value::op(
            Op::from_name("PlayerKeyDown"),
            vec![Value::number(n), Value::text(key)],
        )
        .eval()
        .unwrap()
    };
    let mut snapshot = Sensors::default();
    snapshot.keys.insert("space".into());
    snapshot.guest_players.push(2);
    snapshot.guest_keys.insert(2, ["right arrow".into()].into());
    sense::publish(snapshot.clone());
    assert_eq!(descriptor.fresh_value().eval(), Ok(Evaluated::Bool(true)));
    assert_eq!(down(1., "space"), Evaluated::Bool(true));
    assert_eq!(down(2., "space"), Evaluated::Bool(false));
    assert_eq!(down(1., "right arrow"), Evaluated::Bool(false));
    assert_eq!(down(2.5, "right arrow"), Evaluated::Bool(false));
    snapshot.guest_players.clear();
    sense::publish(snapshot.clone());
    assert_eq!(down(2., "right arrow"), Evaluated::Bool(false));

    snapshot.guest_players.push(2);
    snapshot.guest_keys.clear();
    snapshot.actions.insert(
        "Move P2".into(),
        ActionSense {
            vector: [-1., 1.],
            ..Default::default()
        },
    );
    snapshot.actions.insert(
        "Jump P2".into(),
        ActionSense {
            held: true,
            ..Default::default()
        },
    );
    sense::publish(snapshot);
    assert_eq!(down(2., "left arrow"), Evaluated::Bool(true));
    assert_eq!(down(2., "down arrow"), Evaluated::Bool(false));
    assert_eq!(down(2., "up arrow"), Evaluated::Bool(true));
    assert_eq!(down(2., "space"), Evaluated::Bool(true));
}

#[test]
fn blocks_qml_carries_the_current_table() {
    register_blockloom_operators();
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../blockloom-qt/qml/Blocks.qml"
    );
    let text = std::fs::read_to_string(path).unwrap();
    let block = format!(
        "    readonly property var hostDescriptors: {}",
        render_descriptors_qml(&host_operator_descriptors(), "    ")
    );
    let next = replace_generated(
        &text,
        "// BEGIN GENERATED operator descriptors",
        "// END GENERATED operator descriptors",
        &block,
    )
    .expect("markers in Blocks.qml");
    if std::env::var_os("BLESS").is_some() {
        std::fs::write(path, &next).unwrap();
    } else {
        assert!(
            next == text,
            "Blocks.qml's operator table is stale; rerun with BLESS=1"
        );
    }
}
