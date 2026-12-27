//! Study 091 stage 4: the player's widgets placed where the interface core
//! lays them out. `bevy_ui` still draws and still runs Taffy, but every
//! widget node is absolutely placed at the core's unrounded box, so Bevy's
//! rounding lands on the core's box and the core is the one deciding where
//! things go. The designer stage and Loom paint the same layout.

use crate::ui::UiManager;
use bevy::prelude::*;
use blockloom_ui::{Frame, Interface, Viewport, Widget};

/// The core's widgets, read off the player's element state.
pub(crate) fn widgets(manager: &UiManager) -> Vec<Widget> {
    let focused = manager.focus().unwrap_or_default().to_string();
    manager
        .ids()
        .iter()
        .filter_map(|id| {
            let node = manager.get(id)?;
            let paint = manager.paint(node);
            Some(Widget {
                id: id.clone(),
                parent: node.parent.clone(),
                kind: node.kind,
                anchor: node.spec.anchor,
                offset: node.spec.offset,
                size: node.spec.size,
                layout: node.layout.clone(),
                width: node.style.width,
                height: node.style.height,
                padding: node.style.padding,
                border: paint.border_width.unwrap_or(0.).max(0.),
                shown: node.on(),
                shift: node.shift(),
                rotation: node.fx.rotation,
                text: crate::ui::display_text(node, *id == focused),
                text_size: paint.text_size.unwrap_or(crate::ui::text_size()),
                // Bevy's `ScrollPosition` scrolls a list's children here.
                scroll: 0.,
            })
        })
        .collect()
}

/// The screen the core lays out on: the document's safe area, reference
/// size and scale mode, the way `ui_systems::canvas` reads them.
pub(crate) fn frame(manager: &UiManager, device_insets: [f32; 4]) -> Frame {
    Frame {
        insets: blockloom_core::ui::effective_safe_area(manager.document.safe_area, device_insets),
        reference_size: manager.document.reference_size,
        scale_with_size: manager.document.scale == blockloom_core::ui::UiScale::ScaleWithSize,
    }
}

/// What the last layout was made from, so an unchanged screen isn't laid
/// out again.
#[derive(Default)]
pub struct CoreLayout {
    made_from: Option<(Vec<Widget>, Frame, Viewport)>,
    /// Each widget's node as last placed, in logical pixels.
    placed: Vec<(String, [f32; 4])>,
}

/// Lays each panel's widgets out in the core, and the flat interface's, and
/// places every widget node there.
/// Runs after the systems that write widget state and before `bevy_ui`'s
/// layout. A widget mid-transition keeps the size its tween is writing, as
/// the core doesn't tween sizes.
pub fn place_from_core(
    manager: Res<UiManager>,
    cameras: Query<&Camera, With<crate::world::WorldCamera>>,
    ui_scale: Res<bevy::ui::UiScale>,
    insets: Option<Res<crate::ui::DeviceInsets>>,
    mut nodes: Query<(&mut Node, Has<crate::ui_systems::UiTween>)>,
    panels: Query<(Entity, &crate::panels::PanelRoot)>,
    mut layouts: Local<std::collections::HashMap<Option<Entity>, CoreLayout>>,
) {
    let mut on: std::collections::HashMap<Option<Entity>, Vec<Widget>> = Default::default();
    for widget in widgets(&manager) {
        let home = manager.home(&widget.id).map(|(_, home)| home);
        on.entry(home).or_default().push(widget);
    }
    layouts.retain(|home, _| home.is_none() || on.contains_key(home));
    // A panel's texture is drawn pixel for pixel, with no notch to clear.
    for (panel, size) in &panels {
        if let Some(widgets) = on.remove(&Some(panel)) {
            let viewport = Viewport {
                physical: size.0.to_array(),
                scale_factor: ui_scale.0.max(0.01),
            };
            let layout = layouts.entry(Some(panel)).or_default();
            layout.place(
                widgets,
                frame(&manager, [0.; 4]),
                viewport,
                &manager,
                &mut nodes,
            );
        }
    }
    let Some(target) = cameras
        .iter()
        .next()
        .and_then(|c| c.computed.target_info.clone())
    else {
        return;
    };
    let viewport = Viewport {
        physical: target.physical_size.to_array(),
        scale_factor: target.scale_factor * ui_scale.0.max(0.01),
    };
    layouts.entry(None).or_default().place(
        on.remove(&None).unwrap_or_default(),
        frame(&manager, insets.map_or([0.; 4], |i| i.0)),
        viewport,
        &manager,
        &mut nodes,
    );
}

impl CoreLayout {
    fn place(
        &mut self,
        widgets: Vec<Widget>,
        frame: Frame,
        viewport: Viewport,
        manager: &UiManager,
        nodes: &mut Query<(&mut Node, Has<crate::ui_systems::UiTween>)>,
    ) {
        let key = (widgets, frame, viewport);
        if self.made_from.as_ref() != Some(&key) {
            let mut interface = Interface::new(key.0.clone(), frame, viewport);
            interface.compute();
            let sf = viewport.scale_factor;
            self.placed = interface
                .locals()
                .into_iter()
                .map(|l| {
                    (
                        l.id,
                        [
                            l.location[0] / sf,
                            l.location[1] / sf,
                            l.size[0] / sf,
                            l.size[1] / sf,
                        ],
                    )
                })
                .collect();
            self.made_from = Some(key);
        }
        for (id, [x, y, w, h]) in &self.placed {
            let Some(element) = manager.get(id) else {
                continue;
            };
            let Ok((mut node, tweening)) = nodes.get_mut(element.entity) else {
                continue;
            };
            let mut wanted = node.clone();
            wanted.position_type = PositionType::Absolute;
            wanted.left = Val::Px(*x);
            wanted.top = Val::Px(*y);
            wanted.right = Val::Auto;
            wanted.bottom = Val::Auto;
            wanted.margin = UiRect::ZERO;
            if !tweening {
                wanted.width = Val::Px(*w);
                wanted.height = Val::Px(*h);
                wanted.min_width = Val::Auto;
                wanted.min_height = Val::Auto;
                wanted.max_width = Val::Auto;
                wanted.max_height = Val::Auto;
                wanted.aspect_ratio = None;
            }
            if *node != wanted {
                *node = wanted;
            }
        }
    }
}
