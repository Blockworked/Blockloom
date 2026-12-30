//! A material recipe can never silently join a match with the arena rules.
use blockloom_core::{
    matter::FieldSpec,
    multiplayer::cohort::{Arena, Profile, Rules},
    project::{self, Project},
    scene::Mode,
};

#[test]
fn material_recipes_are_outside_both_integer_profiles() {
    for profile in [Profile::Confirmed, Profile::Rollback] {
        let mut game = Project::starter("Water", Mode::TwoD);
        game.actors.clear();
        let rules = Rules {
            profile,
            arena: Arena::default(),
        };
        game.multiplayer.enabled = true;
        game.multiplayer.cohort = Some(rules.clone());
        rules.manifest(&game, [1; 32], "assets").unwrap();

        // Nothing else changes, even the Living switch stays off.
        game.living.materials = Some(FieldSpec::demo());
        let dir = tempfile::tempdir().unwrap();
        project::save_project(&game, dir.path()).unwrap();
        let mut saved = project::read_project_dir(dir.path()).unwrap();
        assert_eq!(saved.living, game.living);
        assert!(rules.manifest(&saved, [1; 32], "assets").is_err());
        let recipe = saved.living.materials.take();
        rules.manifest(&saved, [1; 32], "assets").unwrap();
        saved.living.materials = recipe;

        saved.living.enabled = true;
        saved.living.regions = serde_json::from_value(serde_json::json!([
            {"id":"yard","fields":{"valve":0,"dig":0,"heat":0,"return":0}}
        ]))
        .unwrap();
        assert!(rules.validate_project(&saved).is_err());
        assert!(rules.manifest(&saved, [1; 32], "assets").is_err());
        assert!(blockloom_core::pack::validate_native_physics(&saved).is_err());
        saved.multiplayer.cohort = None;
        blockloom_core::pack::validate_native_physics(&saved).unwrap();
    }
}
