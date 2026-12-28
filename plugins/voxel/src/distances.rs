//! Configure simulation independently of full and reduced visual sections.
use crate::{Error, Settings, Surface, Value, World, json, number, worldgen};

pub(super) const MORE_PAGES: &str = "Movement needs more simulation pages: raise max_pages and max_resident_bytes or shorten the movement step";

pub(super) fn validate(
    settings: &Settings,
    simulation: i32,
    detail: i32,
    distant: i32,
) -> Result<(), String> {
    if !(-1..=64).contains(&simulation) {
        return Err(
            "Invalid simulation radius: choose -1 for the existing stream or 0 to 64 chunks".into(),
        );
    }
    if !(0..=64).contains(&detail) {
        return Err(
            "Invalid detail radius: choose 0 for automatic detail or 1 to 64 chunks".into(),
        );
    }
    worldgen::lod_distance_for(distant)
        .map_err(|_| "Invalid distant radius: choose 0 to 256 chunks".to_owned())?;
    if (simulation != -1 || detail != 0) && !settings.streamed {
        return Err(
            "Independent ranges need streaming: enable streamed or restore the default ranges"
                .into(),
        );
    }
    if detail != 0 && (settings.surface != Surface::Cubes || settings.packed_terrain) {
        return Err(
            "Detail radius needs ordinary cube meshes: choose cubes and disable packed terrain"
                .into(),
        );
    }
    Ok(())
}

impl Settings {
    pub(super) fn page_capacity(&self) -> usize {
        self.max_pages
            .min(self.max_resident_bytes / crate::grid::SECTION_CELLS)
    }

    pub(super) fn simulation_radius(&self) -> i32 {
        if self.simulation_chunks >= 0 {
            self.simulation_chunks
        } else if self.preset == "infinite" {
            worldgen::stream_radius_for(self.render_distance).unwrap_or(self.stream_radius)
        } else {
            self.stream_radius
        }
    }

    pub(super) fn visual_radius(&self) -> i32 {
        self.distant_chunks.max(self.detail_chunks)
    }
}

fn chunks(args: &Value, name: &str) -> Result<i32, Error> {
    let n = number(args, name)?;
    if n.fract() != 0. || !(-1.0..=256.0).contains(&n) {
        return Err(Error::bad_argument(format!(
            "Invalid {name}: use a whole number of chunks within the allowed range"
        )));
    }
    Ok(n as i32)
}

impl World {
    pub(super) fn reserve_sweep(&mut self, page: [i32; 3], capacity: usize) -> bool {
        if let Some(last) = self.sweep_pages.get_mut(&page) {
            *last = self.stream_frame;
            return true;
        }
        if self.sweep_pages.len() >= capacity {
            let oldest = self.sweep_pages.iter().min_by_key(|(_, frame)| *frame);
            let Some((&old, _)) = oldest.filter(|(_, frame)| **frame < self.stream_frame) else {
                self.sweep_limit = Some(MORE_PAGES);
                return false;
            };
            self.sweep_pages.remove(&old);
            self.invocation = None;
        }
        self.sweep_pages.insert(page, self.stream_frame);
        true
    }

    pub(super) fn expire_sweeps(&mut self) {
        // Keep a seam loaded between fixed steps, even on a faster display.
        let before = self.sweep_pages.len();
        self.sweep_pages
            .retain(|_, last| self.stream_frame.saturating_sub(*last) <= 8);
        if before != self.sweep_pages.len() {
            self.invocation = None;
        }
    }

    pub(super) fn stream_stat(&self, args: &Value) -> Result<Value, Error> {
        let value = match args["stat"].as_str().unwrap_or_default() {
            "simulation chunks" => self.settings.simulation_radius() as usize,
            "detail chunks" => self.settings.detail_chunks as usize,
            "visual chunks" => self.settings.visual_radius() as usize,
            "loaded pages" => self.grid.loaded_pages().count(),
            "pending pages" => self.pending.len(),
            "full detail sections" => self.distant.detailed(),
            "reduced sections" => self.distant.reduced(),
            "pending visuals" => self.distant.pending(),
            "visual bytes" => self.distant.bytes(),
            "budget reached" => usize::from(self.distant.limited),
            "hidden bodies" => self.hidden_bodies.len(),
            _ => {
                return Err(Error::bad_argument(
                    "Unknown stream statistic: choose a field from the voxel stream menu",
                ));
            }
        };
        Ok(json!({"value":value}))
    }

    pub(super) fn range_status(&self) -> Value {
        json!({
            "simulation_chunks": self.settings.simulation_radius(),
            "simulation_override": self.settings.simulation_chunks,
            "detail_chunks": self.settings.detail_chunks,
            "distant_chunks": self.settings.distant_chunks,
            "visual_chunks": self.settings.visual_radius(),
            "simulation_pages": self.grid.loaded_pages().count(),
            "sweep_pages": self.sweep_pages.len(),
            "movement_limit": self.sweep_limit,
            "full_detail_sections": self.distant.detailed(),
            "reduced_sections": self.distant.reduced(),
            "far_bytes": self.distant.bytes(),
            "far_limited": self.distant.limited,
            "hidden_bodies": self.hidden_bodies.len(),
            "member_pixels": self.settings.member_pixels,
        })
    }

    pub(super) fn ranges(&mut self, args: &Value) -> Result<Value, Error> {
        if !self.settings.streamed {
            return Err(Error::bad_argument(
                "This world has no stream: enable streamed before changing ranges",
            ));
        }
        let simulation = chunks(args, "simulation")?;
        let detail = chunks(args, "detail")?;
        let distant = chunks(args, "distant")?;
        validate(&self.settings, simulation, detail, distant).map_err(Error::bad_argument)?;
        self.settings.simulation_chunks = simulation;
        self.settings.detail_chunks = detail;
        self.settings.distant_chunks = distant;
        let mut effects = self.refresh_viewers();
        effects.extend(self.flush());
        if self.settings.visual_radius() == 0 || !args["view"].is_null() {
            effects.extend(self.visual_frame(&args["view"], &args["lod_feedback"]));
        }
        Ok(json!({"effects":effects, "ranges":self.range_status(), "pending":self.pending.len()}))
    }
}
