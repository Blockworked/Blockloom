use std::collections::HashMap;

struct Replay {
    sim: Simulation,
    ui: bool,
    variables: HashMap<String, Val>,
}

impl Host for Replay {
    fn act(&mut self, actor: &str, act: Act) {
        let event = match act {
            Act::SetVelocity { velocity } => {
                assert_eq!(actor, "a1");
                self.sim.velocity = velocity.map(|v| v as f32);
                format!("velocity {:?}", self.sim.velocity)
            }
            Act::Say { text } => format!("{actor} {text}"),
            Act::SetPaused { paused } => {
                self.sim.paused = paused;
                format!("paused {paused}")
            }
            _ => panic!("unexpected effect {act:?}"),
        };
        println!("{}", self.sim.trace(event));
    }

    fn sense(&mut self, actor: &str, kind: &str, args: &[Val]) -> R {
        let reading = match kind {
            "Timer" => {
                if self.ui {
                    self.sim.wall()
                } else {
                    self.sim.time
                }
            }
            "ActorPosition" => {
                assert_eq!(args[0].as_text(), "Beacon");
                let axis = if args[1].as_text() == "X" { 0 } else { 1 };
                self.sim.beacon()[axis] as f64
            }
            "MyPosition" => {
                assert_eq!(actor, "a1");
                assert_eq!(args[0].as_text(), "X");
                self.sim.position[0] as f64
            }
            _ => panic!("unexpected reporter {kind}"),
        };
        Ok(Val::Num(reading))
    }

    fn variable(&mut self, actor: &str, name: &str) -> Val {
        assert_eq!(actor, "a1");
        self.variables[name].clone()
    }

    fn set_variable(&mut self, actor: &str, name: &str, value: Val) {
        assert_eq!(actor, "a1");
        self.variables.insert(name.to_string(), value);
    }

    fn error(&mut self, actor: &str, message: &str) {
        panic!("{actor}: {message}");
    }

    fn set_clock(&mut self, ui: bool) {
        self.ui = ui;
    }
}

fn main() {
    for scenario in SCENARIOS {
        let mut host = Replay {
            sim: Simulation::new(scenario),
            ui: false,
            variables: HashMap::new(),
        };
        let mut runner = Runner::new(SCENES, ACTIVE_SCENE);
        runner.fire("Started", "", "", "");
        runner.fire("Clicked", "watcher", "", "");
        for _ in 0..FRAMES {
            if let Some(element) = host.sim.click() {
                runner.fire("UiClicked", "", element, "");
            }
            let (time, wall) = (host.sim.time, host.sim.wall());
            if runner.tick_at(&mut host, time, wall) {
                println!("{}", host.sim.trace("stopped"));
            }
            assert_eq!(host.sim.paused, runner.is_paused());
            host.sim.advance();
        }
        assert!(!runner.is_running());
        println!(
            "{}",
            host.sim.trace(format!("position {:?}", host.sim.position))
        );
    }
}
