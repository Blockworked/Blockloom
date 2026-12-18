//! Temporary authored UI previews using the player's retained widget pipeline.
use crate::{bridge, engine::Engine, ui::UiManager};
use bevy::prelude::*;
use bevy::ui::{CalculatedClip, ComputedStackIndex};
use blockloom_protocol::{
    InterfaceClip, InterfaceDesign, InterfaceLayout, InterfaceWidgetBounds, RuntimeMessage,
};

#[derive(Resource, Default)]
pub(crate) struct DesignSession {
    request: Option<InterfaceDesign>,
    pub(crate) last: Option<InterfaceLayout>,
    viewport_before: Option<bevy::window::WindowResolution>,
}

impl DesignSession {
    pub fn active(&self) -> bool {
        self.request.is_some()
    }

    pub fn clear(&mut self) {
        self.request = None;
        self.last = None;
    }

    pub fn apply(
        &mut self,
        request: Option<InterfaceDesign>,
        engine: &Engine,
        manager: &mut UiManager,
    ) -> Result<(), String> {
        if engine.running || engine.starting {
            return Err("Stop the game before opening an interface design session".into());
        }
        let Some(request) = request else {
            self.clear();
            manager.clear();
            return Ok(());
        };
        request.validate()?;
        if self.request.as_ref().is_some_and(|old| {
            (request.generation, request.revision) <= (old.generation, old.revision)
        }) {
            return Err("Stale interface design revision or viewport generation".into());
        }
        self.show(request, engine, manager)
    }

    /// Draws the open request again over a reloaded world, which cleared the interface.
    pub fn reload(&mut self, engine: &Engine, manager: &mut UiManager) -> Result<(), String> {
        match self.request.take() {
            Some(request) => self.show(request, engine, manager),
            None => Ok(()),
        }
    }

    fn show(
        &mut self,
        request: InterfaceDesign,
        engine: &Engine,
        manager: &mut UiManager,
    ) -> Result<(), String> {
        let document = match engine.project_dir.as_deref() {
            Some(dir) => request.document.with_stylesheets(dir)?,
            None => request.document.clone(),
        };
        manager.load(&document);
        if let Some(screen) = &request.screen {
            for widget in &document.widgets {
                if widget.element.parent.is_empty() && widget.element.id != *screen {
                    manager.set(
                        &widget.element.id,
                        blockloom_core::ui::UiProp::Visible,
                        &blockloom_core::value::Evaluated::Bool(false),
                    );
                }
            }
        }
        for id in &request.hidden {
            manager.set(
                id,
                blockloom_core::ui::UiProp::Visible,
                &blockloom_core::value::Evaluated::Bool(false),
            );
        }
        if let Some(preview) = &request.animation {
            manager.sample_animation(&preview.name, preview.time);
        }
        self.request = Some(request);
        self.last = None;
        Ok(())
    }
}

/// An actor's own visibility, kept while a design preview hides the world.
#[derive(Component)]
pub(crate) struct DesignHidden(Visibility);

/// Hides every actor while a design session asks for the interface alone, and
/// puts each one's own visibility back when it stops asking.
pub(crate) fn hide_world(
    session: Res<DesignSession>,
    mut commands: Commands,
    mut actors: Query<
        (Entity, &mut Visibility, Option<&DesignHidden>),
        With<crate::engine::ActorId>,
    >,
) {
    let hide = session.request.as_ref().is_some_and(|r| !r.world);
    if !hide && !actors.iter().any(|(_, _, held)| held.is_some()) {
        return;
    }
    for (entity, mut visibility, held) in &mut actors {
        match (hide, held) {
            (true, None) => {
                commands.entity(entity).insert(DesignHidden(*visibility));
                *visibility = Visibility::Hidden;
            }
            (false, Some(held)) => {
                *visibility = held.0;
                commands.entity(entity).remove::<DesignHidden>();
            }
            _ => {}
        }
    }
}

/// Restore the process window when the design viewport releases it.
pub(crate) fn resize(
    mut session: ResMut<DesignSession>,
    mut windows: Query<&mut Window, With<bevy::window::PrimaryWindow>>,
) {
    let Ok(mut window) = windows.single_mut() else {
        return;
    };
    if let Some(size) = session.request.as_ref().and_then(|v| v.viewport) {
        if session.viewport_before.is_none() {
            session.viewport_before = Some(window.resolution.clone());
        }
        window.resolution.set_scale_factor_override(Some(1.0));
        window.resolution.set_physical_resolution(size[0], size[1]);
    } else if let Some(resolution) = session.viewport_before.take() {
        window.resolution = resolution;
    }
}

pub(crate) fn inactive(session: Option<Res<DesignSession>>) -> bool {
    session.is_none_or(|s| !s.active())
}

/// Runs after Bevy's layout, clipping and paint-order passes.
pub(crate) fn report(
    mut session: ResMut<DesignSession>,
    manager: Res<UiManager>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    cameras: Query<(&Camera, Has<bevy::ui::IsDefaultUiCamera>)>,
    nodes: Query<(
        &ComputedNode,
        &UiGlobalTransform,
        &ComputedStackIndex,
        Option<&CalculatedClip>,
    )>,
) {
    let Some(request) = &session.request else {
        return;
    };
    let mut widgets = Vec::with_capacity(request.document.widgets.len());
    // A widget the player never draws (deferred, or in an unloaded tab)
    // still reports, unseen, so one of them can't hold up the whole layout.
    let mut waiting = 0;
    for widget in &request.document.widgets {
        let found = manager
            .get(&widget.element.id)
            .and_then(|node| nodes.get(node.entity).ok().map(|parts| (node, parts)));
        let Some((node, (computed, transform, order, clip))) = found else {
            waiting += 1;
            widgets.push(InterfaceWidgetBounds {
                id: widget.element.id.clone(),
                size: [0., 0.],
                transform: bevy::math::Affine2::IDENTITY.to_cols_array(),
                visible: false,
                paint_order: 0,
                clips: Vec::new(),
            });
            continue;
        };
        let clips = match clip {
            Some(CalculatedClip::Rects(rects)) => rects
                .iter()
                .map(|clip| InterfaceClip {
                    rect: [
                        clip.rect.min.x,
                        clip.rect.min.y,
                        clip.rect.max.x,
                        clip.rect.max.y,
                    ],
                    viewport_to_local: clip.world_to_clip_local.to_cols_array(),
                })
                .collect(),
            _ => Vec::new(),
        };
        widgets.push(InterfaceWidgetBounds {
            id: widget.element.id.clone(),
            size: computed.size().to_array(),
            transform: transform.to_cols_array(),
            visible: manager.shown(node)
                && computed.size().cmpgt(Vec2::ZERO).all()
                && !matches!(clip, Some(CalculatedClip::FullyClipped)),
            paint_order: order.0,
            clips,
        });
    }
    if waiting > 0 && waiting == widgets.len() {
        return;
    }
    let viewport = cameras
        .iter()
        .filter(|(camera, default_ui)| camera.is_active && *default_ui)
        .find_map(|(camera, _)| camera.physical_viewport_size())
        .map(|v| v.to_array())
        .or_else(|| {
            windows
                .single()
                .ok()
                .map(|w| [w.physical_width(), w.physical_height()])
        });
    let Some(viewport) = viewport else {
        return;
    };
    let layout = InterfaceLayout {
        viewport,
        revision: request.revision,
        generation: request.generation,
        widgets,
    };
    if session.last.as_ref() != Some(&layout) {
        bridge::send(&RuntimeMessage::InterfaceLayout(layout.clone()));
        session.last = Some(layout);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::InsertEngine;
    use blockloom_core::scene::Mode;

    fn fixture(revision: u64) -> InterfaceDesign {
        InterfaceDesign {
            world: true,
            screen: None,
            hidden: vec![],
            animation: None,
            viewport: Some([960, 720]),
            revision,
            generation: 1,
            document: serde_json::from_str(include_str!(
                "../tests/fixtures/interface/design-spike.json"
            ))
            .unwrap(),
        }
    }

    #[test]
    fn a_reloaded_world_draws_the_open_design_again() {
        let (_sender, receiver) = std::sync::mpsc::channel();
        let engine = Engine::new(receiver, Mode::TwoD);
        let mut manager = UiManager::default();
        let mut session = DesignSession::default();
        let design = fixture(3);
        let first = design.document.widgets[0].element.id.clone();
        session.apply(Some(design), &engine, &mut manager).unwrap();
        session.last = Some(InterfaceLayout {
            viewport: [1, 1],
            revision: 3,
            generation: 1,
            widgets: vec![],
        });
        manager.clear();
        session.reload(&engine, &mut manager).unwrap();
        assert!(session.active() && session.last.is_none());
        assert!(manager.get(&first).is_some());
    }

    #[test]
    fn the_world_hides_for_a_preview_and_comes_back_as_it_was() {
        let mut app = App::new();
        app.init_resource::<DesignSession>()
            .add_systems(Update, hide_world);
        let shown = app
            .world_mut()
            .spawn((crate::engine::ActorId("a".into()), Visibility::Inherited))
            .id();
        let hidden = app
            .world_mut()
            .spawn((crate::engine::ActorId("b".into()), Visibility::Hidden))
            .id();
        let mut design = fixture(1);
        design.world = false;
        app.world_mut().resource_mut::<DesignSession>().request = Some(design);
        app.update();
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(shown),
            Some(&Visibility::Hidden)
        );
        // Asking again with the world on restores each actor's own value.
        app.world_mut().resource_mut::<DesignSession>().request = Some(fixture(2));
        app.update();
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(shown),
            Some(&Visibility::Inherited)
        );
        assert_eq!(
            app.world().get::<Visibility>(hidden),
            Some(&Visibility::Hidden)
        );
        assert!(app.world().get::<DesignHidden>(shown).is_none());
        // Closing the session restores too.
        app.world_mut().resource_mut::<DesignSession>().request = Some({
            let mut d = fixture(3);
            d.world = false;
            d
        });
        app.update();
        app.world_mut().resource_mut::<DesignSession>().clear();
        app.update();
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(shown),
            Some(&Visibility::Inherited)
        );
    }

    #[test]
    fn drafts_are_temporary_atomic_and_revision_checked() {
        let (_sender, receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(receiver, Mode::TwoD);
        let project = engine.project.clone();
        let mut manager = UiManager::default();
        let mut session = DesignSession::default();
        session
            .apply(Some(fixture(2)), &engine, &mut manager)
            .unwrap();
        assert_eq!(engine.project, project);
        assert!(!engine.running && !engine.starting);
        assert_eq!(manager.ids().len(), 6);
        assert!(
            session
                .apply(Some(fixture(1)), &engine, &mut manager)
                .is_err()
        );
        let mut too_small = fixture(3);
        too_small.viewport = Some([8, 720]);
        assert!(
            session
                .apply(Some(too_small), &engine, &mut manager)
                .is_err()
        );
        let mut invalid = fixture(3);
        invalid.document.widgets[1].element.parent = "missing".into();
        assert!(session.apply(Some(invalid), &engine, &mut manager).is_err());
        assert_eq!(session.request.as_ref().unwrap().revision, 2);
        assert_eq!(manager.document, fixture(2).document);
        engine.running = true;
        assert!(
            session
                .apply(Some(fixture(3)), &engine, &mut manager)
                .is_err()
        );
        engine.running = false;
        session.apply(None, &engine, &mut manager).unwrap();
        assert!(!session.active());
        assert!(manager.ids().is_empty());
        assert_eq!(engine.project, project);
    }

    #[test]
    fn isolation_preserves_document_and_rejects_invalid_screens_atomically() {
        let (_sender, receiver) = std::sync::mpsc::channel();
        let engine = Engine::new(receiver, Mode::TwoD);
        let mut manager = UiManager::default();
        let mut session = DesignSession::default();
        let mut design = fixture(1);
        let mut other = design.document.widgets[0].clone();
        other.element.id = "other".into();
        design.document.widgets.push(other);
        design.screen = Some("other".into());
        let document = design.document.clone();
        session
            .apply(Some(design.clone()), &engine, &mut manager)
            .unwrap();
        assert_eq!(manager.document, document);
        assert!(manager.shown(manager.get("other").unwrap()));
        assert!(!manager.shown(manager.get("screen").unwrap()));
        assert!(!manager.shown(manager.get("image").unwrap()));
        for id in ["missing", "nested", ""] {
            let mut invalid = design.clone();
            invalid.revision = 2;
            invalid.screen = Some(id.into());
            assert!(session.apply(Some(invalid), &engine, &mut manager).is_err());
            assert_eq!(session.request.as_ref().unwrap(), &design);
            assert!(!manager.shown(manager.get("image").unwrap()));
        }
        design.revision = 2;
        design.screen = None;
        session.apply(Some(design), &engine, &mut manager).unwrap();
        assert_eq!(manager.document, document);
        assert!(manager.shown(manager.get("image").unwrap()));
        assert!(manager.shown(manager.get("other").unwrap()));
        let mut hide = session.request.clone().unwrap();
        hide.revision = 3;
        hide.hidden = vec!["missing".into()];
        assert!(
            session
                .apply(Some(hide.clone()), &engine, &mut manager)
                .is_err()
        );
        assert!(manager.shown(manager.get("image").unwrap()));
        hide.hidden = vec!["image".into()];
        session.apply(Some(hide), &engine, &mut manager).unwrap();
        assert!(!manager.shown(manager.get("image").unwrap()));
        assert!(manager.shown(manager.get("other").unwrap()));
        assert_eq!(manager.document, document);
    }

    #[test]
    fn design_previews_an_animation_frozen_at_a_time() {
        use blockloom_core::ui::{UiAnimation, UiEase, UiKey, UiKeyValue, UiProp, UiTrack};
        let (_sender, receiver) = std::sync::mpsc::channel();
        let engine = Engine::new(receiver, Mode::TwoD);
        let mut manager = UiManager::default();
        let mut session = DesignSession::default();
        let mut design = fixture(1);
        let key = |time, value| UiKey {
            time,
            value: UiKeyValue::Number(value),
            ease: UiEase::Linear,
        };
        design.document.animations.insert(
            "fade".into(),
            UiAnimation {
                duration: 2.,
                looping: false,
                tracks: vec![UiTrack {
                    widget: "image".into(),
                    property: UiProp::Opacity,
                    keys: vec![key(0., 1.), key(2., 0.)],
                }],
            },
        );
        design.animation = Some(blockloom_protocol::InterfaceAnimationPreview {
            name: "fade".into(),
            time: 0.5,
        });
        session
            .apply(Some(design.clone()), &engine, &mut manager)
            .unwrap();
        assert_eq!(manager.get("image").unwrap().fx.opacity, 0.75);
        let saved = design.document.clone();
        assert_eq!(manager.document, saved);
        // Past the end it holds the last key; an unknown name or a bad time refuses.
        design.revision = 2;
        design.animation.as_mut().unwrap().time = 9.;
        session
            .apply(Some(design.clone()), &engine, &mut manager)
            .unwrap();
        assert_eq!(manager.get("image").unwrap().fx.opacity, 0.);
        for bad in [("missing", 1.), ("fade", -1.), ("fade", f32::NAN)] {
            design.revision += 1;
            design.animation = Some(blockloom_protocol::InterfaceAnimationPreview {
                name: bad.0.into(),
                time: bad.1,
            });
            assert!(
                session
                    .apply(Some(design.clone()), &engine, &mut manager)
                    .is_err()
            );
        }
    }

    #[test]
    fn design_resizes_and_restores_the_process_window() {
        let mut app = App::new();
        let session = DesignSession {
            request: Some(fixture(1)),
            ..Default::default()
        };
        app.insert_resource(session);
        let original = Window::default();
        let resolution = original.resolution.clone();
        let window = app
            .world_mut()
            .spawn((original, bevy::window::PrimaryWindow))
            .id();
        app.add_systems(Update, resize);
        app.update();
        assert_eq!(
            app.world().get::<Window>(window).unwrap().physical_width(),
            960
        );
        assert_eq!(
            app.world()
                .get::<Window>(window)
                .unwrap()
                .resolution
                .scale_factor(),
            1.0
        );
        app.world_mut().resource_mut::<DesignSession>().clear();
        app.update();
        assert_eq!(
            app.world().get::<Window>(window).unwrap().resolution,
            resolution
        );
    }

    #[test]
    fn reported_geometry_comes_from_player_layout_without_starting_gameplay() {
        let (_sender, receiver) = std::sync::mpsc::channel();
        let engine = Engine::new(receiver, Mode::TwoD);
        let mut manager = UiManager::default();
        let mut session = DesignSession::default();
        let mut design = fixture(7);
        let mut other = design.document.widgets[0].clone();
        other.element.id = "other".into();
        design.document.widgets.push(other);
        session
            .apply(Some(design.clone()), &engine, &mut manager)
            .unwrap();
        let mut app = App::new();
        app.add_plugins((
            bevy::asset::AssetPlugin::default(),
            bevy::time::TimePlugin,
            bevy::text::TextPlugin,
            bevy::ui::UiPlugin,
        ));
        app.init_resource::<bevy::picking::hover::HoverMap>();
        app.init_resource::<bevy::picking::events::PointerState>();
        app.add_message::<bevy::picking::pointer::PointerInput>();
        app.add_message::<bevy::picking::backend::PointerHits>();
        app.init_resource::<ButtonInput<MouseButton>>();
        app.init_resource::<bevy::input::touch::Touches>();
        app.init_asset::<Image>();
        app.init_asset::<TextureAtlasLayout>();
        app.insert_engine(engine);
        app.insert_resource(manager);
        app.insert_resource(session);
        app.world_mut()
            .spawn((Window::default(), bevy::window::PrimaryWindow));
        app.world_mut().spawn((
            Camera2d,
            Camera::default(),
            Transform::default(),
            GlobalTransform::default(),
            crate::world::WorldCamera,
        ));
        app.add_systems(
            Update,
            (
                crate::ui_systems::canvas,
                crate::ui_systems::collections,
                crate::overlay::draw_ui,
            )
                .chain(),
        );
        app.add_systems(
            PostUpdate,
            report
                .after(bevy::ui::UiSystems::PostLayout)
                .after(bevy::ui::UiSystems::Stack),
        );
        for _ in 0..6 {
            app.update();
        }
        let layout = app
            .world()
            .resource::<DesignSession>()
            .last
            .clone()
            .unwrap();
        assert_eq!((layout.revision, layout.generation), (7, 1));
        assert_eq!(layout.widgets.len(), 7);
        for widget in &layout.widgets {
            let entity = app
                .world()
                .resource::<UiManager>()
                .get(&widget.id)
                .unwrap()
                .entity;
            let node = app.world().get::<ComputedNode>(entity).unwrap();
            let transform = app.world().get::<UiGlobalTransform>(entity).unwrap();
            assert_eq!(widget.size, node.size().to_array());
            assert_eq!(widget.transform, transform.to_cols_array());
            assert!(widget.size[0] > 0. && widget.size[1] > 0., "{}", widget.id);
        }
        let find = |id: &str| layout.widgets.iter().find(|w| w.id == id).unwrap();
        assert!(find("slider").transform[5] > find("nested").transform[5]);
        assert!(find("list").paint_order > find("slider").paint_order);
        design.revision = 8;
        design.screen = Some("screen".into());
        app.world_mut()
            .resource_scope(|world, mut session: Mut<DesignSession>| {
                world.resource_scope(|world, mut manager: Mut<UiManager>| {
                    session
                        .apply(
                            Some(design.clone()),
                            world.non_send::<Engine>(),
                            &mut manager,
                        )
                        .unwrap();
                });
            });
        for _ in 0..6 {
            app.update();
        }
        let isolated = app
            .world()
            .resource::<DesignSession>()
            .last
            .as_ref()
            .unwrap();
        assert_eq!(isolated.revision, 8);
        for before in &layout.widgets {
            let after = isolated.widgets.iter().find(|w| w.id == before.id).unwrap();
            if before.id == "other" {
                assert!(!after.visible);
            } else {
                assert_eq!(after.size, before.size);
                assert_eq!(after.transform, before.transform);
                assert_eq!(after.visible, before.visible);
            }
        }
        // Preserve a measured box while moving it into a padded Canvas.
        let before = find("nested").clone();
        let parent = find("other");
        let manager = app.world().resource::<UiManager>();
        let scale = parent.transform[0];
        let origin = manager.canvas_origin;
        let logical_size = before.size;
        design
            .document
            .widgets
            .iter_mut()
            .find(|w| w.element.id == "other")
            .unwrap()
            .element
            .kind = blockloom_core::ui::UiKind::Canvas;
        design
            .document
            .apply_edit(&blockloom_core::ui::UiEdit::Reparent {
                id: "nested".into(),
                parent: "other".into(),
                placement: blockloom_core::ui::UiPlacement::Free {
                    offset: [
                        (before.transform[4] - parent.transform[4]) / scale
                            + (parent.size[0] - before.size[0]) / 2.,
                        (before.transform[5] - parent.transform[5]) / scale
                            + (parent.size[1] - before.size[1]) / 2.,
                    ],
                    size: logical_size,
                },
            })
            .unwrap();
        design.revision = 9;
        design.screen = None;
        app.world_mut()
            .resource_scope(|world, mut session: Mut<DesignSession>| {
                world.resource_scope(|world, mut manager: Mut<UiManager>| {
                    session
                        .apply(
                            Some(design.clone()),
                            world.non_send::<Engine>(),
                            &mut manager,
                        )
                        .unwrap();
                });
            });
        for _ in 0..6 {
            app.update();
        }
        let after = app
            .world()
            .resource::<DesignSession>()
            .last
            .as_ref()
            .unwrap()
            .widgets
            .iter()
            .find(|w| w.id == "nested")
            .unwrap();
        assert_eq!(after.size, before.size);
        for (a, b) in after.transform.iter().zip(before.transform.iter()) {
            assert!((a - b).abs() < 0.01, "{after:?} vs {before:?}");
        }
        design
            .document
            .apply_edit(&blockloom_core::ui::UiEdit::Reparent {
                id: "nested".into(),
                parent: String::new(),
                placement: blockloom_core::ui::UiPlacement::Free {
                    offset: [
                        (before.transform[4] - origin.x) / scale - before.size[0] / 2.,
                        (before.transform[5] - origin.y) / scale - before.size[1] / 2.,
                    ],
                    size: logical_size,
                },
            })
            .unwrap();
        design.revision = 10;
        app.world_mut()
            .resource_scope(|world, mut session: Mut<DesignSession>| {
                world.resource_scope(|world, mut manager: Mut<UiManager>| {
                    session
                        .apply(
                            Some(design.clone()),
                            world.non_send::<Engine>(),
                            &mut manager,
                        )
                        .unwrap();
                });
            });
        for _ in 0..6 {
            app.update();
        }
        let root = app
            .world()
            .resource::<DesignSession>()
            .last
            .as_ref()
            .unwrap()
            .widgets
            .iter()
            .find(|w| w.id == "nested")
            .unwrap();
        assert_eq!(root.size, before.size);
        for (a, b) in root.transform.iter().zip(before.transform.iter()) {
            assert!((a - b).abs() < 0.01, "{root:?} vs {before:?}");
        }
        let before_order = app
            .world()
            .resource::<DesignSession>()
            .last
            .as_ref()
            .unwrap();
        let heading_y = before_order
            .widgets
            .iter()
            .find(|w| w.id == "heading")
            .unwrap()
            .transform[5];
        let slider_y = before_order
            .widgets
            .iter()
            .find(|w| w.id == "slider")
            .unwrap()
            .transform[5];
        assert!(heading_y < slider_y);
        design
            .document
            .apply_edit(&blockloom_core::ui::UiEdit::Reorder {
                id: "slider".into(),
                index: 0,
            })
            .unwrap();
        design.revision = 11;
        app.world_mut()
            .resource_scope(|world, mut session: Mut<DesignSession>| {
                world.resource_scope(|world, mut manager: Mut<UiManager>| {
                    session
                        .apply(
                            Some(design.clone()),
                            world.non_send::<Engine>(),
                            &mut manager,
                        )
                        .unwrap();
                });
            });
        for _ in 0..6 {
            app.update();
        }
        let after_order = app
            .world()
            .resource::<DesignSession>()
            .last
            .as_ref()
            .unwrap();
        let heading = after_order
            .widgets
            .iter()
            .find(|w| w.id == "heading")
            .unwrap();
        let slider = after_order
            .widgets
            .iter()
            .find(|w| w.id == "slider")
            .unwrap();
        assert!(slider.transform[5] < heading.transform[5]);
        assert!(slider.paint_order < heading.paint_order);
        // Moving a root past an earlier child must not change its sibling order.
        design
            .document
            .apply_edit(&blockloom_core::ui::UiEdit::Reorder {
                id: "screen".into(),
                index: 1,
            })
            .unwrap();
        design.revision = 12;
        app.world_mut()
            .resource_scope(|world, mut session: Mut<DesignSession>| {
                world.resource_scope(|world, mut manager: Mut<UiManager>| {
                    session
                        .apply(
                            Some(design.clone()),
                            world.non_send::<Engine>(),
                            &mut manager,
                        )
                        .unwrap();
                });
            });
        for _ in 0..6 {
            app.update();
        }
        let reordered_root = app
            .world()
            .resource::<DesignSession>()
            .last
            .as_ref()
            .unwrap();
        let find = |id: &str| reordered_root.widgets.iter().find(|w| w.id == id).unwrap();
        assert!(find("slider").transform[5] < find("heading").transform[5]);
        assert!(find("nested").paint_order < find("screen").paint_order);
        assert!(find("screen").paint_order < find("other").paint_order);
        assert!(!app.world().non_send::<Engine>().running);
    }

    /// Lays `document` out the way a design session does and reports every
    /// widget's box.
    fn measure(
        document: blockloom_core::ui::UiDocument,
    ) -> Vec<blockloom_protocol::InterfaceWidgetBounds> {
        measure_in(None, document)
    }

    fn measure_in(
        dir: Option<&std::path::Path>,
        document: blockloom_core::ui::UiDocument,
    ) -> Vec<blockloom_protocol::InterfaceWidgetBounds> {
        let (_sender, receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(receiver, Mode::TwoD);
        engine.project_dir = dir.map(std::path::Path::to_path_buf);
        let mut manager = UiManager::default();
        let mut session = DesignSession::default();
        let mut design = fixture(1);
        design.document = document;
        session.apply(Some(design), &engine, &mut manager).unwrap();
        let mut app = App::new();
        app.add_plugins((
            bevy::asset::AssetPlugin::default(),
            bevy::time::TimePlugin,
            bevy::text::TextPlugin,
            bevy::ui::UiPlugin,
        ));
        app.init_resource::<bevy::picking::hover::HoverMap>();
        app.init_resource::<bevy::picking::events::PointerState>();
        app.add_message::<bevy::picking::pointer::PointerInput>();
        app.add_message::<bevy::picking::backend::PointerHits>();
        app.init_resource::<ButtonInput<MouseButton>>();
        app.init_resource::<bevy::input::touch::Touches>();
        app.init_asset::<Image>();
        app.init_asset::<TextureAtlasLayout>();
        app.insert_engine(engine);
        app.insert_resource(manager);
        app.insert_resource(session);
        app.world_mut()
            .spawn((Window::default(), bevy::window::PrimaryWindow));
        app.world_mut().spawn((
            Camera2d,
            Camera::default(),
            Transform::default(),
            GlobalTransform::default(),
            crate::world::WorldCamera,
        ));
        app.add_systems(
            Update,
            (
                crate::ui_systems::canvas,
                crate::ui_systems::collections,
                crate::overlay::draw_ui,
            )
                .chain(),
        );
        app.add_systems(
            PostUpdate,
            report
                .after(bevy::ui::UiSystems::PostLayout)
                .after(bevy::ui::UiSystems::Stack),
        );
        for _ in 0..6 {
            app.update();
        }
        let mut widgets = app
            .world()
            .resource::<DesignSession>()
            .last
            .clone()
            .unwrap()
            .widgets;
        widgets.sort_by(|a, b| a.id.cmp(&b.id));
        widgets
    }

    /// The UI v2 gate: an old document read as a tree and written back lays
    /// every widget out exactly where it was.
    #[test]
    fn a_document_read_as_a_tree_lays_out_where_it_was() {
        use blockloom_core::ui::{UiAnchor, UiKind, UiLayout, UiWidget};
        let mut documents = vec![fixture(1).document];
        // Widgets listed before their parents, pinned children and a canvas.
        let mut shuffled = fixture(1).document;
        shuffled.widgets.reverse();
        let mut canvas = UiWidget::default();
        canvas.element.id = "board".into();
        canvas.element.kind = UiKind::Canvas;
        canvas.element.size = [300., 200.];
        let mut corner = UiWidget::default();
        corner.element.id = "corner".into();
        corner.element.kind = UiKind::Label;
        corner.element.content = "Corner".into();
        corner.element.parent = "board".into();
        corner.element.anchor = UiAnchor::BottomRight;
        corner.element.offset = [-4., -4.];
        let mut pinned = UiWidget::default();
        pinned.element.id = "pin".into();
        pinned.element.kind = UiKind::Button;
        pinned.element.content = "Pin".into();
        pinned.element.anchor = UiAnchor::Right;
        pinned.element.offset = [6., 12.];
        pinned.layout = Some(UiLayout {
            absolute: true,
            ..UiLayout::default()
        });
        shuffled.widgets.extend([corner, canvas, pinned]);
        documents.push(shuffled);
        for document in documents {
            let lowered = blockloom_core::ui_tree::UiScreen::from_document(&document)
                .lower()
                .unwrap();
            let (before, after) = (measure(document), measure(lowered));
            assert!(before.len() >= 6, "{}", before.len());
            assert_eq!(before.len(), after.len());
            for (a, b) in before.iter().zip(&after) {
                assert_eq!(a.id, b.id);
                assert_eq!(
                    (a.size, a.transform, a.visible),
                    (b.size, b.transform, b.visible),
                    "{}",
                    a.id
                );
            }
        }
    }

    /// Lays a UI v2 screen out inside a 960x720 frame (the test has no real
    /// viewport) and gives each widget's top-left corner and size by name.
    fn lay_out(
        mut screen: serde_json::Value,
    ) -> std::collections::BTreeMap<String, ([f32; 2], [f32; 2], bool)> {
        let nodes = screen["nodes"].take();
        screen["nodes"] = serde_json::json!([{"name": "frame", "widget": {"kind": "Canvas"},
            "place": {"mode": anchored("TopLeft", [0., 0.]), "size": [960., 720.]}, "children": nodes}]);
        let screen: blockloom_core::ui_tree::UiScreen = serde_json::from_value(screen).unwrap();
        let all = measure(screen.lower().unwrap());
        let frame = all.iter().find(|w| w.id == "frame").unwrap();
        let origin = [
            frame.transform[4] - frame.size[0] / 2.,
            frame.transform[5] - frame.size[1] / 2.,
        ];
        all.iter()
            .map(|w| {
                let corner = [
                    w.transform[4] - w.size[0] / 2. - origin[0],
                    w.transform[5] - w.size[1] / 2. - origin[1],
                ];
                (w.id.clone(), (corner, w.size, !w.clips.is_empty()))
            })
            .collect()
    }

    fn anchored(anchor: &str, position: [f32; 2]) -> serde_json::Value {
        let point = match anchor {
            "TopLeft" => [0., 0.],
            "TopRight" => [1., 0.],
            _ => [0.5, 0.5],
        };
        serde_json::json!({"Anchored": {"anchor_min": point, "anchor_max": point, "pivot": point, "position": position}})
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1.5
    }

    /// Phase 5 gate: a HUD pinned to the corners of the screen.
    #[test]
    fn gate_a_hud_sits_in_its_corners() {
        let at = lay_out(serde_json::json!({"nodes": [
            {"name": "score", "widget": {"kind": "Label", "text": "Score 0"},
             "place": {"mode": anchored("TopLeft", [16., 16.]), "size": [120., 24.]}},
            {"name": "health", "widget": {"kind": "Progress", "value": 70.0},
             "place": {"mode": anchored("TopRight", [-16., 16.]), "size": [200., 20.]}}
        ]}));
        let (score, _, _) = at["score"];
        let (health, size, _) = at["health"];
        assert!(near(score[0], 16.) && near(score[1], 16.), "{score:?}");
        assert!(
            near(health[0] + size[0], 960. - 16.) && near(health[1], 16.),
            "{health:?}"
        );
    }

    /// Phase 5 gate: a centred modal whose buttons stack inside it.
    #[test]
    fn gate_a_modal_centres_and_stacks_its_buttons() {
        let at = lay_out(serde_json::json!({"nodes": [
            {"name": "pause", "widget": {"kind": "Panel", "title": "Paused", "modal": true},
             "place": {"mode": anchored("Center", [0., 0.]), "size": [300., 200.]},
             "children": [
                {"name": "resume", "widget": {"kind": "Button", "caption": "Resume"}},
                {"name": "quit", "widget": {"kind": "Button", "caption": "Quit"}}
             ]}
        ]}));
        let (pause, size, _) = at["pause"];
        assert!(near(pause[0], 330.) && near(pause[1], 260.), "{pause:?}");
        let (resume, _, _) = at["resume"];
        let (quit, quit_size, _) = at["quit"];
        assert!(resume[1] < quit[1]);
        for p in [resume, quit] {
            assert!(p[0] >= pause[0] && p[1] >= pause[1], "{p:?}");
        }
        assert!(quit[1] + quit_size[1] <= pause[1] + size[1] + 0.5);
    }

    /// Phase 5 gate: an inventory grid of one component used by reference.
    #[test]
    fn gate_an_inventory_grid_of_component_slots() {
        let cells: Vec<_> = (0..8)
            .map(|i| {
                serde_json::json!({"name": format!("cell{i}"),
                "instance": {"component": "slot", "inputs": {"count": format!("{i}")}}})
            })
            .collect();
        let at = lay_out(serde_json::json!({
            "components": {"slot": {
                "nodes": [{"name": "slot", "widget": {"kind": "Panel"}, "place": {"size": [64., 64.]},
                    "children": [{"name": "count", "widget": {"kind": "Label", "text": "0"}}]}],
                "exports": [{"name": "count", "widget": "count", "path": "element.content"}]
            }},
            "nodes": [{"name": "bag", "widget": {"kind": "Grid"}, "spacing": {"columns": 4},
                "place": {"mode": anchored("Center", [0., 0.])}, "children": cells}]
        }));
        let slots: Vec<_> = (0..8).map(|i| at[&format!("cell{i}/slot")].0).collect();
        let mut xs: Vec<i32> = slots.iter().map(|p| p[0].round() as i32).collect();
        let mut ys: Vec<i32> = slots.iter().map(|p| p[1].round() as i32).collect();
        xs.sort();
        xs.dedup();
        ys.sort();
        ys.dedup();
        assert_eq!((xs.len(), ys.len()), (4, 2), "{slots:?}");
        // Row-major: the fifth slot starts the second row under the first.
        assert!(near(slots[4][0], slots[0][0]) && slots[4][1] > slots[0][1]);
        assert!(at.contains_key("cell7/count"));
    }

    /// Phase 5 gate: a menu longer than its box scrolls inside it.
    #[test]
    fn gate_a_scroll_menu_clips_what_runs_past_it() {
        let items: Vec<_> = (0..20)
            .map(|i| {
                serde_json::json!({"name": format!("level{i}"),
                "widget": {"kind": "Button", "caption": format!("Level {i}")}})
            })
            .collect();
        let at = lay_out(serde_json::json!({"nodes": [
            {"name": "menu", "widget": {"kind": "List"},
             "place": {"mode": anchored("Center", [0., 0.]), "size": [200., 150.]},
             "children": items}
        ]}));
        let (menu, size, _) = at["menu"];
        let (first, _, clipped) = at["level0"];
        let (last, _, _) = at["level19"];
        assert!(clipped, "items are clipped by the list");
        assert!(first[1] >= menu[1] - 0.5);
        assert!(
            last[1] > menu[1] + size[1],
            "{last:?} past {menu:?} {size:?}"
        );
    }

    /// Phase 5 gate: one menu file the game lists draws the same in two
    /// different scenes.
    #[test]
    fn a_screen_with_a_theme_file_lays_out_in_the_designer() {
        let dir = std::env::temp_dir().join(format!("blockloom-styled-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("assets/ui")).unwrap();
        std::fs::write(
            dir.join("assets/ui/game.blockstyle"),
            r##"{"version": 1, "base": "Light", "tokens": {"panel": "#202020"}, "classes": {"big": {"normal": {"radius": 4}}}}"##,
        )
        .unwrap();
        let screen: blockloom_core::ui_tree::UiScreen = serde_json::from_value(serde_json::json!({
            "stylesheets": ["assets/ui/game.blockstyle"],
            "nodes": [{"name": "menu", "widget": {"kind": "Panel"}, "class": "big",
                "place": {"mode": anchored("Center", [0., 0.]), "size": [200., 100.]}}]
        }))
        .unwrap();
        let document = screen.lower().unwrap();
        let widgets = measure_in(Some(&dir), document);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(widgets.iter().any(|w| w.id == "menu" && w.size[0] > 0.));
    }

    #[test]
    fn gate_one_menu_is_shared_across_scenes() {
        use blockloom_core::ui_layers::{self, UiLayer};
        let dir =
            std::env::temp_dir().join(format!("blockloom-shared-menu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let screen: blockloom_core::ui_tree::UiScreen = serde_json::from_value(serde_json::json!({"nodes": [
            {"name": "menu", "widget": {"kind": "Panel", "modal": true},
             "place": {"mode": anchored("Center", [0., 0.]), "size": [240., 160.]},
             "children": [{"name": "resume", "widget": {"kind": "Button", "caption": "Resume"}}]}
        ]}))
        .unwrap();
        ui_layers::write(&dir, "assets/ui/Pause.blockui", &screen).unwrap();
        let mut settings = blockloom_core::settings::GameSettings::default();
        settings
            .screens
            .push(UiLayer::new("assets/ui/Pause.blockui".to_string()));
        let mut forest = blockloom_core::scene::World::default();
        let mut cave = blockloom_core::scene::World::default();
        cave.interface.nodes.push(blockloom_core::ui_tree::UiNode {
            name: "torch".into(),
            ..Default::default()
        });
        forest.interface.reference_size = [960., 720.];
        let a = ui_layers::scene_interface(Some(&dir), &forest, &settings);
        let b = ui_layers::scene_interface(Some(&dir), &cave, &settings);
        assert!(
            a.errors.is_empty() && b.errors.is_empty(),
            "{:?} {:?}",
            a.errors,
            b.errors
        );
        let (a, b) = (measure(a.document), measure(b.document));
        let pick = |all: &[blockloom_protocol::InterfaceWidgetBounds], id: &str| {
            all.iter()
                .find(|w| w.id == id)
                .map(|w| (w.size, w.transform))
                .unwrap()
        };
        for id in ["menu", "resume"] {
            assert_eq!(pick(&a, id), pick(&b, id), "{id}");
        }
        assert!(b.iter().any(|w| w.id == "torch") && !a.iter().any(|w| w.id == "torch"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
