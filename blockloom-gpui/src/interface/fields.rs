//! Keep text controls alive across repaints and unrelated backend patches.
use super::{Designer, UiAnchor, UiEdit, UiKind, UiTheme, UiWidget, title};
use blockloom_core::ui::{
    UiAccess, UiAction, UiDo, UiEventKind, UiPropertyEdit, UiRole, UiScale, UiTouch, UiTouchControl,
};
use blockstitch_gpui::controls::{ControlEvent, EditAction, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Control, Field};
use gpui::{prelude::*, *};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Property {
    Id,
    Content,
    X,
    Y,
    Width,
    Height,
    Rotation,
    Opacity,
    OffsetX,
    OffsetY,
    Background,
    TextColor,
    TextSize,
    Radius,
    Tooltip,
    SpokenName,
    Items,
    Minimum,
    Maximum,
    OnClick,
    OnChange,
    TouchAction,
    TouchLeft,
    TouchRight,
    TouchUp,
    TouchDown,
    PressedFill,
    PressedImage,
}
use Property::*;

struct Input {
    field: Entity<StitchControl>,
    widget: String,
    value: String,
}

#[derive(Default)]
pub(super) struct Fields(HashMap<Property, Input>);

impl Property {
    fn trigger(self) -> UiEventKind {
        if self == OnChange {
            UiEventKind::Change
        } else {
            UiEventKind::Click
        }
    }
    fn label(self) -> &'static str {
        match self {
            Id => "ID",
            Content => "Content",
            Items => "Items",
            Minimum => "Minimum",
            Maximum => "Maximum",
            OnClick => "On click",
            OnChange => "On change",
            X => "X",
            Y => "Y",
            Width => "Width",
            Height => "Height",
            Rotation => "Rotation",
            Opacity => "Opacity",
            OffsetX => "Offset X",
            OffsetY => "Offset Y",
            Background => "Fill",
            TextColor => "Text color",
            TextSize => "Text size",
            Radius => "Radius",
            Tooltip => "Tooltip",
            SpokenName => "Spoken name",
            TouchAction => "Action",
            TouchLeft => "Left",
            TouchRight => "Right",
            TouchUp => "Up",
            TouchDown => "Down",
            PressedFill => "Pressed fill",
            PressedImage => "Pressed image",
        }
    }
    pub fn text(self, w: &UiWidget) -> String {
        let e = &w.element;
        let paint = &w.style.normal;
        match self {
            Id => e.id.clone(),
            Content => e.content.clone(),
            Items => w.items.join(", "),
            Minimum => e.range[0].to_string(),
            Maximum => e.range[1].to_string(),
            OnClick | OnChange => w
                .actions
                .iter()
                .find_map(|action| match &action.run {
                    UiDo::Broadcast { message } if action.on == self.trigger() => {
                        Some(message.clone())
                    }
                    _ => None,
                })
                .unwrap_or_default(),
            Tooltip => w.tooltip.clone(),
            SpokenName => w.access.label.clone(),
            TouchAction => w.touch.action.clone(),
            TouchLeft => w.touch.left.clone(),
            TouchRight => w.touch.right.clone(),
            TouchUp => w.touch.up.clone(),
            TouchDown => w.touch.down.clone(),
            PressedFill => w.style.pressed.background.clone().unwrap_or_default(),
            PressedImage => w.style.pressed.image.clone().unwrap_or_default(),
            X => e.offset[0].to_string(),
            Y => e.offset[1].to_string(),
            Width => e.size[0].to_string(),
            Height => e.size[1].to_string(),
            Rotation => w.fx.rotation.to_string(),
            Opacity => w.fx.opacity.to_string(),
            OffsetX => w.fx.offset[0].to_string(),
            OffsetY => w.fx.offset[1].to_string(),
            Background => paint.background.clone().unwrap_or_default(),
            TextColor => paint.text_color.clone().unwrap_or_default(),
            TextSize => paint.text_size.map(|n| n.to_string()).unwrap_or_default(),
            Radius => paint.radius.map(|n| n.to_string()).unwrap_or_default(),
        }
    }

    pub fn edit(self, w: &UiWidget, text: &str) -> Result<UiEdit, String> {
        let id = w.element.id.clone();
        let trimmed = text.trim();
        let number = || {
            trimmed
                .parse::<f32>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or_else(|| format!("Enter a number for {}.", self.label()))
        };
        let property = match self {
            Id => {
                return Ok(UiEdit::Rename {
                    id,
                    new_id: trimmed.into(),
                });
            }
            Content => UiPropertyEdit::Content(text.into()),
            Items => UiPropertyEdit::Items(
                text.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
            ),
            Minimum | Maximum => {
                let mut range = w.element.range;
                range[usize::from(self == Maximum)] = number()?;
                UiPropertyEdit::Range(range)
            }
            OnClick | OnChange => {
                let on = self.trigger();
                let mut actions = w.actions.clone();
                let existing = actions.iter().position(|action| {
                    action.on == on && matches!(action.run, UiDo::Broadcast { .. })
                });
                let action = UiAction {
                    on,
                    run: UiDo::Broadcast {
                        message: trimmed.into(),
                    },
                };
                match existing {
                    Some(i) if trimmed.is_empty() => {
                        actions.remove(i);
                    }
                    Some(i) => actions[i] = action,
                    None if !trimmed.is_empty() => actions.push(action),
                    None => {}
                }
                UiPropertyEdit::Actions(actions)
            }
            Tooltip => UiPropertyEdit::Tooltip(text.into()),
            SpokenName => {
                let access = UiAccess {
                    label: trimmed.into(),
                    role: w.access.role,
                };
                access.validate()?;
                UiPropertyEdit::Access(access)
            }
            TouchAction | TouchLeft | TouchRight | TouchUp | TouchDown => {
                let mut touch = w.touch.clone();
                let slot = match self {
                    TouchLeft => &mut touch.left,
                    TouchRight => &mut touch.right,
                    TouchUp => &mut touch.up,
                    TouchDown => &mut touch.down,
                    _ => &mut touch.action,
                };
                *slot = trimmed.into();
                UiPropertyEdit::Touch(touch)
            }
            PressedImage => {
                let mut style = w.style.clone();
                style.pressed.image = (!trimmed.is_empty()).then(|| trimmed.to_owned());
                UiPropertyEdit::Style(Box::new(style))
            }
            X | Y => {
                let mut offset = w.element.offset;
                offset[usize::from(self == Y)] = number()?;
                return Ok(UiEdit::Move { id, offset });
            }
            Width | Height => {
                let mut size = w.element.size;
                size[usize::from(self == Height)] = number()?;
                return Ok(UiEdit::Resize {
                    id,
                    size,
                    offset: w.element.offset,
                });
            }
            Rotation | Opacity | OffsetX | OffsetY => {
                let mut fx = w.fx;
                let n = number()?;
                if n.abs() > 1_000_000. {
                    return Err("Value out of range: enter a smaller number.".into());
                }
                match self {
                    Rotation => fx.rotation = n,
                    Opacity => fx.opacity = n,
                    _ => fx.offset[usize::from(self == OffsetY)] = n,
                }
                UiPropertyEdit::Fx(fx)
            }
            Background | TextColor | TextSize | Radius | PressedFill => {
                let mut style = w.style.clone();
                match self {
                    TextSize | Radius => {
                        let value = if trimmed.is_empty() {
                            None
                        } else {
                            Some(number()?)
                        };
                        if self == TextSize {
                            style.normal.text_size = value;
                        } else {
                            style.normal.radius = value;
                        }
                    }
                    _ => {
                        let color = if trimmed.is_empty() {
                            None
                        } else if trimmed.strip_prefix('#').is_some_and(|hex| {
                            matches!(hex.len(), 6 | 8) && hex.bytes().all(|c| c.is_ascii_hexdigit())
                        }) {
                            Some(trimmed.to_owned())
                        } else {
                            return Err("Enter a color as #RRGGBB or #RRGGBBAA.".into());
                        };
                        match self {
                            Background => style.normal.background = color,
                            PressedFill => style.pressed.background = color,
                            _ => style.normal.text_color = color,
                        }
                    }
                }
                UiPropertyEdit::Style(Box::new(style))
            }
        };
        Ok(UiEdit::SetProperty { id, property })
    }
}

impl Designer {
    pub(super) fn rename_from_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(widget) = self.selected().filter(|w| w.world_actor.is_empty()) else {
            return;
        };
        let id = widget.element.id.clone();
        self.hierarchy.extra.clear();
        #[cfg(not(target_arch = "wasm32"))]
        self.author.close();
        self.inspector_scroll.set_offset(Default::default());
        cx.notify();
        let view = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = view.update(cx, |this, cx| {
                let Some(input) = this.fields.0.get(&Id).filter(|i| i.widget == id) else {
                    return;
                };
                input.field.focus_handle(cx).focus(window, cx);
                input
                    .field
                    .update(cx, |field, cx| field.edit(EditAction::SelectAll, cx));
            });
        });
    }

    fn field(&mut self, prop: Property, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let w = self.selected().unwrap();
        let id = w.element.id.clone();
        let value = prop.text(w);
        let kit = &self.kit;
        let input = self.fields.0.entry(prop).or_insert_with(|| {
            let field = cx.new(|cx| {
                let mut field = StitchControl::new(
                    Control::Field(Field {
                        enabled: true,
                        font_size: Some(12.),
                        placeholder_text: match prop {
                            Background | TextColor | TextSize | Radius => "Theme".into(),
                            Items => "Comma separated".into(),
                            OnClick | OnChange => "Message".into(),
                            TouchAction | TouchLeft | TouchRight | TouchUp | TouchDown => {
                                "Input action".into()
                            }
                            PressedFill => "Same".into(),
                            PressedImage => "assets/...".into(),
                            _ => String::new(),
                        },
                        ..Default::default()
                    }),
                    kit.clone(),
                    window,
                    cx,
                );
                field.size = Some((144., 28.));
                field.set_accessible_name(Some(prop.label().into()), cx);
                field
            });
            cx.subscribe_in(
                &field,
                window,
                move |this, source, event: &ControlEvent, window, cx| {
                    if matches!(
                        event,
                        ControlEvent::Accepted | ControlEvent::EditingFinished
                    ) {
                        let input = &this.fields.0[&prop];
                        let raw = source.read(cx).text().unwrap_or_default();
                        if raw != input.value
                            && let Some(index) = this.tree.indices.get(&input.widget)
                        {
                            let edit = prop.edit(&this.document.widgets[*index], &raw);
                            let previous = input.value.clone();
                            source.update(cx, |field, cx| field.set_text(&previous, cx));
                            match edit {
                                Ok(edit) => this.submit(edit, cx),
                                Err(message) => {
                                    this.problem = Some(message);
                                    cx.notify();
                                }
                            }
                        }
                        if matches!(event, ControlEvent::Accepted) {
                            this.focus.focus(window, cx);
                        }
                    }
                },
            )
            .detach();
            Input {
                field,
                widget: String::new(),
                value: String::new(),
            }
        });
        if input.widget != id || input.value != value {
            input.widget = id;
            input.value = value;
            input.field.update(cx, |f, cx| f.set_text(&input.value, cx));
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .text_color(kit.c("textDim"))
            .child(prop.label())
            .child(input.field.clone())
    }

    pub fn inspector(
        &mut self,
        group: &super::arrange::Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut panel = div()
            .id("ui-properties")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(232.))
            .p(px(10.))
            .gap_1p5()
            .h_full()
            .tracked_list_scroll(window, cx, 1., Some(self.inspector_scroll.clone()))
            .bg(self.kit.c("panel"));
        let Some(w) = self.selected() else {
            panel = panel.child(title("Interface theme"));
            for &theme in UiTheme::ALL {
                let name = if theme == UiTheme::HighContrast {
                    "High contrast"
                } else {
                    theme.name()
                };
                panel = panel.child(
                    self.action(name)
                        .when(theme == self.document.theme, |s| {
                            s.bg(self.kit.c("selection"))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.submit(
                                UiEdit::SetDocument {
                                    theme: Some(theme),
                                    scale: None,
                                },
                                cx,
                            )
                        })),
                );
            }
            panel = panel.child(title("Scaling").mt_2());
            for (name, scale) in [
                ("Constant pixels", UiScale::ConstantPixel),
                ("Scale with size", UiScale::ScaleWithSize),
            ] {
                panel = panel.child(
                    self.action(name)
                        .when(self.document.scale == scale, |s| {
                            s.bg(self.kit.c("selection"))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.submit(
                                UiEdit::SetDocument {
                                    theme: None,
                                    scale: Some(scale),
                                },
                                cx,
                            )
                        })),
                );
            }
            return panel.child(div().mt_2().text_color(self.kit.c("textDim")).child("Select a widget to edit its properties. Open Game to preview the interface in your scene."));
        };
        if !self.hierarchy.extra.is_empty() {
            return panel
                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                    "{} widgets selected",
                    self.hierarchy.extra.len() + 1
                )))
                .child(self.commands(cx))
                .child(self.arrange_controls(group, cx));
        }
        let kind = w.element.kind;
        let anchor = w.element.anchor;
        let id = w.element.id.clone();
        let free = self.tree.free(w);
        let modal = w.element.modal;
        panel = panel
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(13.))
                    .child(format!("{kind:?}")),
            )
            .child(self.commands(cx));
        for prop in [Id, Content, Tooltip] {
            panel = panel.child(self.field(prop, window, cx));
        }
        if kind.selectable() {
            panel = panel.child(self.field(Items, window, cx));
        }
        if matches!(
            kind,
            UiKind::Slider | UiKind::Progress | UiKind::RadialProgress | UiKind::Scrollbar
        ) {
            for prop in [Minimum, Maximum] {
                panel = panel.child(self.field(prop, window, cx));
            }
        }
        if kind == UiKind::Panel {
            panel = panel.child(
                self.action(if modal { "Modal panel" } else { "Make modal" })
                    .when(modal, |s| s.bg(self.kit.c("selection")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(w) = this.selected() {
                            this.submit(
                                UiEdit::SetProperty {
                                    id: w.element.id.clone(),
                                    property: UiPropertyEdit::Modal(!w.element.modal),
                                },
                                cx,
                            );
                        }
                    })),
            );
        }
        panel = panel
            .child(title("Screen reader").mt_2())
            .child(self.field(SpokenName, window, cx))
            .child(self.roles(cx));
        if free {
            panel = panel.child(title("Layout").mt_2());
            for prop in [X, Y, Width, Height] {
                panel = panel.child(self.field(prop, window, cx));
            }
            let mut grid = div().flex().flex_none().flex_wrap().w(px(96.)).gap_1();
            for i in 0..9 {
                let a = UiAnchor::from_index(i);
                let id = id.clone();
                let hover = self.kit.c("hover");
                grid = grid.child(
                    div()
                        .id(("ui-anchor", i))
                        .aria_label(format!("Anchor {a:?}"))
                        .cursor_pointer()
                        .w(px(28.))
                        .h(px(16.))
                        .rounded(px(3.))
                        .flex()
                        .justify_center()
                        .items_center()
                        .bg(self.kit.c("panelRaised"))
                        .hover(move |s| s.bg(hover))
                        .when(a == anchor, |s| s.bg(self.kit.c("selection")))
                        .child(
                            div()
                                .size(px(6.))
                                .rounded(px(3.))
                                .bg(self.kit.c(if a == anchor { "accent" } else { "textDim" })),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.submit(
                                UiEdit::SetProperty {
                                    id: id.clone(),
                                    property: UiPropertyEdit::Anchor(a),
                                },
                                cx,
                            )
                        })),
                );
            }
            panel = panel.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .text_color(self.kit.c("textDim"))
                    .child(div().w(px(60.)).child("Anchor"))
                    .child(grid),
            );
        } else {
            panel = panel.child(
                div()
                    .flex_none()
                    .text_color(self.kit.c("textDim"))
                    .child("Position controlled by the parent or actor."),
            );
        }
        panel = panel
            .child(title("Touch").mt_2())
            .child(self.touch_kinds(cx));
        let control = self.selected().map(|w| w.touch.control).unwrap_or_default();
        let mut touch = Vec::new();
        if control != UiTouchControl::None {
            touch.push(TouchAction);
        }
        if control == UiTouchControl::Stick {
            touch.extend([TouchLeft, TouchRight, TouchUp, TouchDown]);
        }
        if control != UiTouchControl::None {
            touch.push(PressedFill);
            if kind == UiKind::Image {
                touch.push(PressedImage);
            }
        }
        for prop in touch {
            panel = panel.child(self.field(prop, window, cx));
        }
        panel = panel.child(title("Style").mt_2());
        for prop in [Background, TextColor, TextSize, Radius] {
            panel = panel.child(self.field(prop, window, cx));
        }
        if cfg!(target_arch = "wasm32") {
            panel = panel.child(title("Effects").mt_2());
            for prop in [Rotation, Opacity] {
                panel = panel.child(self.field(prop, window, cx));
            }
            if free {
                for prop in [OffsetX, OffsetY] {
                    panel = panel.child(self.field(prop, window, cx));
                }
            }
        }
        panel = panel
            .child(title("Broadcast").mt_2())
            .child(self.field(OnClick, window, cx));
        if kind.is_input() {
            panel = panel.child(self.field(OnChange, window, cx));
        }
        panel
    }
}

impl Designer {
    /// What fingers on the selected widget do, and whether it waits for a
    /// player who uses touch.
    fn touch_kinds(&self, cx: &mut Context<Self>) -> Div {
        let Some(touch) = self.selected().map(|w| w.touch.clone()) else {
            return div();
        };
        let set = |control| UiTouch {
            control,
            ..touch.clone()
        };
        let only = UiTouch {
            touch_only: !touch.touch_only,
            ..touch.clone()
        };
        let choices = [
            ("Not a control", set(UiTouchControl::None)),
            ("Holds an action", set(UiTouchControl::Hold)),
            ("Stick", set(UiTouchControl::Stick)),
        ];
        let mut row = div().flex().flex_none().flex_wrap().gap_1();
        for (name, next) in choices {
            let picked = next == touch;
            row = row.child(self.touch_choice(name, picked, next, cx));
        }
        row.child(self.touch_choice("Only while using touch", touch.touch_only, only, cx))
    }

    fn touch_choice(
        &self,
        name: &'static str,
        picked: bool,
        next: UiTouch,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.action(name)
            .when(picked, |s| s.bg(self.kit.c("selection")))
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(id) = this.selected().map(|w| w.element.id.clone()) else {
                    return;
                };
                let property = UiPropertyEdit::Touch(next.clone());
                this.submit(UiEdit::SetProperty { id, property }, cx);
            }))
    }

    /// What a screen reader calls the selected widget: worked out from its
    /// kind, or one of the roles an author can pick.
    fn roles(&self, cx: &mut Context<Self>) -> Div {
        let Some(w) = self.selected() else {
            return div();
        };
        let current = w.access.role;
        let hover = self.kit.c("hover");
        let mut row = div().flex().flex_none().flex_wrap().gap_1();
        let choices = std::iter::once(None).chain(UiRole::ALL.iter().copied().map(Some));
        for (i, role) in choices.enumerate() {
            let name = role.map_or("From its kind", UiRole::name);
            row = row.child(
                div()
                    .id(("ui-role", i))
                    .h(px(24.))
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .bg(self.kit.c("panelRaised"))
                    .hover(move |s| s.bg(hover))
                    .when(role == current, |s| s.bg(self.kit.c("selection")))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let Some(w) = this.selected() else {
                            return;
                        };
                        let edit = UiEdit::SetProperty {
                            id: w.element.id.clone(),
                            property: UiPropertyEdit::Access(UiAccess {
                                label: w.access.label.clone(),
                                role,
                            }),
                        };
                        this.submit(edit, cx);
                    })),
            );
        }
        div()
            .flex()
            .flex_none()
            .items_start()
            .gap_2()
            .text_color(self.kit.c("textDim"))
            .child(div().w(px(60.)).flex_none().child("Role"))
            .child(row)
    }
}
