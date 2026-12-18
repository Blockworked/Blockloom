// This test host is compiled into the native replay and used by the VM.
const FRAME: f64 = 0.125;
const FRAMES: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    PauseAndResume,
    LateCue,
    Cancel,
    LostGoal,
}

const SCENARIOS: [Scenario; 4] = [
    Scenario::PauseAndResume,
    Scenario::LateCue,
    Scenario::Cancel,
    Scenario::LostGoal,
];

struct Simulation {
    scenario: Scenario,
    frame: usize,
    time: f64,
    paused: bool,
    position: [f32; 3],
    velocity: [f32; 3],
}

impl Simulation {
    fn new(scenario: Scenario) -> Self {
        Self {
            scenario,
            frame: 0,
            time: 0.0,
            paused: false,
            position: [0.0; 3],
            velocity: [0.0; 3],
        }
    }

    fn wall(&self) -> f64 {
        self.frame as f64 * FRAME
    }

    fn click(&self) -> Option<&'static str> {
        match (self.scenario, self.frame) {
            (Scenario::PauseAndResume, 2) => Some("pause"),
            (Scenario::Cancel, 2) => Some("cancel"),
            _ => None,
        }
    }

    fn beacon(&self) -> [f32; 3] {
        // X is the cue's sample timestamp. Y is the goal's sample timestamp.
        let cue = match self.scenario {
            Scenario::LateCue if self.frame >= 3 => 0.0,
            Scenario::LateCue => -1.0,
            _ if self.frame >= 1 => FRAME,
            _ => -1.0,
        };
        let goal = match self.scenario {
            Scenario::PauseAndResume if self.frame >= 6 => self.time,
            _ if self.time >= 3.0 * FRAME => 2.0 * FRAME,
            _ => 0.0,
        };
        [cue as f32, goal as f32, 0.0]
    }

    fn trace(&self, event: impl std::fmt::Display) -> String {
        let tick = (self.time / FRAME) as usize;
        format!("{:?} {}:{tick} {event}", self.scenario, self.frame)
    }

    fn advance(&mut self) {
        if !self.paused {
            for (position, velocity) in self.position.iter_mut().zip(self.velocity) {
                *position += velocity * FRAME as f32;
            }
            self.time += FRAME;
        }
        self.frame += 1;
    }
}
