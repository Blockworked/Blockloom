//! Keep the typed script methods in sync with declared verbs.

use blockloom_core::verbs;

fn check(path: &str, current: &str, next: &str, what: &str) {
    if std::env::var_os("BLESS").is_some() {
        std::fs::write(path, next).unwrap();
    } else {
        assert!(next == current, "{what} is stale; rerun with BLESS=1");
    }
}

#[test]
fn the_script_prelude_carries_a_method_per_verb() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/script/verbs_gen.rs");
    let current = std::fs::read_to_string(path).unwrap_or_default();
    check(
        path,
        &current,
        &verbs::render_prelude(),
        "script/verbs_gen.rs",
    );
}
