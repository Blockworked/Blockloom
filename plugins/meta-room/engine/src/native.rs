use super::{Hit, Request, Source, pointer};
use blockloom_engine::prelude::*;
use blockloom_engine::xr::{
    Headset, OxrEnabledExtensions, OxrSession, PlayerSpace, RoomSurfacesEnabled, Stood,
    bevy_mod_openxr::{
        poll_events::{OxrEventHandlerExt, OxrEventIn},
        resources::{OxrFrameState, OxrViews},
        spaces::OxrSpaceExt,
    },
    bevy_mod_xr::{session::XrPreDestroySession, spaces::XrPrimaryReferenceSpace},
    openxr::{self, sys},
};

mod depth;
mod layout;
#[cfg(target_os = "android")]
mod permission;

pub(super) fn register(app: &mut App) {
    if !app.world().contains_resource::<Headset>()
        || !app.world().contains_resource::<OxrEnabledExtensions>()
    {
        return;
    }
    app.init_resource::<Reader>()
        .add_oxr_event_handler(event)
        .add_systems(XrPreDestroySession, close)
        .add_systems(PostUpdate, read.after(Stood));
}

#[derive(Resource, Default)]
struct Reader {
    generation: u64,
    focused: bool,
    prompt: Option<f64>,
    check_at: f64,
    scanner: Option<Scanner>,
    failed: Option<&'static str>,
}

enum Scanner {
    Depth(depth::Depth),
    Layout(layout::Layout),
}

fn event(event: OxrEventIn, mut reader: ResMut<Reader>) {
    if let openxr::Event::SessionStateChanged(change) = *event {
        reader.focused = change.state() == openxr::SessionState::FOCUSED;
        if !reader.focused {
            reader.suspend();
            let mut local = pointer();
            if local.request.is_some() {
                local.hit = None;
                local.status = "paused";
            }
        }
    } else if let Some(Scanner::Layout(layout)) = &mut reader.scanner {
        layout.event(*event);
    }
}

fn close(mut reader: ResMut<Reader>) {
    *reader = default();
    let mut local = pointer();
    local.hit = None;
    if local.request.is_some() {
        local.status = "paused";
    }
}

#[derive(Clone, Copy)]
struct Ray {
    origin: Vec3,
    direction: Vec3,
    reach: f32,
}

impl Ray {
    fn from(player: &PlayerSpace, request: Request) -> Option<Self> {
        let at = match request.source {
            Source::Head => player.head,
            Source::Left if player.left.tracked => player.left.aim,
            Source::Right if player.right.tracked => player.right.aim,
            _ => return None,
        };
        if !at.translation.is_finite() || !at.rotation.is_normalized() {
            return None;
        }
        Some(Self {
            origin: at.translation,
            direction: *at.forward(),
            reach: request.reach,
        })
    }
}

fn pose(raw: sys::Posef) -> Option<Transform> {
    let p = raw.position;
    let q = raw.orientation;
    let pos = Vec3::new(p.x, p.y, p.z);
    let rot = Quat::from_xyzw(q.x, q.y, q.z, q.w);
    (pos.is_finite() && rot.is_normalized())
        .then(|| Transform::from_translation(pos).with_rotation(rot))
}

#[allow(clippy::too_many_arguments)]
fn read(
    mut reader: ResMut<Reader>,
    run: Res<RunState>,
    clock: Res<Time<Real>>,
    enabled: Option<Res<RoomSurfacesEnabled>>,
    session: Option<Res<OxrSession>>,
    base: Option<Res<XrPrimaryReferenceSpace>>,
    frame: Option<Res<OxrFrameState>>,
    views: Option<Res<OxrViews>>,
    player: Res<PlayerSpace>,
) {
    let (generation, request) = {
        let local = pointer();
        (local.generation, local.request)
    };
    if generation != reader.generation {
        reader.generation = generation;
        reader.failed = None;
        reader.suspend();
    }
    let Some(request) = request else { return };
    let (status, hit) = if !run.running || run.paused || !reader.focused {
        reader.suspend();
        ("paused", None)
    } else if enabled.is_none() {
        reader.suspend();
        ("disabled", None)
    } else if !player.room {
        reader.suspend();
        ("passthrough off", None)
    } else if let Some(problem) = reader.failed {
        (problem, None)
    } else if request.source == Source::Head
        && views.is_none_or(|views| !views.is_changed() || views.len() < 2)
    {
        ("tracking lost", None)
    } else if let (Some(session), Some(base), Some(frame)) =
        (session, base, frame.filter(|frame| frame.should_render))
    {
        let now = clock.elapsed_secs_f64();
        let time = frame.predicted_display_time;
        let result = reader.probe(&session, &base, time, request, &player, now);
        match result {
            Ok((status, hit)) => (status, hit.and_then(|hit| hit.world(player.root))),
            Err(problem) => {
                reader.failed = Some(problem);
                reader.scanner = None;
                (problem, None)
            }
        }
    } else {
        reader.suspend();
        ("unavailable", None)
    };
    let mut local = pointer();
    if local.generation == generation {
        local.status = status;
        local.hit = hit;
    }
}

type Reading = Result<(&'static str, Option<Hit>), &'static str>;

impl Reader {
    fn suspend(&mut self) {
        self.scanner = None;
        self.check_at = 0.0;
    }

    fn allowed(&mut self, now: f64) -> Result<bool, &'static str> {
        if now < self.check_at {
            return Ok(self.scanner.is_some());
        }
        #[cfg(target_os = "android")]
        let granted = permission::check(self.prompt.is_none().then_some(self.generation))
            .ok_or("unavailable")?;
        #[cfg(not(target_os = "android"))]
        let granted = false;
        if granted {
            self.check_at = now + 1.0;
            return Ok(true);
        }
        self.scanner = None;
        if now - *self.prompt.get_or_insert(now) > 2.0 {
            return Err("denied");
        }
        self.check_at = now + 0.25;
        Ok(false)
    }

    fn probe(
        &mut self,
        session: &OxrSession,
        base: &XrPrimaryReferenceSpace,
        time: sys::Time,
        request: Request,
        player: &PlayerSpace,
        now: f64,
    ) -> Reading {
        let exts = session.instance().exts();
        let available = if request.layout {
            exts.meta_spatial_entity_discovery.is_some()
                && exts.fb_spatial_entity.is_some()
                && exts.fb_scene.is_some()
        } else {
            exts.meta_environment_raycast.is_some() && exts.ext_future.is_some()
        };
        if !available {
            return Err("unsupported");
        }
        let Some(ray) = Ray::from(player, request) else {
            return Ok(("tracking lost", None));
        };
        if !self.allowed(now)? {
            return Ok(("permission requested", None));
        }
        if self.scanner.is_none() {
            self.scanner = Some(if request.layout {
                Scanner::Layout(layout::Layout::new(session, now)?)
            } else {
                Scanner::Depth(depth::Depth::new(session, now)?)
            });
        }
        let space = base.as_raw_openxr_space();
        match self.scanner.as_mut().unwrap() {
            Scanner::Depth(depth) => depth.read(space, time, ray, now),
            Scanner::Layout(layout) => layout.read(space, time, ray, now),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_request_alone_cannot_start_a_room_query() {
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<PlayerSpace>()
            .insert_resource(RunState {
                running: true,
                paused: false,
            })
            .insert_resource(Reader {
                focused: true,
                ..default()
            })
            .add_systems(Update, read);
        app.world_mut().resource_mut::<PlayerSpace>().room = true;
        pointer().set(Some(Request {
            source: Source::Head,
            reach: 3.0,
            layout: false,
        }));
        app.update();
        assert_eq!(pointer().status, "disabled");
        assert!(app.world().resource::<Reader>().scanner.is_none());
        assert!(app.world().resource::<Reader>().prompt.is_none());
        pointer().hit = Some(Hit {
            point: Vec3::X,
            normal: Vec3::Y,
            distance: 1.0,
            label: "table".into(),
        });
        app.world_mut().resource_mut::<Reader>().focused = false;
        app.update();
        assert_eq!(pointer().status, "paused");
        assert!(pointer().hit.is_none());
        pointer().set(None);
    }

    #[test]
    fn a_lost_hand_does_not_shoot_from_the_origin() {
        let mut player = PlayerSpace::default();
        let request = Request {
            source: Source::Left,
            reach: 2.0,
            layout: false,
        };
        assert!(Ray::from(&player, request).is_none());
        player.left.tracked = true;
        player.left.aim.translation = Vec3::X;
        let ray = Ray::from(&player, request).unwrap();
        assert_eq!(ray.origin, Vec3::X);
        assert_eq!(ray.direction, Vec3::NEG_Z);
        assert_eq!(ray.reach, 2.0);
    }
}
