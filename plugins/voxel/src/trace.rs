//! Optional measurements for a single streaming hook.
use crate::{Host, World, json};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Costs {
    pub enabled: bool,
    pub paging: f64,
    pub sampling: f64,
    pub meshing: f64,
    pub culling: f64,
    pub cull_tiles: u32,
    pub light: crate::light::Timings,
    pub tint: f64,
    pub cancelled: usize,
    pub visited: usize,
}

impl Costs {
    pub fn begin(&mut self, enabled: bool) {
        *self = Self {
            enabled,
            ..Default::default()
        };
    }

    pub fn start(&self) -> Option<Instant> {
        self.enabled.then(Instant::now)
    }
}

pub(super) fn elapsed(start: Option<Instant>) -> f64 {
    start.map_or(0., |start| start.elapsed().as_secs_f64() * 1000.)
}

impl World {
    pub(super) fn measure_stream(
        &self,
        host: &Host,
        request: f64,
        light: f64,
        near: f64,
        far: f64,
    ) {
        if !self.trace.enabled {
            return;
        }
        let distant = &self.distant.trace;
        for (name, value) in [
            ("stream_tick", self.stream_frame as f64),
            ("cell_revision", self.grid.revision() as f64),
            ("pending_regions", self.regions.pending() as f64),
            ("drawing_revision", self.distant.revision as f64),
            ("requested_pages", self.visible.len() as f64),
            ("pending_pages", self.pending.len() as f64),
            ("resident_pages", self.grid.resident_pages() as f64),
            (
                "simulation_chunks",
                self.settings.simulation_radius() as f64,
            ),
            ("simulation_pages", self.grid.loaded_pages().count() as f64),
            ("detail_chunks", self.settings.detail_chunks as f64),
            ("visual_chunks", self.settings.visual_radius() as f64),
            ("page_bytes", self.grid.allocated_bytes() as f64),
            ("near_sections", self.published.len() as f64),
            ("far_sections", self.distant.tiles() as f64),
            ("full_detail_sections", self.distant.detailed() as f64),
            ("far_limited", f64::from(self.distant.limited)),
            ("hidden_bodies", self.hidden_bodies.len() as f64),
            ("far_bytes", self.distant.bytes() as f64),
            ("far_queue", self.distant.pending() as f64),
            ("far_visited", distant.visited as f64),
            ("far_cancelled", distant.cancelled as f64),
            ("viewer_ms", request),
            ("relight_ms", light),
            ("relight_tiles", self.relighting() as f64),
            ("near_ms", near),
            ("near_page_ms", self.trace.paging),
            ("near_mesh_ms", self.trace.meshing),
            ("near_cull_ms", self.trace.culling),
            ("near_cull_tiles", f64::from(self.trace.cull_tiles)),
            ("light_fields", self.trace.light.fields as f64),
            ("light_setup_ms", self.trace.light.proof),
            ("light_gather_ms", self.trace.light.gather),
            ("light_init_ms", self.trace.light.init),
            ("light_sky_seeds", self.trace.light.queue as f64),
            ("light_seed_ms", self.trace.light.seed),
            ("light_sky_ms", self.trace.light.sky),
            ("light_block_ms", self.trace.light.block),
            ("light_tint_ms", self.trace.tint),
            ("far_ms", far),
            ("far_prefetch_ms", distant.paging),
            ("far_sample_ms", distant.sampling),
            ("far_mesh_ms", distant.meshing),
        ] {
            let _ = host.call_json("diag.gauge", &json!({"name":name,"value":value}));
        }
    }
}
