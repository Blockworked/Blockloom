// Include this test in the existing 515 bodies test module. It uses that module's meadow.
#[test]
fn marked_530_foot_returns_and_contributes_after_reload() {
    use blockloom_core::living::{Id, state::field_of};
    use sha2::{Digest, Sha256};
    use std::fs;

    const FOOT: &str = "leg.0l/foot.0";
    let dir = std::path::PathBuf::from(std::env::var_os("BLOCKLOOM_KIT_FOOT").unwrap());
    let source = blockloom_core::project::read_project_dir(&dir).unwrap();
    let read =
        |name| -> Value { serde_json::from_slice(&fs::read(dir.join(name)).unwrap()).unwrap() };
    let rig = read("rig.json");
    let support: Vec<_> = rig["roles"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, v)| v["function"] == "Support")
        .collect();
    assert_eq!(support.len(), 1);
    let slot = support[0].0.as_str();
    let key = read("looks.json");
    assert_eq!(key["family"], rig["family"]);
    assert_eq!(key["profile"], "Smooth");
    let digest = key["digest"].as_str().unwrap();
    assert!(digest.len() == 64 && digest.bytes().all(|c| c.is_ascii_hexdigit()));
    let index = fs::read(dir.join(format!("assets/creatures/editions/{digest}.json"))).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&index)), digest);
    let index: Value = serde_json::from_slice(&index).unwrap();
    assert_eq!(index["slots"][slot]["part"]["function"], "Support");
    assert_eq!(
        index["slots"][slot]["mm"],
        json!([[-70, -70, -70], [70, 70, 70]])
    );
    let ink = read("surfaces.json")["parts"][slot]["stencil"].clone();
    assert_eq!(ink["locked"], true);
    assert!(ink["points"].as_array().unwrap().len() >= 3);
    let mut template = source
        .actor(rig["roles"][slot]["actor"].as_str().unwrap())
        .unwrap()
        .clone();
    assert!(template.components.remove("Collider"));
    template.components.set_visible(false);
    let Some(marked @ Visual::Model { path, .. }) = template.visual() else {
        panic!("the accepted look must be a model")
    };
    let marked = marked.clone();
    assert_eq!(index["slots"][slot]["visual"], json!(marked));
    let bytes = fs::read(dir.join(path)).unwrap();
    assert_eq!(
        path,
        &format!("assets/creatures/{:x}.glb", Sha256::digest(&bytes))
    );
    assert!(bytes.windows(8).any(|b| b == b"\x89PNG\r\n\x1a\n"));

    let mut project = meadow(
        family(Kit::Crawler, |f| {
            let foot = f.recipe.parts.iter_mut().find(|p| p.id == "foot").unwrap();
            foot.look = template.id.clone();
        }),
        json!([]),
    );
    project.actors.push(template);
    let dir = tempfile::tempdir().unwrap();
    let save = dir.path().join("foot.json");
    let mut app = game(project.clone(), Some(&save));
    let inspect = |app: &App| {
        let all = shown(app);
        assert_eq!(all.len(), 1);
        let one = &all[0];
        sound(app, one);
        let result = world(app, |w| {
            let c = &w.creatures().unwrap().all[&one.who];
            let part = c.parts.iter().find(|p| p.path == FOOT).map(|p| p.number);
            assert_eq!(c.plan.parts[c.plan.find(FOOT).unwrap()].size, [140; 3]);
            let state = w.state();
            let word = state
                .tables
                .words
                .find(&Id::parse("trait_speed").unwrap())
                .unwrap();
            let speed = field_of(&state.entities[one.who as usize].fields, word)
                .unwrap()
                .number();
            (part, speed, c.revision)
        });
        let attached = one.actors.iter().filter(|(p, _)| p == FOOT).count();
        assert_eq!(attached, usize::from(result.0.is_some()));
        if attached == 1 {
            let id = actor_of(one, FOOT);
            let part = app.world().non_send::<Engine>().actor(&id).unwrap();
            assert!(part.visible());
            assert_eq!(part.visual(), Some(&marked));
            assert!(
                app.world()
                    .resource::<Constraints>()
                    .held(&id, JOINT)
                    .is_some_and(|h| !h.broken)
            );
        }
        result
    };

    wait(&mut app, 1.);
    let first = inspect(&app);
    let old = actor_of(&shown(&app)[0], FOOT);
    ask(&app, json!([{"do":"hurt","part":"leg.0l","amount":"99"}])).unwrap();
    wait(&mut app, 2.);
    let lost = inspect(&app);
    assert_eq!(lost.0, None);
    assert_eq!(first.1 - lost.1, 170);
    assert!(lost.2 > first.2);
    drop(app);

    let mut app = game(project.clone(), Some(&save));
    wait(&mut app, 1.);
    assert_eq!(inspect(&app), lost);
    ask(&app, json!([{"do":"mend"},{"do":"salvage","heaps":"9"}])).unwrap();
    ask(&app, json!([{"do":"mend"}])).unwrap();
    wait(&mut app, 3.);
    let back = inspect(&app);
    assert!(back.0.unwrap() > first.0.unwrap());
    assert_eq!(first.1, back.1);
    assert!(back.2 > lost.2);
    assert_ne!(actor_of(&shown(&app)[0], FOOT), old);
    drop(app);

    let mut app = game(project, Some(&save));
    wait(&mut app, 1.);
    assert_eq!(inspect(&app), back);
    let root = actor_of(&shown(&app)[0], "");
    let foot = actor_of(&shown(&app)[0], FOOT);
    let (mut base, mut toe) = (at(&app, &root), at(&app, &foot));
    let (mut travel, mut motion) = (0., 0.);
    for _ in 0..24 {
        wait(&mut app, 0.5);
        let (b, t) = (at(&app, &root), at(&app, &foot));
        travel += (b - base).with_y(0.).length();
        motion += (t - b - (toe - base)).length();
        (base, toe) = (b, t);
    }
    assert_eq!(inspect(&app), back);
    assert!(travel > 1.5 && motion > 0.05);
    println!(
        "530 in 515 {first:?} to {lost:?} to {back:?}, post-load travel {travel:.3} m, foot motion {motion:.3} m"
    );
}
