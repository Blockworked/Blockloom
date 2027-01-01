use crate::updates::Message;
use blockloom_app::{AppHandle, Backend, Event};
use serde_json::{Value, json};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

pub type Command = (&'static str, Value);
pub enum PanelReply {
    CreatureKit(u64, Result<Value, String>),
    Skill(u64, Result<Value, String>),
    Layout(u64, Result<Value, String>),
    Loom(u64, Result<Value, String>),
    Machines(u64, Result<Value, String>),
    Planets(u64, Result<Value, String>),
    Systems(u64, Result<Value, String>),
    Captures(u64, Result<Value, String>),
    Creatures(u64, Result<Value, String>),
    Mcp(u64, Result<Value, String>),
    Scripts(u64, Result<Value, String>),
    Scene(u64, Result<Value, String>),
    Interface(u64, Result<Value, String>),
    Player(u64, Result<Value, String>),
    Assets(u64, Result<Value, String>),
    Plugins(u64, Result<Value, String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProblemsSource {
    Checks,
    Git,
}

pub struct ProblemsReply {
    pub source: ProblemsSource,
    pub token: u64,
    pub result: Result<Value, String>,
}

pub struct Reply {
    pub panel: Option<PanelReply>,
    pub activate: bool,
    pub messages: Vec<Message>,
    pub can_paste: bool,
    pub error: Option<String>,
    pub device: Option<crate::devices::Reply>,
    pub build: Option<crate::build_game::Reply>,
    pub problems: Option<ProblemsReply>,
}

// Keep fragments on the command worker so a cut finishes before the next actor selection.
pub(crate) fn dispatch(
    backend: &Backend,
    copied: &mut Option<Value>,
    name: &str,
    mut args: Value,
) -> Result<(), String> {
    match name {
        _ if args.get("_diagnostic").is_some() => {
            let label = args["_diagnostic"].as_str().unwrap_or(name);
            let (kind, answer) = match backend.dispatch(name, json!({})) {
                Ok(v) => ("info", v.to_string()),
                Err(e) => ("error", e),
            };
            let mut text: String = answer.chars().take(2000).collect();
            if text.len() != answer.len() {
                text.push('…');
            }
            backend.dispatch(
                "push_log",
                json!({"kind":kind, "text":format!("{label}: {text}")}),
            )?;
        }
        "import_project_icon" => crate::project_settings::import_icon(backend, args)?,
        "edit_interface" => crate::interface::dispatch(backend, args)?,
        "_gpui_prefab" => crate::sidebar::Inspector::edit_prefab(backend, args)?,
        "_gpui_component" => crate::sidebar::Inspector::edit_component(backend, args)?,
        "_gpui_appearance" => crate::sidebar::Inspector::edit_appearance(backend, args)?,
        "_gpui_use_asset" => {
            crate::assets::use_asset::apply(backend, args)?;
        }
        "_gpui_tile_settings" => crate::sidebar::Inspector::edit_tiles(backend, args)?,
        "show_game" => {
            backend.dispatch("set_preview_headless", json!({"headless":true}))?;
            backend.dispatch("set_preview_enabled", json!({"enabled":true}))?;
            backend.dispatch("open_world", json!({}))?;
        }
        "copy_instructions" | "cut_instruction" | "cut_strand" => {
            let fragment = backend.dispatch("copy_instructions", args.clone())?;
            *copied = Some(fragment);
            if name == "cut_strand" {
                backend.dispatch("remove_strand", args)?;
            } else if name == "cut_instruction" {
                backend.dispatch("remove_instruction", args)?;
            }
        }
        "paste_fragment" => {
            args["fragment"] = copied
                .clone()
                .ok_or("No blocks copied: copy a block first")?;
            backend.dispatch(name, args)?;
        }
        _ => {
            backend.dispatch(name, args)?;
            if matches!(name, "close_project" | "import_project") {
                *copied = None;
            }
        }
    }
    Ok(())
}

// Service the Hub on the ordered worker so an open cannot interleave with
// a local edit. The backend checks ownership and rejects requests while busy.
fn poll_hub(backend: &Backend) -> Result<bool, String> {
    let mut poll = backend.dispatch("hub_poll", json!({}))?;
    let request = poll["open"].take();
    if request.is_null() {
        return Ok(poll["focus"] == true);
    }
    let result = match request["action"].as_str() {
        Some("open") => backend.dispatch("open_project", json!({"path":request["path"]})),
        Some("create") => backend.dispatch("create_project", request["project"].clone()),
        _ => Err("Unknown Hub request: update Blockloom Hub".into()),
    };
    backend.dispatch(
        "hub_reply",
        json!({"id":request["id"], "error":result.err()}),
    )?;
    Ok(true)
}

pub fn start(
    _route: crate::ring::Route,
) -> (
    mpsc::Sender<Command>,
    async_channel::Receiver<Reply>,
    std::thread::JoinHandle<()>,
) {
    let (commands, jobs) = mpsc::channel::<Command>();
    let (send, replies) = async_channel::unbounded();
    let worker = std::thread::spawn(move || {
        let (publish, incoming) = mpsc::channel();
        // Subscribe only while a panel shows the running game.
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        let metrics = Arc::new(AtomicBool::new(false));
        let subscribed = metrics.clone();
        let handle = AppHandle::new(move |event| {
            if matches!(event, Event::State(_) | Event::Log(_) | Event::Blocks(_))
                || (matches!(event, Event::Status(_)) && subscribed.load(Ordering::Relaxed))
            {
                let _ = publish.send(event);
            }
        })
        .with_offscreen_preview();
        #[cfg(target_os = "linux")]
        let handle = handle.with_frame_sink(move |socket| _route.offer(socket));
        let backend = Backend::start(handle);
        backend.save_when_idle(Duration::from_millis(1500));
        let mut error = backend
            .dispatch("watch_blocks", json!({"on":crate::block_run::shown()}))
            .err();
        let mut copied = None;
        let mut can_paste = false;
        let mut device = None;
        let mut build = None;
        let mut problems = None;
        let mut panel = None;
        // Target discovery invokes external compilers. Keep edits and quit responsive
        // if the dialog closes before a toolchain probe finishes. Only the newest
        // still-open dialog can use the result of a queued scan.
        let (probe, requests) = mpsc::channel::<u64>();
        let (probed, platforms) = mpsc::channel();
        let scanner = backend.clone();
        let _scan = std::thread::Builder::new()
            .name("build-targets".into())
            .spawn(move || {
                while let Ok(first) = requests.recv() {
                    let token = requests.try_iter().last().unwrap_or(first);
                    let result = scanner.dispatch("list_build_targets", json!({}));
                    if probed
                        .send(crate::build_game::Reply { token, result })
                        .is_err()
                    {
                        break;
                    }
                }
            });
        let (observed, observations) = mpsc::channel();
        let (transferred, transfers) = mpsc::channel();
        let (published, publications) = mpsc::channel();
        let mut previews: Option<Result<crate::layout::worker::Worker, String>> = None;
        let mut messages = Vec::new();
        match backend
            .frontend_state()
            .and_then(|json| serde_json::from_str(&json).map_err(|e| e.to_string()))
        {
            Ok(first) => messages.push(first),
            Err(e) => error = Some(e),
        }
        let _ = blockloom_app::attach::serve_attach(backend.clone());
        let mut mcp = blockloom_app::mcp::Host::start(backend.clone());
        let mut last_sync = Instant::now();
        let mut last_poll = Instant::now();
        loop {
            let activate = if last_poll.elapsed() >= Duration::from_millis(1500) {
                last_poll = Instant::now();
                poll_hub(&backend).unwrap_or(false)
            } else {
                false
            };
            // The publisher emits under the backend lock. Decode here so callbacks
            // stay short and the UI never reparses the entire project after a drag.
            for event in incoming.try_iter() {
                let decoded = match event {
                    Event::State(json) => serde_json::from_str(&json),
                    Event::Status(json) => serde_json::from_str(&json).map(Message::Status),
                    Event::Log(json) => serde_json::from_str(&json).map(Message::Log),
                    Event::Blocks(json) => serde_json::from_str(&json).map(Message::Blocks),
                    _ => continue,
                };
                match decoded {
                    Ok(message) => messages.push(message),
                    Err(e) => error = Some(e.to_string()),
                }
            }
            if panel.is_none() {
                panel = publications.try_recv().ok();
            }
            if problems.is_none() {
                problems = transfers.try_recv().ok();
            }
            if build.is_none() {
                build = platforms.try_recv().ok();
            }
            if device.is_none() {
                device = observations.try_recv().ok();
            }
            if activate
                || !messages.is_empty()
                || can_paste != copied.is_some()
                || error.is_some()
                || device.is_some()
                || panel.is_some()
                || problems.is_some()
                || build.is_some()
            {
                can_paste = copied.is_some();
                // Drain edits queued before quit even if the window has already closed.
                let _ = send.send_blocking(Reply {
                    activate,
                    messages: std::mem::take(&mut messages),
                    can_paste,
                    error: error.take(),
                    device: device.take(),
                    build: build.take(),
                    problems: problems.take(),
                    panel: panel.take(),
                });
            }
            if last_sync.elapsed() >= Duration::from_secs(3) {
                let _ = backend.dispatch("sync_status", json!({}));
                last_sync = Instant::now();
            }
            match jobs.recv_timeout(Duration::from_millis(100)) {
                Ok(("quit", _)) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok((name, mut args))
                    if args.get("_assets").is_some() || args.get("_plugins").is_some() =>
                {
                    let assets = args.get("_assets").is_some();
                    let key = if assets { "_assets" } else { "_plugins" };
                    if let Some(token) = args
                        .as_object_mut()
                        .and_then(|args| args.remove(key))
                        .and_then(|id| id.as_u64())
                    {
                        // A proposal can take a minute to work out in its own
                        // player, and checks what it read before anything changes.
                        if args
                            .as_object_mut()
                            .is_some_and(|a| a.remove("_proposal").is_some())
                        {
                            let worker = backend.clone();
                            let sent = published.clone();
                            std::thread::spawn(move || {
                                let result = worker.dispatch(name, args);
                                let _ = sent.send(PanelReply::Plugins(token, result));
                            });
                            continue;
                        }
                        let result = if name == "_gpui_use_asset" {
                            crate::assets::use_asset::apply(&backend, args)
                        } else {
                            backend.dispatch(name, args)
                        };
                        panel = Some(if assets {
                            PanelReply::Assets(token, result)
                        } else {
                            PanelReply::Plugins(token, result)
                        });
                    }
                }
                Ok((name, mut args)) if args.get("_captures").is_some() => {
                    let taken = args.as_object_mut().and_then(|a| a.remove("_captures"));
                    let token = taken.and_then(|v| v.as_u64()).unwrap_or_default();
                    // Raw photos are read for nearly all of these.
                    let quick = ["edit_capture", "undo_capture", "create_capture"];
                    if quick.contains(&name) {
                        panel = Some(PanelReply::Captures(token, backend.dispatch(name, args)));
                    } else {
                        let (worker, sent) = (backend.clone(), published.clone());
                        std::thread::spawn(move || {
                            let result = worker.dispatch(name, args);
                            let _ = sent.send(PanelReply::Captures(token, result));
                        });
                    }
                }
                Ok((name, mut args)) if args.get("_creatures").is_some() => {
                    let taken = args.as_object_mut().and_then(|a| a.remove("_creatures"));
                    let token = taken.and_then(|v| v.as_u64()).unwrap_or_default();
                    // These work on a copy and can take a while.
                    if ["propose_creatures", "try_creature"].contains(&name) {
                        let (worker, sent) = (backend.clone(), published.clone());
                        std::thread::spawn(move || {
                            let result = worker.dispatch(name, args);
                            let _ = sent.send(PanelReply::Creatures(token, result));
                        });
                    } else {
                        panel = Some(PanelReply::Creatures(token, backend.dispatch(name, args)));
                    }
                }
                Ok((name, mut args)) if args.get("_planets").is_some() => {
                    let taken = args.as_object_mut().and_then(|a| a.remove("_planets"));
                    let token = taken.and_then(|v| v.as_u64()).unwrap_or_default();
                    // Looking one over grows its dig sites.
                    if name == "check_planet" {
                        let (worker, sent) = (backend.clone(), published.clone());
                        std::thread::spawn(move || {
                            let result = worker.dispatch(name, args);
                            let _ = sent.send(PanelReply::Planets(token, result));
                        });
                    } else {
                        panel = Some(PanelReply::Planets(token, backend.dispatch(name, args)));
                    }
                }
                Ok((name, mut args)) if args.get("_systems").is_some() => {
                    let taken = args.as_object_mut().and_then(|a| a.remove("_systems"));
                    let token = taken.and_then(|v| v.as_u64()).unwrap_or_default();
                    // These work on a copy and can take a while.
                    if ["check_star_system", "preview_star_system"].contains(&name) {
                        let (worker, sent) = (backend.clone(), published.clone());
                        std::thread::spawn(move || {
                            let result = worker.dispatch(name, args);
                            let _ = sent.send(PanelReply::Systems(token, result));
                        });
                    } else {
                        panel = Some(PanelReply::Systems(token, backend.dispatch(name, args)));
                    }
                }
                Ok((name, mut args)) if args.get("_machines").is_some() => {
                    let taken = args.as_object_mut().and_then(|a| a.remove("_machines"));
                    let token = taken.and_then(|v| v.as_u64()).unwrap_or_default();
                    // These work on a copy and can take a while.
                    let slow = [
                        "check_machine",
                        "offer_machines",
                        "repair_machine",
                        "try_machine",
                    ];
                    if slow.contains(&name) {
                        let (worker, sent) = (backend.clone(), published.clone());
                        std::thread::spawn(move || {
                            let result = worker.dispatch(name, args);
                            let _ = sent.send(PanelReply::Machines(token, result));
                        });
                    } else {
                        panel = Some(PanelReply::Machines(token, backend.dispatch(name, args)));
                    }
                }
                Ok((name, mut args))
                    if args.get("_scripts").is_some() || args.get("_scene_tool").is_some() =>
                {
                    let script = args.get("_scripts").is_some();
                    let key = if script { "_scripts" } else { "_scene_tool" };
                    if let Some(token) = args
                        .as_object_mut()
                        .and_then(|m| m.remove(key))
                        .and_then(|v| v.as_u64())
                    {
                        panel = Some(if script {
                            PanelReply::Scripts(
                                token,
                                crate::scripts::dispatch(&backend, name, args),
                            )
                        } else {
                            PanelReply::Scene(
                                token,
                                crate::scene_tools::dispatch(&backend, name, args),
                            )
                        });
                    }
                }
                Ok(("_skill", mut args)) => {
                    let result = if args["actors"].is_array() {
                        serde_json::from_value(args["actors"].take())
                            .map_err(|e| e.to_string())
                            .and_then(|actors| backend.skill_change(&args["base"], actors))
                    } else {
                        backend.skill_snapshot()
                    };
                    panel = Some(PanelReply::Skill(args["id"].as_u64().unwrap_or(0), result));
                }
                Ok(("layout_cancel", mut args)) => {
                    if let Some(id) = args
                        .as_object_mut()
                        .and_then(|m| m.remove("_layout"))
                        .and_then(|v| v.as_u64())
                        && let Some(Ok(worker)) = &previews
                    {
                        worker.cancel(id);
                    }
                    let _ = backend.dispatch("layout_cancel", args);
                }
                Ok(("creature_kit_cancel", args)) => {
                    let _ = backend.dispatch("creature_kit_cancel", args);
                }
                Ok((
                    cmd @ ("creature_kit_status" | "creature_kit_preview" | "creature_kit_apply"),
                    mut args,
                )) => {
                    if let Some(id) = args
                        .as_object_mut()
                        .and_then(|m| m.remove("_creature_kit"))
                        .and_then(|v| v.as_u64())
                    {
                        let result = backend.dispatch(cmd, args);
                        if cmd == "creature_kit_apply" && result.is_ok() {
                            copied = None;
                        }
                        panel = Some(PanelReply::CreatureKit(id, result));
                    }
                }
                Ok((
                    cmd @ ("layout_status" | "layout_analyze" | "layout_preview" | "layout_apply"),
                    mut args,
                )) => {
                    if let Some(id) = args
                        .as_object_mut()
                        .and_then(|m| m.remove("_layout"))
                        .and_then(|value| value.as_u64())
                    {
                        if cmd == "layout_preview" {
                            let worker = previews.get_or_insert_with(|| {
                                crate::layout::worker::Worker::start(
                                    backend.clone(),
                                    published.clone(),
                                )
                            });
                            if let Err(error) = worker
                                .as_ref()
                                .map_err(Clone::clone)
                                .and_then(|w| w.submit(id, args))
                            {
                                panel = Some(PanelReply::Layout(id, Err(error)));
                            }
                            continue;
                        }
                        let ready = if cmd == "layout_status" {
                            backend.finish_layout_edits(
                                args["expectedProject"].as_str().unwrap_or_default(),
                            )
                        } else {
                            Ok(())
                        };
                        let result = ready.and_then(|()| backend.dispatch(cmd, args));
                        if cmd == "layout_apply" && result.is_ok() {
                            copied = None;
                        }
                        panel = Some(PanelReply::Layout(id, result));
                    }
                }
                Ok(("_gpui_interface", args)) => {
                    if let (Some(token), Some(cmd)) = (args["token"].as_u64(), args["cmd"].as_str())
                    {
                        let result = match cmd {
                            "save_interface_asset" | "load_interface_asset" | "list_assets" => {
                                backend.dispatch(cmd, args["args"].clone())
                            }
                            _ => Err("Unknown layout action. Reopen Interface.".into()),
                        };
                        panel = Some(PanelReply::Interface(token, result));
                    }
                }
                Ok(("_gpui_player", args)) => {
                    if let (Some(token), Some(cmd)) = (args["token"].as_u64(), args["cmd"].as_str())
                    {
                        let result = match cmd {
                            "preview_player_preset"
                            | "list_player_profiles"
                            | "save_player_profile"
                            | "apply_player_profile"
                            | "apply_player_preset" => backend.dispatch(cmd, args["args"].clone()),
                            _ => Err("Unknown player action. Reopen the inspector.".into()),
                        };
                        panel = Some(PanelReply::Player(token, result));
                    }
                }
                Ok(("_loom_snapshot", args)) if crate::publish::enabled() => {
                    let token = args["token"].as_u64().unwrap_or_default();
                    let snapshot = crate::publish::snapshot(&backend, &args);
                    if args["output"].is_string() && snapshot.is_ok() {
                        let worker = backend.clone();
                        let sent = published.clone();
                        std::thread::spawn(move || {
                            let result = snapshot.and_then(|snapshot| {
                                crate::publish::build_snapshot(&worker, &args, snapshot)
                            });
                            let _ = sent.send(PanelReply::Loom(token, result));
                        });
                    } else {
                        panel = Some(PanelReply::Loom(token, snapshot));
                    }
                }
                Ok(("_gpui_mcp", args)) => {
                    let token = args["token"].as_u64().unwrap_or_default();
                    let result = mcp.request(&args);
                    panel = Some(PanelReply::Mcp(token, result));
                }
                Ok((cmd @ ("project_git" | "init_project_git"), args)) => {
                    let token = args["token"].as_u64().unwrap_or_default();
                    if cmd == "project_git"
                        && matches!(args["action"].as_str(), Some("fetch" | "pull" | "push"))
                    {
                        let worker = backend.clone();
                        let sent = transferred.clone();
                        std::thread::spawn(move || {
                            let _ = sent.send(ProblemsReply {
                                source: ProblemsSource::Git,
                                token,
                                result: worker.dispatch("project_git", args),
                            });
                        });
                        continue;
                    }
                    let result = if cmd == "init_project_git" {
                        backend
                            .dispatch(cmd, args.clone())
                            .and_then(|_| backend.dispatch("project_git", args))
                    } else {
                        backend.dispatch(cmd, args)
                    };
                    problems = Some(ProblemsReply {
                        source: ProblemsSource::Git,
                        token,
                        result,
                    });
                }
                Ok(("read_problems", token)) => {
                    problems = Some(ProblemsReply {
                        source: ProblemsSource::Checks,
                        token: token.as_u64().unwrap_or_default(),
                        result: backend.dispatch("problems", json!({})),
                    });
                }
                Ok(("watch_render_metrics", on)) => metrics.store(on == true, Ordering::Relaxed),
                Ok((name, mut args)) if args.get("_build").is_some() => {
                    let token = args
                        .as_object_mut()
                        .and_then(|a| a.remove("_build"))
                        .and_then(|v| v.as_u64())
                        .unwrap_or_default();
                    let result = if name == "list_build_targets" {
                        if probe.send(token).is_ok() {
                            continue;
                        }
                        Err("Could not check the available build platforms.".into())
                    } else {
                        backend.dispatch(name, args)
                    };
                    build = Some(crate::build_game::Reply { token, result });
                }
                Ok((name, mut args)) if args.get("_devices").is_some() => {
                    let token = args
                        .as_object_mut()
                        .and_then(|a| a.remove("_devices"))
                        .and_then(|v| v.as_u64())
                        .unwrap_or_default();
                    if name == "scan_devices" {
                        // Slow adb probes must not hold up edits on the Code tab.
                        let observed = observed.clone();
                        let scan = std::thread::Builder::new()
                            .name("device-scan".into())
                            .spawn(move || {
                                let _ = observed.send(crate::devices::Reply::scan(token));
                            });
                        if let Err(e) = scan {
                            device = Some(crate::devices::Reply {
                                token,
                                result: Err(e.to_string()),
                            });
                        }
                    } else {
                        device = Some(crate::devices::Reply {
                            token,
                            result: backend.dispatch(name, args),
                        });
                    }
                }
                Ok((name, args)) => {
                    error = dispatch(&backend, &mut copied, name, args).err();
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        drop(previews);
        if let Err(error) = backend.dispatch("close_project", json!({})) {
            eprintln!("{error}");
        }
        drop(mcp);
        backend.shutdown();
    });
    (commands, replies, worker)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::Dirty;
    use std::{env, process};

    #[test]
    fn hub_presence_create_focus_and_reopen_obey_the_project_lock() {
        use blockloom_core::hub;
        use std::fs;

        const CHILD: &str = "BLOCKLOOM_HUB_EDITOR_TEST";
        if env::var_os(CHILD).is_none() {
            let dir = tempfile::tempdir().unwrap();
            let status = process::Command::new(env::current_exe().unwrap())
                .current_dir(dir.path())
                .env("HOME", dir.path())
                .env("BLOCKLOOM_DATA_DIR", dir.path().join("data"))
                .env(hub::INSTALLATION_ENV, "release-1.2.3")
                .env(CHILD, "1")
                .args([
                    "--exact",
                    "backend::tests::hub_presence_create_focus_and_reopen_obey_the_project_lock",
                ])
                .status()
                .unwrap();
            assert!(status.success());
            assert!(dir.path().join("projects/Orbit/project.blockloom").exists());
            return;
        }
        let root = env::current_dir().unwrap();
        let dir = hub::editors_dir();
        assert_eq!(dir, root.join("data/blockloom/editors"));
        let backend = Backend::start(AppHandle::new(|_| {}));
        let pid = process::id();
        let presence = hub::presence_path(&dir, pid);
        assert!(!poll_hub(&backend).unwrap());
        let info: hub::Presence = serde_json::from_slice(&fs::read(&presence).unwrap()).unwrap();
        assert_eq!(info.installation.as_deref(), Some("release-1.2.3"));
        assert_eq!(info.project, None);

        let request = |id: &str, mut args: Value, activate: bool| {
            args["schema"] = 1.into();
            args["id"] = id.into();
            args["requested_at"] = blockloom_core::sync::now_secs().into();
            hub::write_file_atomic(&hub::request_path(&dir, pid), &args.to_string()).unwrap();
            assert_eq!(poll_hub(&backend).unwrap(), activate);
            let answer: hub::Reply =
                serde_json::from_slice(&fs::read(hub::reply_path(&dir, pid)).unwrap()).unwrap();
            assert_eq!(answer.id, id);
            answer
        };
        let path = root.join("projects/Orbit");
        let create = request(
            "1",
            json!({"action":"create","project":{
                "name":"Orbit", "mode":"ThreeD", "location":root.join("projects")
            }}),
            true,
        );
        assert!(create.ok, "{:?}", create.error);
        assert_eq!(
            hub::bound_installation(&path).as_deref(),
            Some("release-1.2.3")
        );
        let busy = request("2", json!({"action":"open","path":path}), false);
        assert!(!busy.ok);
        let info: hub::Presence = serde_json::from_slice(&fs::read(&presence).unwrap()).unwrap();
        assert_eq!(info.project.as_deref(), path.to_str());
        let focus = path.join(".blockloom/focus.json");
        fs::write(
            &focus,
            json!({"requested_at":blockloom_core::sync::now_secs(),"pid":pid}).to_string(),
        )
        .unwrap();
        assert!(poll_hub(&backend).unwrap());
        assert!(!focus.exists());
        backend.dispatch("close_project", json!({})).unwrap();
        let invalid = request(
            "3",
            json!({"action":"open","path":root.join("Missing")}),
            true,
        );
        assert!(!invalid.ok && invalid.error.is_some());
        assert!(request("4", json!({"action":"open","path":path}), true).ok);
        backend.shutdown();
        assert!(!presence.exists());
    }

    #[test]
    fn ordered_edits_survive_closing_before_the_idle_save() {
        const CHILD: &str = "BLOCKLOOM_EDIT_TEST";
        if env::var_os(CHILD).is_none() {
            let dir = tempfile::tempdir().unwrap();
            let mut child = process::Command::new(env::current_exe().unwrap());
            child.env_clear();
            for key in ["PATH", "LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "SystemRoot"] {
                if let Some(value) = env::var_os(key) {
                    child.env(key, value);
                }
            }
            let status = child
                .current_dir(dir.path())
                .env("HOME", dir.path())
                .env("BLOCKLOOM_DATA_DIR", dir.path().join("data"))
                .env(CHILD, "1")
                .args([
                    "--exact",
                    "backend::tests::ordered_edits_survive_closing_before_the_idle_save",
                    "--nocapture",
                ])
                .status()
                .unwrap();
            assert!(status.success());
            assert!(dir.path().join("projects/Test/project.blockloom").is_file());
            return;
        }
        let root = env::current_dir().unwrap();
        assert_eq!(
            blockloom_core::project::data_dir(),
            root.join("data/blockloom")
        );
        let (send, replies, worker) = start(Default::default());
        let mut state = Value::Null;
        let read = |state: &mut Value| {
            let reply = replies.recv_blocking().unwrap();
            assert!(reply.error.is_none(), "{:?}", reply.error);
            let mut dirty = Dirty::default();
            for message in reply.messages {
                dirty.apply(state, message);
            }
            dirty
        };
        read(&mut state);
        // A job error belongs to its requesting dialog, never the editor's
        // general error surface. A stale job must not stall subsequent edits.
        send.send(("build_job_status", json!({"_build": 123, "id": 999})))
            .unwrap();
        let reply = replies.recv_blocking().unwrap();
        assert!(reply.error.is_none());
        let build = reply.build.unwrap();
        assert_eq!(build.token, 123);
        assert!(build.result.is_err());
        #[cfg(unix)]
        {
            let mut client = blockloom_app::attach::AttachClient::connect().unwrap();
            assert_eq!(
                client.roundtrip("hub_poll", Value::Null).unwrap()["ok"],
                false
            );
            assert_eq!(
                client.roundtrip("get_state", Value::Null).unwrap()["ok"],
                true
            );
        }
        let dispatch = |cmd, args, state: &mut Value| {
            send.send((cmd, args)).unwrap();
            read(state)
        };
        dispatch(
            "create_project",
            json!({"name":"Test","location":root.join("projects"),"mode":"TwoD"}),
            &mut state,
        );
        let before = state["project"]["actors"].as_array().unwrap().len();
        dispatch(
            "add_actor",
            json!({"name":"Ball","shape":"Circle"}),
            &mut state,
        );
        let actor = state["selected_actor"].clone();
        assert_eq!(
            state["project"]["actors"].as_array().unwrap().len(),
            before + 1
        );
        dispatch(
            "add_strand",
            json!({"x":10,"y":20,"instruction":{"type":"WhenStarted"}}),
            &mut state,
        );
        let selected = crate::actor::selected_actor(&state).unwrap().unwrap();
        let strand = &selected.document.strands[0]["id"];
        let dirty = dispatch(
            "move_strand",
            json!({"strandId":strand,"x":123,"y":456}),
            &mut state,
        );
        assert!(dirty.canvas && !dirty.actors);
        assert_eq!(
            crate::actor::selected_actor(&state)
                .unwrap()
                .unwrap()
                .document
                .strands[0]["x"],
            123
        );
        dispatch("duplicate_actor", json!({"actorId":actor}), &mut state);
        let copy = state["selected_actor"].clone();
        assert_ne!(actor, copy);
        dispatch("remove_actor", json!({"actorId":copy}), &mut state);
        assert_eq!(
            state["project"]["actors"].as_array().unwrap().len(),
            before + 1
        );
        dispatch("select_actor", json!({"actorId":actor}), &mut state);
        dispatch(
            "create_list",
            json!({"name":"inventory","scope":"global"}),
            &mut state,
        );
        assert_eq!(
            crate::actor::selected_actor(&state)
                .unwrap()
                .unwrap()
                .document
                .lists,
            ["inventory"]
        );
        send.send((
            "rename_actor",
            json!({"actorId":actor,"name":"Player ball"}),
        ))
        .unwrap();
        send.send(("quit", Value::Null)).unwrap();
        drop(replies);
        worker.join().unwrap();
        let backend = Backend::start(AppHandle::new(|_| {}));
        backend
            .dispatch("open_project", json!({"path":root.join("projects/Test")}))
            .unwrap();
        let reopened: Value = serde_json::from_str(&backend.frontend_state().unwrap()).unwrap();
        let ball = reopened["full"]["project"]["actors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == actor)
            .unwrap();
        assert_eq!(ball["name"], "Player ball");
        assert_eq!(ball["strands"][0]["y"], 456);

        // Importing from the editor switches projects without a separate close.
        // A failed import must keep both the current document and its clipboard.
        let archive = json!({"path":root.join("Test.blockloom")});
        let mut copied = Some(json!({"source":actor}));
        let mut send = |name| super::dispatch(&backend, &mut copied, name, archive.clone());
        assert!(send("import_project").is_err());
        send("export_project").unwrap();
        assert!(copied.is_some());
        super::dispatch(&backend, &mut copied, "import_project", archive).unwrap();
        assert!(copied.is_none());
        let imported: Value = serde_json::from_str(&backend.frontend_state().unwrap()).unwrap();
        assert_ne!(
            imported["full"]["project_path"],
            reopened["full"]["project_path"]
        );
        assert!(
            imported["full"]["project"]["actors"]
                .as_array()
                .unwrap()
                .contains(ball)
        );
        backend.shutdown();
    }
}
