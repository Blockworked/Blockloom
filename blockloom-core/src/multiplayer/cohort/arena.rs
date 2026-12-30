use super::*;
use crate::matter::PumpPair;

fn instant(ticks: &u8) -> bool {
    *ticks == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arena {
    pub rows: Vec<String>,
    pub target: u8,
    pub cooperative: bool,
    pub seed: u64,
    pub gate_period: u16,
    /// Zero keeps instant pads. Otherwise hold a pad for this many fill ticks.
    #[serde(default, skip_serializing_if = "instant")]
    pub sluice_ticks: u8,
}

impl Default for Arena {
    fn default() -> Self {
        Self {
            rows: [
                "#################",
                "#..*....#....*..#",
                "#....===........#",
                "#.##......*.###.#",
                "#....##....#....#",
                "#1.*....*....*.2#",
                "#....#....##....#",
                "#.###.*......##.#",
                "#........~~~....#",
                "#..*....#....*..#",
                "#################",
            ]
            .map(String::from)
            .into(),
            target: 5,
            cooperative: false,
            seed: 467,
            gate_period: 36,
            sluice_ticks: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cell {
    pub x: u8,
    pub y: u8,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub dx: i8,
    pub dy: i8,
    pub dash: bool,
}

impl Input {
    pub fn valid(self) -> bool {
        u16::from(self.dx.unsigned_abs()) + u16::from(self.dy.unsigned_abs()) <= 1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Effect {
    Cross { seat: u8, from: Cell, to: Cell },
    Collect { seat: u8, at: Cell },
    Win { seat: u8 },
    Dash { seat: u8 },
    Restart,
    Sluice { wet: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub tick: u64,
    pub position: [Cell; 2],
    pub score: [u8; 2],
    pub dash: [u8; 2],
    pub star: Cell,
    pub intermission: u16,
    pub round: u32,
    pub collector: Option<u8>,
    facing: [[i8; 2]; 2],
    wait: [u8; 2],
    draw: u64,
    #[serde(default)]
    pub sluice: Option<PumpPair>,
}

impl State {
    pub fn canonical(&self) -> Vec<u8> {
        let mut out = self.tick.to_le_bytes().to_vec();
        for c in self.position {
            out.extend([c.x, c.y]);
        }
        out.extend(self.score);
        out.extend(self.dash);
        out.extend([self.star.x, self.star.y]);
        out.extend(self.intermission.to_le_bytes());
        out.extend(self.round.to_le_bytes());
        out.push(self.collector.unwrap_or(255));
        for [x, y] in self.facing {
            out.extend([x as u8, y as u8]);
        }
        out.extend(self.wait);
        out.extend(self.draw.to_le_bytes());
        if let Some(pair) = self.sluice {
            pair.encode(&mut out);
        }
        out
    }
}

impl Arena {
    /// One runner holds a switch while the other enters the star room.
    pub fn relay() -> Self {
        Self {
            rows: [
                "#################",
                "#....#######....#",
                "#.===#..*..#....#",
                "#....#..+..#....#",
                "#.##.#.....#.##.#",
                "#1.+.|..*..|.+.2#",
                "#....#.....#....#",
                "#.##.#..+..#.##.#",
                "#....#..*..#~~~.#",
                "#....#######....#",
                "#################",
            ]
            .map(String::from)
            .into(),
            cooperative: true,
            ..Self::default()
        }
    }

    pub fn has_pads(&self) -> bool {
        self.cells(b'+').next().is_some()
    }

    pub fn open(&self, state: &State) -> bool {
        if self.sluice_ticks != 0 {
            return state
                .sluice
                .is_some_and(|pair| pair.water()[1] >= self.sluice_ticks.into());
        }
        self.pressed(state)
    }

    fn pressed(&self, state: &State) -> bool {
        state.position.iter().any(|&c| self.tile(c) == Some(b'+'))
    }

    pub(super) fn filling(&self, state: &State) -> bool {
        state.intermission == 0 && self.sluice_ticks != 0 && self.pressed(state)
    }

    fn cells(&self, symbol: u8) -> impl Iterator<Item = Cell> + '_ {
        self.rows.iter().enumerate().flat_map(move |(y, row)| {
            row.bytes().enumerate().filter_map(move |(x, c)| {
                (symbol == c).then_some(Cell {
                    x: x as u8,
                    y: y as u8,
                })
            })
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        let w = self.rows.first().map_or(0, String::len);
        if !(5..=21).contains(&w)
            || !(5..=13).contains(&self.rows.len())
            || self
                .rows
                .iter()
                .any(|r| r.len() != w || !r.bytes().all(|c| b"#.12*=~+|".contains(&c)))
        {
            return Err(
                "Invalid arena: use 5 to 13 equal rows of 5 to 21 cells from #.12*=~+|".into(),
            );
        }
        if !(1..=20).contains(&self.target) || !(1..=600).contains(&self.gate_period) {
            return Err(
                "Invalid arena rules: choose 1 to 20 stars and a gate interval of 1 to 600 ticks"
                    .into(),
            );
        }
        if self.sluice_ticks > 90 || self.sluice_ticks != 0 && !self.has_pads() {
            return Err(
                "Invalid sluice: use 1 to 90 ticks with pads and gates, or zero for instant pads"
                    .into(),
            );
        }
        if self.cells(b'1').count() != 1
            || self.cells(b'2').count() != 1
            || self.cells(b'*').count() < 2
        {
            return Err(
                "Missing arena markers: place one start per player and at least two stars".into(),
            );
        }
        for symbol in *b"=~" {
            let cells: Vec<_> = self.cells(symbol).collect();
            if cells.len() < 2
                || cells
                    .windows(2)
                    .any(|p| p[0].y != p[1].y || p[0].x + 1 != p[1].x)
            {
                return Err(
                    "Invalid gates: give each gate a horizontal track of at least two cells".into(),
                );
            }
        }
        if self.has_pads() != self.cells(b'|').next().is_some() {
            return Err("Unpaired switch: place both a + pad and a | barrier".into());
        }
        let starts = self.starts();
        if self.has_pads()
            && !starts.iter().any(|&start| {
                let reached = self.reachable(start, false);
                self.cells(b'+')
                    .any(|cell| reached[cell.y as usize][cell.x as usize])
            })
        {
            return Err(
                "No reachable switch: leave a path to a pad with the barriers closed".into(),
            );
        }
        let reached = self.reachable(starts[0], true);
        if self
            .cells(b'*')
            .chain([starts[1]])
            .any(|c| !reached[c.y as usize][c.x as usize])
        {
            return Err(
                "Unreachable star or player: connect both starts and all star cells".into(),
            );
        }
        Ok(())
    }

    // Optimistic connectivity. Designers still test the timing of tracks and switches.
    fn reachable(&self, start: Cell, open: bool) -> [[bool; 21]; 13] {
        let mut visited = [[false; 21]; 13];
        let mut stack = vec![start];
        let mut linked = false;
        while let Some(c) = stack.pop() {
            if !self.passable(c, open)
                || std::mem::replace(&mut visited[c.y as usize][c.x as usize], true)
            {
                continue;
            }
            if !linked && matches!(self.tile(c), Some(b'=' | b'~')) {
                stack.extend(self.cells(b'=').chain(self.cells(b'~')));
                linked = true;
            }
            for (x, y) in [(0, -1), (0, 1), (-1, 0), (1, 0)] {
                if let (Some(x), Some(y)) = (c.x.checked_add_signed(x), c.y.checked_add_signed(y)) {
                    stack.push(Cell { x, y });
                }
            }
        }
        visited
    }

    fn passable(&self, c: Cell, open: bool) -> bool {
        match self.tile(c) {
            None | Some(b'#') => false,
            Some(b'|') => open,
            _ => true,
        }
    }

    fn tile(&self, c: Cell) -> Option<u8> {
        self.rows
            .get(c.y as usize)?
            .as_bytes()
            .get(c.x as usize)
            .copied()
    }

    /// Tick t samples both endpoints before movement. A moving gate can sweep a stationary player.
    pub fn gates(&self, tick: u64) -> [Cell; 2] {
        (*b"=~").map(|tag| {
            let mut track = self.cells(tag);
            let mut start = track.next().unwrap();
            let end = track.count() as u64;
            let phase = (tick / u64::from(self.gate_period)) % (2 * end);
            start.x += phase.min(2 * end - phase) as u8;
            start
        })
    }

    fn starts(&self) -> [Cell; 2] {
        (*b"12").map(|c| self.cells(c).next().unwrap())
    }

    pub(super) fn initial(&self) -> Result<State, String> {
        self.validate()?;
        let mut s = State {
            tick: 0,
            position: self.starts(),
            score: [0; 2],
            dash: [0; 2],
            star: Cell::default(),
            intermission: 0,
            round: 1,
            collector: None,
            facing: [[1, 0], [-1, 0]],
            wait: [0; 2],
            draw: 0,
            sluice: (self.sluice_ticks != 0).then(|| PumpPair::new(self.sluice_ticks)),
        };
        self.spawn(&mut s, None)?;
        Ok(s)
    }

    // A public draw is addressed by its occurrence, independent of client frame count.
    fn spawn(&self, s: &mut State, previous: Option<Cell>) -> Result<(), String> {
        let mut choices: Vec<_> = self.cells(b'*').filter(|c| Some(*c) != previous).collect();
        if choices.iter().any(|c| !s.position.contains(c)) {
            choices.retain(|c| !s.position.contains(c));
        }
        let n = choices.len() as u64;
        for attempt in 0u8..8 {
            let bytes = hash(
                b"star",
                &[&self.seed.to_le_bytes(), &s.draw.to_le_bytes(), &[attempt]],
            );
            let value = u64::from_le_bytes(bytes[..8].try_into().unwrap());
            if value >= n.wrapping_neg() % n {
                s.star = choices[(value % n) as usize];
                s.draw = s
                    .draw
                    .checked_add(1)
                    .ok_or("Star counter exhausted: start a new match")?;
                return Ok(());
            }
        }
        Err("Star draw exhausted: choose another seed".into())
    }

    pub(super) fn valid_state(&self, s: &State) -> bool {
        match (self.sluice_ticks, s.sluice) {
            (0, None) => (),
            (n, Some(pair)) if pair.valid(s.tick, n) => (),
            _ => return false,
        }
        let total = u16::from(s.score[0]) + u16::from(s.score[1]);
        let won = if self.cooperative {
            total == u16::from(self.target)
        } else {
            s.score.contains(&self.target)
        };
        s.position
            .iter()
            .all(|&c| self.tile(c).is_some_and(|v| v != b'#'))
            && self.tile(s.star) == Some(b'*')
            && s.round > 0
            && s.draw > 0
            && s.intermission <= 180
            && (s.intermission > 0) == won
            && s.score.iter().all(|&n| n <= self.target)
            && (!self.cooperative || total <= u16::from(self.target))
            && s.collector.is_none_or(|i| self.cooperative && i < 2)
            && s.wait.iter().all(|&v| v <= 7)
            && s.dash.iter().all(|&v| v <= 90)
            && s.facing
                .iter()
                .all(|&[x, y]| matches!((x, y), (-1 | 1, 0) | (0, -1 | 1)))
    }

    pub(super) fn step(&self, s: &mut State, inputs: [Input; 2]) -> Result<Vec<Effect>, String> {
        let before = self.gates(s.tick);
        let mut effects = Vec::new();
        // Both runners use the same gate cut. Drain during intermission.
        let fill = self.filling(s);
        if let Some(pair) = &mut s.sluice
            && let Some(wet) = pair.step(s.tick, self.sluice_ticks, fill)?
        {
            effects.push(Effect::Sluice { wet });
        }
        s.tick = s
            .tick
            .checked_add(1)
            .ok_or("Tick counter exhausted: start a new match")?;
        if s.intermission > 0 {
            s.intermission -= 1;
            if s.intermission == 0 {
                s.round = s
                    .round
                    .checked_add(1)
                    .ok_or("Round counter exhausted: start a new match")?;
                s.position = self.starts();
                s.score = [0; 2];
                s.wait = [0; 2];
                s.dash = [0; 2];
                s.facing = [[1, 0], [-1, 0]];
                s.collector = None;
                self.spawn(s, None)?;
                effects.push(Effect::Restart);
            }
            return Ok(effects);
        }
        let gates = self.gates(s.tick);
        // Both runners see the same switches, even when a runner moves off one this tick.
        let open = self.open(s);
        let mut awarded = false;
        for (i, input) in inputs.into_iter().enumerate() {
            let seat = i as u8;
            let mut pos = s.position[i];
            if let Some(side) = gates.iter().position(|&p| p == pos)
                && before[side] != pos
            {
                pos = gates[1 - side];
                effects.push(Effect::Cross {
                    seat,
                    from: gates[side],
                    to: pos,
                });
            }
            s.wait[i] = s.wait[i].saturating_sub(1);
            s.dash[i] = s.dash[i].saturating_sub(1);
            let moving = input.dx != 0 || input.dy != 0;
            if moving {
                s.facing[i] = [input.dx, input.dy];
            }
            let steps = if input.dash && s.dash[i] == 0 {
                s.dash[i] = 90;
                effects.push(Effect::Dash { seat });
                3
            } else if moving && s.wait[i] == 0 {
                1
            } else {
                0
            };
            if steps > 0 {
                s.wait[i] = 7;
            }
            for _ in 0..steps {
                let [x, y] = s.facing[i];
                let (Some(x), Some(y)) = (pos.x.checked_add_signed(x), pos.y.checked_add_signed(y))
                else {
                    break;
                };
                let next = Cell { x, y };
                if !self.passable(next, open) {
                    break;
                }
                pos = next;
                if let Some(side) = gates.iter().position(|&p| p == pos) {
                    pos = gates[1 - side];
                    effects.push(Effect::Cross {
                        seat,
                        from: next,
                        to: pos,
                    });
                }
                if pos == s.star {
                    break;
                }
            }
            let moved = pos != s.position[i];
            s.position[i] = pos;
            // At most one award per tick. Seat order breaks a simultaneous tie.
            if moved && !awarded && pos == s.star && s.collector.is_none_or(|p| p == seat) {
                awarded = true;
                effects.push(Effect::Collect { seat, at: pos });
                s.score[i] += 1;
                if self.cooperative {
                    s.collector = Some(1 - seat);
                }
                let score = if self.cooperative {
                    s.score[0] + s.score[1]
                } else {
                    s.score[i]
                };
                if score == self.target {
                    s.intermission = 180;
                    effects.push(Effect::Win { seat });
                } else {
                    self.spawn(s, Some(pos))?;
                }
            }
        }
        Ok(effects)
    }
}
