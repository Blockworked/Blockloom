use super::*;
use blockloom_core::{
    checkpoint_room::{self, Scenario, Spec},
    pack,
    project::{self, Project},
    sync,
};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Resource)]
pub(super) enum Source {
    Sample,
    Preview {
        dir: PathBuf,
        revision: u64,
        owner: (u32, String),
        receipt: String,
        project: Box<Project>,
        stopped: Arc<AtomicBool>,
    },
    Export {
        path: PathBuf,
        receipt: String,
    },
}

impl Source {
    pub(super) fn current(&self, reading: bool) -> bool {
        match self {
            Self::Sample => true,
            Self::Export { path, receipt } => {
                !reading || pack::checkpoint_receipt(path).as_ref() == Ok(receipt)
            }
            Self::Preview {
                dir,
                revision,
                owner,
                project,
                stopped,
                ..
            } => {
                !stopped.load(Ordering::Acquire)
                    && sync::read_revision(dir) == *revision
                    && sync::read_lock(dir).is_some_and(|lock| {
                        lock.pid == owner.0
                            && lock.session == owner.1
                            && if cfg!(target_os = "linux") {
                                sync::pid_alive(lock.pid)
                            } else {
                                sync::lock_is_live(&lock)
                            }
                    })
                    && (!reading || load(dir).is_ok_and(|p| p == **project))
            }
        }
    }
}

// Recheck before admission, then again before projecting any historical data.
pub(super) fn fence<S: Stage>(
    source: Option<Res<Source>>,
    mut game: ResMut<Game<S>>,
    mut exit: MessageWriter<AppExit>,
    mut cameras: Query<&mut Camera>,
    mut controls: Query<&mut Control>,
    mut ghosts: Query<(&art::Ghost, &mut Transform, &mut Visibility), Without<ActorId>>,
    mut crates: Query<
        &mut Visibility,
        (
            Or<(With<art::Cargo>, With<scene::Layer>)>,
            Without<art::Ghost>,
        ),
    >,
    mut labels: Query<&mut Text2d>,
) {
    let Some(source) = source else { return };
    let reading =
        game.is_changed() || game.archive.is_some() || game.session.observation().is_some();
    if game.revoked || game.session.requires_reopen() || !source.current(reading) {
        game.revoked = true;
        game.command = None;
        game.archive = None;
        game.session.set_access(Access::Closed);
        game.session.enable_travel(false);
        if !game.session.requires_reopen() {
            game.error = Some("Project permission changed: reopen the saved room".into());
        }
        art::ghosts(None, &mut ghosts);
        for mut visible in &mut crates {
            *visible = Visibility::Hidden;
        }
        for mut text in &mut labels {
            text.0.clear();
        }
        for mut control in &mut controls {
            control.0 = None;
        }
        for mut camera in &mut cameras {
            camera.is_active = false;
        }
        exit.write(AppExit::Success);
    }
}

fn load(dir: &Path) -> Result<Project, String> {
    for file in ["plugins.lock", "plugins.json", "plugins.local.json"] {
        if !dir
            .join(file)
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Err(
                "Unsupported plugin state: remove plugin configuration from the room".into(),
            );
        }
    }
    checkpoint_room::prepare(&project::read_project_dir(dir)?, dir)
}

pub(crate) fn preview(args: &[String]) -> Result<(), String> {
    let [dir, id, revision, receipt] = args else {
        return Err("Incomplete preview: launch from the current editor".into());
    };
    let dir = PathBuf::from(dir);
    let revision = revision
        .parse::<u64>()
        .map_err(|_| "Bad revision: save and reopen the room")?;
    let project = load(&dir)?;
    let lock = sync::read_lock(&dir).ok_or("No project owner: reopen in the editor")?;
    if checkpoint_room::preview_receipt(&project, lock.pid, &lock.session, revision)? != *receipt {
        return Err("Preview changed before launch: reopen and play the current recipe".into());
    }
    let owner = (lock.pid, lock.session);
    let stopped = Arc::new(AtomicBool::new(false));
    let source = Source::Preview {
        dir,
        revision,
        owner,
        receipt: receipt.clone(),
        project: Box::new(project.clone()),
        stopped: stopped.clone(),
    };
    if revision == 0 || *id != project.id || !source.current(true) {
        return Err("Stale preview: save and reopen the room".into());
    }
    std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = [0; 512];
        while let Ok(1..) = std::io::stdin().read(&mut buf) {}
        stopped.store(true, Ordering::Release);
    });
    let key = format!("{id}/preview");
    start(&[], &key, project, source)
}

pub(crate) fn exported(project: &Project, dir: &Path, args: &[String]) -> Result<(), String> {
    let path = pack::pack_path(dir);
    let receipt = pack::checkpoint_receipt(&path)?;
    if &pack::GamePack::read(&path)?.project != project
        || pack::checkpoint_receipt(&path)? != receipt
    {
        return Err("Pack changed: restart the offline player".into());
    }
    let args = if args.first().is_some_and(|s| s == "--play") {
        args.get(2..).unwrap_or_default()
    } else {
        args
    };
    let key = format!("{}/player", project.id);
    start(
        args,
        &key,
        project.clone(),
        Source::Export { path, receipt },
    )
}

pub(crate) fn sample(args: &[String], supply: bool) -> Result<(), String> {
    if !std::env::var_os("BLOCKLOOM_DATA_DIR").is_some_and(|p| Path::new(&p).is_absolute()) {
        return Err("Sample needs a separate profile: set BLOCKLOOM_DATA_DIR to an absolute scratch directory".into());
    }
    let mut project = checkpoint_room::create(
        if supply { "Mill run" } else { "River post" },
        Spec {
            scenario: if supply {
                Scenario::Supply
            } else {
                Scenario::Bridge
            },
            archive: true,
            import: true,
            travel: true,
            export_archive: false,
        },
    )?;
    project.id = if supply {
        "dc146a66539c48478363343e934bbf05"
    } else {
        "453d95c0e824401a86957bd78cdf6a12"
    }
    .into();
    start(
        args,
        if supply { "supply" } else { "bridge" },
        project,
        Source::Sample,
    )
}

fn start(args: &[String], key: &str, project: Project, source: Source) -> Result<(), String> {
    let dir = project::data_dir().join("checkpoints").join(key);
    let bindings = checkpoint_room::bindings(&project)?;
    let spec = project.checkpoint.as_ref().unwrap();
    if spec.scenario == Scenario::Scene {
        let version = checkpoint_room::scene::version(&project)?;
        let initial = scene::State::start(&project, &version)?;
        return run(
            args,
            &dir.join(version),
            &project,
            source,
            "Start",
            initial.clone(),
            |cut| cut.matches(&initial, &bindings),
            |app, session| scene::install(app, session, &project),
        );
    }
    let supply = spec.scenario == Scenario::Supply;
    let mut room = Room::start();
    room.project = project.id.clone();
    if supply {
        room.supply = Some(LivingRoom::new()?);
    }
    run(
        args,
        &dir,
        &project,
        source,
        "Crossing",
        room,
        |cut| cut.project == project.id && cut.supply.is_some() == supply,
        install,
    )
}

fn run<S: Stage>(
    args: &[String],
    dir: &Path,
    project: &Project,
    source: Source,
    name: &str,
    initial: S,
    matches: impl Fn(&S) -> bool,
    mount: impl FnOnce(&mut App, Session<S>),
) -> Result<(), String> {
    let spec = project.checkpoint.as_ref().unwrap();
    let explicit = args.first().is_some_and(|s| s == "--new");
    let args = &args[usize::from(explicit)..];
    if !args.is_empty() && args[0] != "--batch" {
        return Err("Unsupported room option: use [--new] [--batch commands...]".into());
    }
    let create = explicit
        || (!matches!(source, Source::Sample)
            && dir
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound));
    if !source.current(true) {
        return Err("Room permission changed: restart from the current project".into());
    }
    let mut session = if create {
        Session::create_if(dir, name, initial, || source.current(true))?
    } else {
        Session::open(dir).map_err(|e| format!("{e}. For a new profile use --new"))?
    };
    for b in session.branches() {
        for cut in b.checkpoints.iter().chain(b.head()) {
            if !matches(&cut.state) {
                return Err("Save belongs to another room: restore its matching profile".into());
            }
        }
    }
    session.set_access(if !spec.archive {
        Access::Closed
    } else if spec.import {
        Access::Import
    } else {
        Access::Read
    });
    session.enable_travel(spec.travel);
    if let Source::Preview { receipt, .. } = &source {
        if !source.current(true) {
            return Err("Preview changed during startup: reopen the current room".into());
        }
        println!("checkpoint-preview-v1 {receipt}");
        std::io::Write::flush(&mut std::io::stdout()).map_err(|e| e.to_string())?;
    }
    let mut app = App::new();
    if args.is_empty() {
        view::install::<S>(&mut app, &project.name);
    }
    app.insert_resource(source);
    mount(&mut app, session);
    app.world_mut().resource_mut::<Game<S>>().bindings = checkpoint_room::bindings(project)?;
    if args.is_empty() {
        if !app.run().is_success() {
            return Err("Room stopped: check the display and GPU".into());
        }
    } else {
        batch::<S>(&mut app, &args[1..])?;
    }
    Ok(())
}
