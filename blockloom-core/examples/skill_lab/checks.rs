//! Focused checks run by the standalone Lab with the selected native player.
use crate::{Result, graph, model::*, runner};
use blockloom_core::{
    components::ActorComponent,
    pack::GamePack,
    project::{Project, read_project_dir, save_project},
    scene::Mode,
};
use blockloom_plugin_api::record::PluginRecord;
use std::path::Path;

pub fn check(player: &Path) -> Result<()> {
    use Fault::*;
    for data in [include_str!("orchard.json"), include_str!("gatehouse.json")] {
        let w: Workshop = serde_json::from_str(data)?;
        w.validate()?;
        let mut bad = w.clone();
        bad.evaluation[0].lineage = w.practice[0].lineage.clone();
        assert!(bad.validate().is_err());
        bad = w.clone();
        bad.evaluation[0].walls = w.practice[1].walls.clone();
        for wall in &mut bad.evaluation[0].walls {
            wall[0] *= -1
        }
        assert!(bad.validate().is_err());
        bad = w.clone();
        bad.authority = "peer".into();
        assert!(bad.validate().is_err());
        bad = w.clone();
        bad.permitted[0] = false;
        assert!(bad.validate().is_err());
        assert!(serde_json::from_str::<Workshop>(&data.replace("Left", "Jump")).is_err());
        for fault in [
            Clear,
            Blocked,
            Closed,
            Stale,
            Interrupt,
            WrongParcel,
            Retry,
            Unmarked,
            Concealed,
        ] {
            let c = Case {
                family: w.play.clone(),
                signal: 0,
                fault,
            };
            let t = runner::episode(player, &w, &c, Policy::Rule)?;
            println!("{} {fault:?} {t:?}", w.helper);
            assert_eq!(t.success, matches!(fault, Clear | Retry));
            match fault {
                Blocked => assert!(t.arrival != "arrived"),
                Closed => assert!(t.ticket.is_empty()),
                Stale => assert!(!t.remaining.is_empty() && t.remaining != t.ticket),
                Retry => assert!(t.previous != "none" && t.previous != t.ticket),
                Unmarked | Concealed => assert!(t.choice == "wait" && t.ticket.is_empty()),
                Interrupt => assert_eq!(t.custody, "withdrawn"),
                _ => {}
            }
        }
        let c = Case {
            family: w.play.clone(),
            signal: 0,
            fault: Clear,
        };
        let mut short = w.clone();
        short.budget = 30;
        assert!(!runner::episode(player, &short, &c, Policy::Rule)?.success);
        if w.right.switch_at.is_some() {
            let mut missed = w.clone();
            missed.right.switch_at = Some(0);
            missed.right.speed = 80;
            let t = runner::episode(player, &missed, &c, Policy::Rule)?;
            assert_eq!(t.switch, "arrived/none");
            assert!(!t.success);
        }
        let mut malformed = graph::build(&w, &c, Policy::Rule);
        malformed
            .globals
            .iter_mut()
            .find(|v| v.name == "mark")
            .unwrap()
            .value = blockloom_core::value::Evaluated::Text("stale".into());
        assert_eq!(runner::run(player, &malformed)?.choice, "wait");
    }
    for (mode, voxel) in [
        (Mode::TwoD, false),
        (Mode::ThreeD, false),
        (Mode::ThreeD, true),
    ] {
        let mut project = Project::starter("Unaffected", mode);
        if voxel {
            project.actors[0].components.insert(ActorComponent::Plugin {
                record: PluginRecord::new(
                    "com.blockworked.voxel",
                    "viewer",
                    1,
                    serde_json::json!({}),
                ),
            });
        }
        let dir = tempfile::tempdir()?;
        save_project(&project, dir.path())?;
        let cold = read_project_dir(dir.path())?;
        let pack = GamePack::new(cold);
        let json = serde_json::to_string(&pack)?;
        assert!(!json.contains("Skill Choice"));
        assert_eq!(json.contains("com.blockworked.voxel"), voxel);
        assert_eq!(
            GamePack::from_json(&json, "unaffected")?.project,
            pack.project
        );
    }
    println!("Owner, fallback and document checks passed.");
    Ok(())
}
