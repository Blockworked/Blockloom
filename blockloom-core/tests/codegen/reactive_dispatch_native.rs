#[derive(Default)]
struct DispatchRecorder {
    effects: Vec<String>,
    pending: Vec<String>,
    work: f64,
    writes: usize,
}

impl Host for DispatchRecorder {
    fn act(&mut self, actor: &str, act: Act) {
        match act {
            Act::Say { text } => self.effects.push(format!("{actor} {text}")),
            Act::DeleteActor { target } => self.effects.push(format!("{target} deleted")),
            Act::Broadcast { name } => self.pending.push(name.to_string()),
            _ => panic!("unexpected effect {act:?}"),
        }
    }

    fn sense(&mut self, _actor: &str, kind: &str, _args: &[Val]) -> R {
        panic!("unexpected reporter {kind}");
    }

    fn variable(&mut self, _actor: &str, name: &str) -> Val {
        assert_eq!(name, "work");
        Val::Num(self.work)
    }

    fn set_variable(&mut self, _actor: &str, name: &str, value: Val) {
        assert_eq!(name, "work");
        self.writes += 1;
        self.work = match value {
            Val::Num(number) => number,
            _ => panic!("expected numeric work counter"),
        };
    }

    fn error(&mut self, actor: &str, message: &str) {
        panic!("{actor}: {message}");
    }
}

fn main() {
    for _ in 0..REPLAYS {
        for events in CASES {
            let mut runner = Runner::new(SCENES, ACTIVE_SCENE);
            let mut host = DispatchRecorder::default();
            for &(kind, actor, detail) in *events {
                runner.fire(kind, actor, detail, "");
            }
            for tick in 0..FRAMES {
                assert!(!runner.tick(&mut host, tick as f64 * STEP_SECONDS));
                println!("{tick}: {:?}, writes={}", host.effects, host.writes);
                host.effects.clear();
                host.writes = 0;
                // The game's native host relays broadcasts for the next tick.
                for name in std::mem::take(&mut host.pending) {
                    runner.fire("Message", "", &name, "");
                }
            }
            assert!(!runner.is_running());
        }
    }
}
