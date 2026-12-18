use super::super::model::pages;
use super::draft::{Layer, commands, load, read};
use blockloom_app::{AppHandle, Backend};
use blockloom_core::{
    cloud_layers::{Brush, CloudLayer, PaintTool},
    project::Project,
    scene::Mode,
};
use serde_json::json;
use std::path::Path;

#[test]
fn layers_only_show_in_3d_and_validate_drafts() {
    for mode in [Mode::TwoD, Mode::ThreeD] {
        let project = json!(Project::starter("Clouds", mode));
        let pages = pages(&project);
        assert_eq!(
            pages
                .iter()
                .filter(|p| p.matches("paint cloud layers"))
                .count(),
            usize::from(mode == Mode::ThreeD)
        );
    }
    let mut layer = Layer::new(CloudLayer::default());
    for (key, value) in [
        ("spin", "3"),
        ("pivot.1", "8"),
        ("sun_tint", "#ffeecc"),
        ("seed", "9"),
    ] {
        layer
            .fields
            .iter_mut()
            .find(|f| f.key == key)
            .unwrap()
            .draft = value.into();
    }
    let data = layer.data().unwrap();
    assert_eq!(data.pivot, [0., 8.]);
    assert_eq!(data.seed, 9);
    assert_eq!(data.sun_tint, "#FFEECC");
    layer
        .fields
        .iter_mut()
        .find(|f| f.key == "coverage")
        .unwrap()
        .draft = "NaN".into();
    assert!(layer.data().is_err());
}

#[test]
fn strokes_are_staged_and_source_images_survive_reindex_undo_and_reopen() {
    const CHILD: &str = "BLOCKLOOM_CLOUD_TEST";
    let Some(dir) = std::env::var_os(CHILD) else {
        let root = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, root.path())
            .env("HOME", root.path())
            .env("BLOCKLOOM_DATA_DIR", root.path())
            .status()
            .unwrap();
        assert!(status.success());
        return;
    };
    let root = Path::new(&dir);
    let path = root.join("Layers");
    let backend = Backend::start(AppHandle::new(|_| {}));
    let run = |name: &str, args| {
        backend
            .dispatch(name, args)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    run(
        "create_project",
        json!({"name":"Layers","mode":"ThreeD","location":root}),
    );
    let project = || run("get_state", json!({}))["project"].take();
    let initial = read(&project()).unwrap();
    let asset = "assets/clouds/layer-2.png";
    std::fs::create_dir_all(path.join("assets/clouds")).unwrap();
    image::GrayImage::new(128, 128)
        .save(path.join(asset))
        .unwrap();
    let original = std::fs::read(path.join(asset)).unwrap();
    let data = CloudLayer {
        coverage_texture: asset.into(),
        ..Default::default()
    };
    let mut l = Layer::new(data.clone());
    l.pixels = Some(load(&path, &data).unwrap());
    let brush = Brush {
        strength: 1.,
        ..Default::default()
    };
    l.begin(brush, [0.99, 0.2]);
    l.extend([0.48, 0.2]);
    let first = l.pixels.clone().unwrap();
    l.begin(
        Brush {
            tool: PaintTool::Eraser,
            ..brush
        },
        [0.6, 0.2],
    );
    assert_ne!(*l.pixels.as_ref().unwrap(), first);
    l.undo();
    assert_eq!(*l.pixels.as_ref().unwrap(), first);
    let layers = [Layer::new(CloudLayer::default()), l];
    assert!(!path.join("assets/clouds/layer-2 2.png").exists());
    image::GrayImage::from_pixel(128, 128, image::Luma([255]))
        .save(path.join(asset))
        .unwrap();
    assert!(
        commands(&initial, &layers, &project(), &path)
            .unwrap_err()
            .contains("coverage image changed")
    );
    std::fs::write(path.join(asset), &original).unwrap();
    let edits = commands(&initial, &layers, &project(), &path).unwrap();
    assert_eq!(edits.len(), 2);
    for (name, args) in edits {
        run(name, args);
    }
    assert!(commands(&initial, &layers, &project(), &path).is_err());
    let painted = read(&project()).unwrap().pop().unwrap();
    assert_ne!(painted.coverage_texture, asset);
    assert_eq!(first, load(&path, &painted).unwrap());
    run("set_cloud_layers", json!({"layers":[painted]}));
    let mut layer = Layer::new(painted.clone());
    layer.pixels = Some(first.clone());
    layer.begin(
        Brush {
            tool: PaintTool::Eraser,
            ..brush
        },
        [0.52, 0.2],
    );
    let second = layer.pixels.clone().unwrap();
    assert_ne!(first, second);
    for (name, args) in commands(&read(&project()).unwrap(), &[layer], &project(), &path).unwrap() {
        run(name, args);
    }
    assert_eq!(load(&path, &painted).unwrap(), second);
    run("undo", json!({}));
    assert_eq!(load(&path, &painted).unwrap(), first);
    run("redo", json!({}));
    run("close_project", json!({}));
    run("open_project", json!({"path":path}));
    let last = read(&project()).unwrap().pop().unwrap();
    assert_eq!(last.revision, 2);
    assert_eq!(last.coverage_texture, painted.coverage_texture);
    assert_eq!(load(&path, &last).unwrap(), second);
    assert_eq!(std::fs::read(path.join(asset)).unwrap(), original);
}
