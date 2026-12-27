//! Run each project's own data through both module hosts.
use super::*;

struct Game {
    _project: tempfile::TempDir,
    local: NativeModule,
    guest: Option<PortableModule>,
    tools: Value,
}

impl Game {
    fn open(name: &str) -> Self {
        let src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("samples/shape-games")
            .join(name);
        let mut settings = read(&src.join("world.json"));
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let set = settings["block_set"].as_str().unwrap();
        let defs = read(&src.join(set));
        for asset in std::iter::once(set)
            .chain(
                defs["blocks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|b| b.as_str().unwrap()),
            )
            .chain(settings["worldgen_file"].as_str())
        {
            let path = root.join(asset);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::copy(src.join(asset), path).unwrap();
        }
        settings.as_object_mut().unwrap().extend(
            json!({
                "seed":221,"min_cell":[-32,0,-32],"size":[64,32,64],
                "streamed":true,"stream_center":[-0.5,2.,6.5],"stream_radius":1,
                "vertical_radius":0,"lighting":false,"ticks":false,
                "pages_per_tick":2,"persistent":false
            })
            .as_object()
            .unwrap()
            .clone(),
        );
        let mut game = Self {
            local: native(root),
            guest: portable(root),
            tools: read(&src.join("tools.json")),
            _project: project,
        };
        game.call(
            "world.start",
            json!({"resources":[{"type_id":"world","payload":settings}]}),
        );
        for _ in 0..8 {
            if game.call("stream", json!({"x":-0.5,"y":2,"z":6.5}))["pending"] == 0 {
                return game;
            }
        }
        panic!("Stream not ready in {name}");
    }

    fn call(&mut self, op: &str, args: Value) -> Value {
        let result = self
            .local
            .call_json(op, &args)
            .unwrap_or_else(|e| panic!("{op}: {e}"));
        if let Some(guest) = &mut self.guest {
            let other = guest
                .call_json(op, &args)
                .unwrap_or_else(|e| panic!("{op}: {e}"));
            assert_eq!(result, other, "{op}");
        }
        result
    }

    fn cell(&mut self, [x, y, z]: [i32; 3]) -> Value {
        self.call("get", json!({"x":x,"y":y,"z":z}))
    }

    fn save(&mut self) -> Value {
        self.call("world.save", json!({}))
    }

    fn apply(
        &mut self,
        name: &str,
        [x, y, z]: [f64; 3],
        down: bool,
        expected: &str,
        changed: usize,
    ) {
        let (dy, dz) = if down { (-1, 0) } else { (0, -1) };
        let hit = self.call(
            "surface_pick",
            json!({"x":x,"y":y,"z":z,"dx":0,"dy":dy,"dz":dz,"reach":12}),
        );
        assert_eq!(hit["status"], "hit", "{name} {hit}");
        let args =
            json!({"actor":"player","pick":hit["value"],"rule":self.tools[name].to_string()});
        let result = self.call("surface_edit", args);
        assert_eq!(result["status"], expected, "{name} {result}");
        assert_eq!(result["changed"], changed);
        let info = self.call("edit_info", json!({"actor":"player","back":0.0}));
        assert_eq!(info["value"]["status"], expected);
        assert_eq!(info["value"]["changed"], changed);
    }

    fn round_trip(&mut self, prior: Value) {
        let edited = self.save();
        assert_ne!(edited, prior);
        self.call("edit_history", json!({"direction":"undo"}));
        assert_eq!(self.save(), prior);
        self.call("edit_history", json!({"direction":"redo"}));
        assert_eq!(self.save(), edited);
        self.call("world.restore", edited.clone());
        assert_eq!(self.save(), edited);
        assert_eq!(
            self.call("edit_info", json!({"actor":"player"}))["value"]["status"],
            "none"
        );
    }
}

#[test]
fn builder_places_two_models_and_notches_the_quarter_board() {
    let mut game = Game::open("builder");
    game.apply("Floor", [-0.5, 1.125, 3.5], false, "accepted", 2);
    assert_eq!(game.cell([-1, 1, -1])["material"], 41);
    assert_eq!(game.cell([-3, 1, 1])["material"], 0);
    let floor = game.save();
    game.apply("Floor", [0.5, 1.125, 3.5], false, "rejected", 0);
    assert_eq!(game.save(), floor);
    game.apply("Roof", [0.5, 6., -2.5], true, "accepted", 2);
    assert_eq!(game.cell([0, 4, -3])["shape"], "yard:awning west");
    assert_eq!(game.cell([2, 1, 1])["material"], 0);
    let whole = game.save();
    game.apply("Chisel", [-0.56, 4., -0.56], true, "accepted", 1);
    game.round_trip(whole);
    let saved = game.save();
    let cut = &saved["state"]["grid"]["carved"][0];
    assert_eq!(cut["cell"], json!([-1, 1, -1]));
    let occupied: u32 = cut["host"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_u64().unwrap().count_ones())
        .sum();
    assert_eq!(occupied, 127);
}

#[test]
fn quarry_rejects_the_wrong_grade_and_full_tray_before_charging_the_drill() {
    let mut game = Game::open("quarry");
    assert_eq!(game.cell([-1, 2, -2])["material"], 51);
    assert_eq!(game.cell([1, 2, -2])["material"], 50);
    let initial = game.save();
    let rich = [-0.5, 2.5, 4.5];
    game.apply("Drill", [1.5, 2.5, 4.5], false, "rejected", 0);
    game.apply("Drill", rich, false, "occupied", 0);
    assert_eq!(game.save(), initial);
    game.apply("Unpack", [2.5, 4., 1.5], true, "accepted", 1);
    let clear = game.save();
    game.apply("Drill", rich, false, "accepted", 4);
    let mined = game.save();
    game.apply("Drill", [-2.5, 2.5, 4.5], false, "rejected", 0);
    assert_eq!(game.save(), mined);
    game.round_trip(clear);
    for (at, id) in [
        ([-1, 2, -2], 0),
        ([-3, 1, 1], 0),
        ([-3, 2, -2], 51),
        ([1, 1, 1], 53),
        ([2, 1, 1], 53),
    ] {
        assert_eq!(game.cell(at)["material"], id);
    }
}
