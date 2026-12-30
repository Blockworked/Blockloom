use super::*;

impl Plan {
    pub fn initial(&self) -> State {
        State {
            revision: self.revision.clone(),
            tick: 0,
            history: self.history.clone(),
        }
    }

    pub fn has_delay(&self) -> bool {
        !self.delays.is_empty()
    }

    pub fn uploads(&self, state: &State) -> Result<Vec<(usize, Vec<u32>)>, String> {
        if state.revision != self.revision {
            return Err("Simulation changed: restart with its initial state".into());
        }
        let mut sources = self.seeds.clone();
        for (&(slot, _), words) in self.delays.iter().zip(&state.history) {
            sources.push((slot, words.clone()));
        }
        Ok(sources)
    }

    pub fn reference(&self, state: &State) -> Result<Frame, String> {
        self.step(state, None)
    }

    /// Qualifies the display and every retained Delay input, never a game effect.
    /// The caller still owns the current run, ticket and predecessor checks.
    pub fn accept(&self, state: &State, reads: &[Vec<u32>]) -> Result<Frame, String> {
        if reads.len() != self.readbacks.len() {
            return Err(
                "Incomplete simulation readback: request the display and all Delay inputs".into(),
            );
        }
        for (&slot, words) in self.readbacks.iter().zip(reads) {
            if words.len() != self.resources[slot].words() as usize {
                return Err(format!(
                    "Node {} returned the wrong size: restart the simulation",
                    self.resource_ids[slot]
                ));
            }
        }
        self.step(state, Some(reads))
    }

    fn step(&self, state: &State, reads: Option<&[Vec<u32>]>) -> Result<Frame, String> {
        let mut buffers = vec![Vec::new(); self.resources.len()];
        for (slot, values) in self.uploads(state)? {
            buffers[slot] = values;
        }
        for stage in &self.stages {
            buffers[stage.output] = stage.evaluate(self.resources[stage.output], &buffers);
        }
        if let Some(reads) = reads {
            for (&slot, words) in self.readbacks.iter().zip(reads) {
                if &buffers[slot] != words {
                    let index = buffers[slot]
                        .iter()
                        .zip(words)
                        .position(|(a, b)| a != b)
                        .unwrap_or(0);
                    return Err(format!(
                        "Node {} differs from the CPU at word {index}: use the CPU or turn off this simulation",
                        self.resource_ids[slot]
                    ));
                }
            }
        }
        let next = State {
            revision: self.revision.clone(),
            tick: state
                .tick
                .checked_add(1)
                .ok_or("Simulation step limit reached: restart the simulation")?,
            history: self
                .delays
                .iter()
                .map(|&(_, source)| buffers[source].clone())
                .collect(),
        };
        let output = match reads {
            Some(values) => values[0].clone(),
            None => std::mem::take(&mut buffers[self.output]),
        };
        Ok(Frame { output, next })
    }

    /// Shared sRGB swatches for the preview and player.
    pub fn color(&self, word: u32) -> [u8; 4] {
        if matches!(self.shape, Shape::Particles { .. }) {
            return [255, 235, 152, 255];
        }
        if self.terrain {
            return match word {
                0..=6000 => [19, 49, 85, 255],
                6001..=15000 => [29, 84, 126, 255],
                15001..=22000 => [44, 148, 157, 255],
                22001..=27000 => [237, 212, 150, 255],
                27001..=38000 => [111, 171, 118, 255],
                38001..=50000 => [48, 114, 96, 255],
                50001..=58000 => [125, 141, 142, 255],
                _ => [220, 236, 239, 255],
            };
        }
        let palette = [
            [16u32, 25, 57],
            [50, 75, 139],
            [41, 179, 188],
            [142, 231, 218],
            [213, 187, 252],
        ];
        let t = word.min(65535) * 4;
        let band = (t >> 16) as usize;
        let fraction = t & 65535;
        let mix = |channel: usize| {
            let a = palette[band][channel];
            let b = palette[band + 1][channel];
            ((a * (65536 - fraction) + b * fraction) >> 16) as u8
        };
        [mix(0), mix(1), mix(2), 255]
    }
}

impl Init {
    pub(super) fn values(self) -> Vec<u32> {
        let count = self.shape().words();
        match self {
            Self::Particles { seed, .. } => (0..count).map(|id| mix_bits(seed ^ id)).collect(),
            Self::Ink {
                width,
                height,
                seed,
            } => {
                // Seed a handful of soft puddles even on a one-cell grid.
                let mut field = vec![0; count as usize];
                for i in 0..count.min(16) {
                    let spot = mix_bits(seed ^ i);
                    let cx = (spot & 65535) % width;
                    let cy = (spot >> 16) % height;
                    let radius = (width.min(height) / (5 + (spot % 6))).max(1);
                    let peak = 32768 + (spot & 32767);
                    for y in cy.saturating_sub(radius)..=(cy + radius).min(height - 1) {
                        for x in cx.saturating_sub(radius)..=(cx + radius).min(width - 1) {
                            let r2 = x.abs_diff(cx).pow(2) + y.abs_diff(cy).pow(2);
                            let value =
                                peak * (radius * radius).saturating_sub(r2) / (radius * radius);
                            let cell = &mut field[(y * width + x) as usize];
                            *cell = (*cell).max(value);
                        }
                    }
                }
                field
            }
        }
    }
}

impl Stage {
    fn evaluate(&self, shape: Shape, buffers: &[Vec<u32>]) -> Vec<u32> {
        let input = |port: usize| &buffers[self.inputs[port]];
        match self.op {
            Op::Drift { dx, dy } => input(0)
                .iter()
                .enumerate()
                .map(|(id, &xy)| {
                    let x = xy & 65535;
                    let y = xy >> 16;
                    let phase = mix_bits(id as u32);
                    let shift = |n: u32, p: u32, delta: i32| {
                        let wave = (((p & 65535) / 128) as i32 - 256).abs() - 32;
                        (n as i32 + delta * wave / 128).rem_euclid(65536) as u32
                    };
                    shift(x, y + (phase & 65535), dx) | (shift(y, x + (phase >> 16), dy) << 16)
                })
                .collect(),
            Op::Diffuse { divisor } => {
                let Shape::Grid { width, .. } = shape else {
                    unreachable!()
                };
                diffuse(input(0), width as usize, divisor as i32)
            }
            Op::Flow { dx, dy } => {
                let Shape::Grid { width, height } = shape else {
                    unreachable!()
                };
                let mut grid = input(0).clone();
                for row in grid.chunks_exact_mut(width as usize) {
                    row.rotate_right(dx.rem_euclid(width as i32) as usize);
                }
                grid.rotate_right(dy.rem_euclid(height as i32) as usize * width as usize);
                grid
            }
            Op::Blend { weight } => input(0)
                .iter()
                .zip(input(1))
                .map(|(&a, &b)| (a * (100 - weight) + b * weight) / 100)
                .collect(),
            Op::Terrace { levels } => {
                let top = levels - 1;
                input(0)
                    .iter()
                    .map(|&n| (n * top + 32767) / 65535 * 65535 / top)
                    .collect()
            }
            Op::Terrain {
                width,
                height,
                seed,
            } => (0..height)
                .flat_map(|y| {
                    (0..width).map(move |x| {
                        let u = (2 * x + 1) * 128 / width;
                        let v = (2 * y + 1) * 128 / height;
                        island(u, v, seed)
                    })
                })
                .collect(),
            Op::Seed { .. } | Op::Delay { .. } => unreachable!(),
        }
    }
}

// The CPU trades once per face. The shader gathers independently at each endpoint.
// At most four neighbors each take up to a quarter of the frozen source value.
fn diffuse(old: &[u32], width: usize, divisor: i32) -> Vec<u32> {
    let mut next = old.to_vec();
    for i in 0..old.len() {
        let mut trade = |j: usize| {
            let transfer = (old[i] as i32 - old[j] as i32) / divisor;
            next[i] = (next[i] as i32 - transfer) as u32;
            next[j] = (next[j] as i32 + transfer) as u32;
        };
        if i % width + 1 < width {
            trade(i + 1);
        }
        if i + width < old.len() {
            trade(i + width);
        }
    }
    next
}

fn mix_bits(n: u32) -> u32 {
    let a = (n ^ (n >> 16)).wrapping_mul(0x7feb352d);
    let b = (a ^ (a >> 15)).wrapping_mul(0x846ca68b);
    b ^ (b >> 16)
}

fn island(x: u32, y: u32, seed: u32) -> u32 {
    let layer = |span: u32, s: u32| {
        let (u, v) = (x % span, y % span);
        let corner = |i, j| mix_bits(s ^ ((x / span + i) + 1024 * (y / span + j))) & 65535;
        // Corner weights sum to span squared, at most 4096.
        (corner(0, 0) * (span - u) * (span - v)
            + corner(1, 0) * u * (span - v)
            + corner(0, 1) * (span - u) * v
            + corner(1, 1) * u * v)
            / (span * span)
    };
    let h = (4 * layer(64, seed) + 2 * layer(32, seed ^ 457) + layer(16, seed ^ 991)) / 7;
    let falloff = 2 * (x.abs_diff(128).pow(2) + y.abs_diff(128).pow(2));
    (h * 5 / 4).saturating_sub(falloff).min(65535)
}
