//! Player-side room controls. Only the integrated server can open or kick.
use super::*;
use crate::server::{Following, LinkChange, LinkRequest};
use blockloom_net::game::Invite;
use blockloom_net::relay::HostPass;
use blockloom_protocol::EditorMessage;

#[cfg(target_os = "android")]
mod clipboard;
#[cfg(not(target_os = "android"))]
#[path = "lobby/desktop.rs"]
mod clipboard;

#[derive(Clone, PartialEq)]
enum Action {
    Toggle,
    Host,
    Relay(HostPass),
    Stop,
    Join(Invite),
    More,
    Kick(u64),
    Lock(bool),
    Leave,
    Copy(Invite),
    ShowCode(Invite),
    HideCode,
    Paste,
}

#[derive(Clone, PartialEq)]
struct Row {
    rect: Rect,
    label: String,
    action: Option<Action>,
}

#[derive(Default)]
struct Menu {
    open: bool,
    page: usize,
    message: Option<String>,
    copy_result: Option<&'static str>,
    share_seconds: Option<u64>,
    pasted: Option<Invite>,
    pass: Option<HostPass>,
    code: Option<Invite>,
    selected: Option<Action>,
    rows: Vec<Row>,
    face: Option<Handle<Font>>,
}

#[derive(Component)]
struct Panel;

fn bounds(rows: &[Row]) -> Option<Rect> {
    let panel = Rect::from_corners(rows.first()?.rect.min, rows.last()?.rect.max);
    Some(panel.inflate(4.))
}

fn private_code(invite: &Invite) -> Option<Image> {
    use bevy::asset::RenderAssetUsages;
    use bevy::image::ImageSampler;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    use qrcodegen::{QrCode, QrCodeEcc};
    let code = QrCode::encode_text(&invite.encode(), QrCodeEcc::Medium).ok()?;
    // Keep the four-module white border, even on a dark background.
    let size = code.size() + 8;
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let v = if code.get_module(x - 4, y - 4) {
                0
            } else {
                255
            };
            pixels.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: size as u32,
            height: size as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::nearest();
    Some(image)
}

fn notice(why: &str) -> &'static str {
    if why.contains("Guest removed") {
        "The host removed you from this game."
    } else if why.contains("Joins paused") {
        "The host paused joins. Try again later."
    } else if why.contains("LAN closed") {
        "The host stopped the session."
    } else if why.contains("installed game build") {
        "Game versions differ. Update both games."
    } else if why.contains("Relay") {
        "Room unavailable. Check the invite."
    } else if why.contains("full") {
        "Game full. Try again when a player leaves."
    } else {
        "Connection lost. Check Wi-Fi and rejoin."
    }
}

impl Menu {
    #[cfg(any(target_os = "android", test))]
    fn update_share(
        &mut self,
        lobby: &crate::lan::Lobby,
        copied: Option<([u8; 32], std::time::Instant)>,
        now: std::time::Instant,
    ) {
        self.share_seconds = copied.and_then(|(fingerprint, until)| {
            let host = lobby.hosted.as_ref()?;
            if host.fingerprint.0 != fingerprint || lobby.locked || !lobby.seats.is_empty() {
                return None;
            }
            let left = until.checked_duration_since(now)?;
            (!left.is_zero()).then(|| left.as_secs() + u64::from(left.subsec_nanos() > 0))
        });
    }

    fn hit(&self, point: Vec2) -> Option<Action> {
        self.rows
            .iter()
            .find(|row| row.rect.contains(point))?
            .action
            .clone()
    }

    fn navigate(&mut self, back: bool) {
        let options: Vec<_> = self
            .rows
            .iter()
            .filter_map(|row| row.action.as_ref())
            .collect();
        if options.is_empty() {
            self.selected = None;
            return;
        }
        let last = options.len() - 1;
        let next = match options
            .iter()
            .position(|a| Some(*a) == self.selected.as_ref())
        {
            Some(i) if back => (i + last) % options.len(),
            Some(i) => (i + 1) % options.len(),
            None if back => last,
            None => 0,
        };
        self.selected = Some(options[next].clone());
    }

    fn key(&mut self, keys: &mut ButtonInput<KeyCode>, back: bool) -> Option<Action> {
        use KeyCode::*;
        let toggle = keys.just_pressed(F8) || (self.open && (back || keys.just_pressed(Escape)));
        keys.reset(F8);
        if toggle {
            if self.open {
                keys.reset(Escape);
            }
            return Some(Action::Toggle);
        }
        if !self.open {
            return None;
        }
        let up = keys.just_pressed(ArrowUp);
        let down = keys.just_pressed(ArrowDown) || keys.just_pressed(Tab);
        let activate = keys.just_pressed(Enter) || keys.just_pressed(NumpadEnter);
        for code in [ArrowUp, ArrowDown, Tab, Enter, NumpadEnter] {
            keys.reset(code);
        }
        if up || down {
            self.navigate(up);
        } else if activate && self.rows.iter().any(|r| r.action == self.selected) {
            // Never transfer selection to a new guest in the same row.
            return self.selected.clone();
        }
        None
    }

    fn layout(
        &self,
        room: Room,
        lobby: &crate::lan::Lobby,
        announce: bool,
        guest: Option<u8>,
    ) -> Vec<Row> {
        let [left, top, right, bottom] = room.insets;
        let end = room.size.x - right - 8.;
        let mut y = top + 8.;
        let width = (end - left - 8.).clamp(
            0.,
            if self.open {
                264.
            } else if cfg!(target_os = "android") {
                92.
            } else {
                116.
            },
        );
        if self.open && guest.is_none() && self.code.is_some() && self.code == lobby.hosted {
            let side = width.min((room.size.y - bottom - y - 56.).max(0.));
            return vec![
                Row {
                    rect: Rect::new(end - side, y, end, y + 44.),
                    label: "Hide private QR code".into(),
                    action: Some(Action::HideCode),
                },
                Row {
                    rect: Rect::new(end - side, y + 48., end, y + 48. + side),
                    label: "Private game invite".into(),
                    action: None,
                },
            ];
        }
        let slots = if lobby.seats.len() > 1 {
            8.
        } else if lobby.seats.is_empty() {
            6.
        } else {
            7.
        };
        let height = ((room.size.y - bottom - y - 8.) / slots).clamp(26., 48.);
        let mut rows = Vec::new();
        let mut row = |label: String, action: Option<Action>| {
            rows.push(Row {
                rect: Rect::from_corners(
                    Vec2::new(end - width, y),
                    Vec2::new(end, y + height - 3.),
                ),
                label,
                action,
            });
            y += height;
        };
        let title = if self.open {
            "Close menu"
        } else if guest.is_some() {
            "Playing"
        } else if lobby.connecting {
            "Connecting"
        } else if lobby.hosted.is_some() {
            "Hosting"
        } else {
            "Multiplayer"
        };
        row(
            if cfg!(target_os = "android") {
                title.into()
            } else {
                format!("{title}  F8")
            },
            Some(Action::Toggle),
        );
        if self.open {
            if let Some(player) = guest {
                row(
                    if player == 0 {
                        "Joining game…".into()
                    } else {
                        format!("Playing as Player {player}")
                    },
                    None,
                );
                row("Leave game".into(), Some(Action::Leave));
            } else if lobby.connecting {
                row("Connecting to private relay…".into(), None);
                row("Cancel".into(), Some(Action::Stop));
            } else if let Some(host) = &lobby.hosted {
                let count = lobby.seats.len();
                let guests = if count == 1 {
                    "1 guest".to_string()
                } else {
                    format!("{count} guests")
                };
                let address = if host.relay.is_some() {
                    "Private relay".into()
                } else {
                    host.address.to_string()
                };
                row(format!("{address}   {guests}"), None);
                row(
                    match self.share_seconds {
                        Some(s) => format!("Copied. Return within {s} s."),
                        None => self.copy_result.unwrap_or("Copy private invite").into(),
                    },
                    Some(Action::Copy(host.clone())),
                );
                row(
                    "Show private QR code".into(),
                    Some(Action::ShowCode(host.clone())),
                );
                if !lobby.seats.is_empty() {
                    let (id, seat) = lobby.seats[self.page % lobby.seats.len()];
                    row(
                        format!("Remove Player {}", seat + 1),
                        Some(Action::Kick(id)),
                    );
                    if lobby.seats.len() > 1 {
                        row("Next guest".into(), Some(Action::More));
                    }
                }
                row(
                    if lobby.locked {
                        "Allow joins"
                    } else {
                        "Pause joins"
                    }
                    .into(),
                    Some(Action::Lock(!lobby.locked)),
                );
                row("Stop hosting".into(), Some(Action::Stop));
            } else {
                row(
                    if announce {
                        "Host for anyone on this LAN"
                    } else {
                        "Host by private invite"
                    }
                    .into(),
                    Some(Action::Host),
                );
                row("Paste invite or host pass".into(), Some(Action::Paste));
                if let Some(why) = self.message.as_ref() {
                    row(why.clone(), None);
                } else if let Some(error) = &lobby.error {
                    let why = if error.contains("Relay") {
                        "Check the host pass and relay."
                    } else {
                        "Cannot host. Check Wi-Fi and port."
                    };
                    row(why.into(), None);
                }
                if let Some(pass) = &self.pass {
                    row(
                        format!("Host via {}", pass.address),
                        Some(Action::Relay(pass.clone())),
                    );
                } else if let Some(invite) = &self.pasted {
                    row(
                        format!("Join {}", invite.address),
                        Some(Action::Join(invite.clone())),
                    );
                } else if !lobby.games.is_empty() {
                    let game = &lobby.games[self.page % lobby.games.len()];
                    let name = game
                        .name
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(38)
                        .collect::<String>();
                    row(
                        format!("Join {name}"),
                        Some(Action::Join(game.invite.clone())),
                    );
                    if lobby.games.len() > 1 {
                        row("Next game".into(), Some(Action::More));
                    }
                } else {
                    row("Looking for nearby games…".into(), None);
                }
            }
        }
        rows
    }

    fn act(
        &mut self,
        action: Action,
        e: &mut Engine,
        link: Option<&Following>,
        request: &mut LinkRequest,
    ) {
        self.message = None;
        self.copy_result = None;
        self.pasted = None;
        self.pass = None;
        self.code = None;
        self.selected = None;
        #[cfg(target_os = "android")]
        if !matches!(
            action,
            Action::Toggle | Action::More | Action::ShowCode(_) | Action::HideCode
        ) {
            e.lan.copied = None;
        }
        let command = |e: &mut Engine, message| {
            if let Some(server) = link {
                if !server.remote() {
                    server.editor(message);
                }
            } else {
                match message {
                    EditorMessage::OpenLan { bind, max_guests } => {
                        crate::lan::open(e, &bind, max_guests)
                    }
                    EditorMessage::OpenRelay { pass, max_guests } => {
                        crate::lan::open_relay(e, &pass.0, max_guests)
                    }
                    EditorMessage::CloseLan => crate::lan::close(e),
                    EditorMessage::LockLan { locked } => crate::lan::lock(e, locked),
                    EditorMessage::KickGuest { id } => crate::lan::kick(e, id),
                    _ => {}
                }
            }
        };
        match action {
            Action::Toggle => {
                self.open = !self.open;
                self.page = 0;
            }
            Action::Host => {
                let msg = EditorMessage::OpenLan {
                    bind: crate::lan::host_address(e),
                    max_guests: e.project.multiplayer.max_guests,
                };
                command(e, msg);
            }
            Action::Relay(pass) => {
                command(
                    e,
                    EditorMessage::OpenRelay {
                        pass: blockloom_protocol::PrivateCode(pass.encode()),
                        max_guests: e.project.multiplayer.max_guests,
                    },
                );
            }
            Action::Stop => command(e, EditorMessage::CloseLan),
            Action::Lock(locked) => command(e, EditorMessage::LockLan { locked }),
            Action::Kick(id) => command(e, EditorMessage::KickGuest { id }),
            Action::More => self.page = self.page.wrapping_add(1),
            Action::Leave => {
                request.0 = Some(LinkChange::Leave);
                self.open = false;
            }
            Action::Join(invite) => {
                request.0 = Some(LinkChange::Join(invite.encode()));
                self.open = false;
            }
            Action::Copy(invite) => {
                self.copy_result = match clipboard::invite(Some(&invite.encode())) {
                    #[cfg(target_os = "android")]
                    Ok(_) if e.lan.lobby.seats.is_empty() && !e.lan.lobby.locked => {
                        use std::time::{Duration, Instant};
                        e.lan.copied = Some((
                            invite.fingerprint.0,
                            Instant::now() + Duration::from_secs(60),
                        ));
                        None
                    }
                    Ok(_) => Some("Invite copied. Share privately."),
                    Err(_) => Some("Copy failed. Tap to retry."),
                };
            }
            Action::ShowCode(invite) => self.code = Some(invite),
            Action::HideCode => {}
            Action::Paste => {
                let pasted = clipboard::invite(None)
                    .ok()
                    .filter(|s| s.len() <= 512)
                    .unwrap_or_default();
                if let Ok(invite) = Invite::decode(pasted.trim()) {
                    self.pasted = Some(invite);
                } else if let Ok(pass) = HostPass::decode(pasted.trim()) {
                    self.pass = Some(pass);
                } else {
                    self.message = Some("Copy an invite or a host pass first.".into());
                }
            }
        }
    }
}

pub(super) fn register(app: &mut App) {
    app.add_systems(
        Update,
        panel
            .after(crate::world::rebuild_world)
            .before(follow)
            .before(crate::world::back_button),
    );
}

#[allow(clippy::too_many_arguments)]
fn panel(
    mut commands: Commands,
    mut menu: Local<Menu>,
    mut engine: NonSendMut<Engine>,
    mut thumbs: ResMut<TouchControls>,
    link: Option<Res<Following>>,
    request: Option<ResMut<LinkRequest>>,
    mut touches: MessageReader<TouchInput>,
    mut presses: MessageReader<KeyboardInput>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut mouse: ResMut<ButtonInput<MouseButton>>,
    window: Query<&Window, With<PrimaryWindow>>,
    scale: Option<Res<UiScale>>,
    insets: Option<Res<DeviceInsets>>,
    mut fonts: Option<ResMut<Assets<Font>>>,
    mut images: Option<ResMut<Assets<Image>>>,
    panels: Query<Entity, With<Panel>>,
) {
    let Some(mut request) = request else { return };
    let Ok(window) = window.single() else { return };
    let ui = scale.map_or(1., |v| v.0.max(0.01));
    let room = Room {
        size: window.size() / ui,
        insets: insets.map_or([0.; 4], |i| i.0.map(|side| side / ui)),
    };
    let settings = &engine.project.multiplayer;
    let active =
        engine.running && settings.enabled && !settings.hide_touch_menu && thumbs.automatic;
    thumbs.menu_keyboard = false;
    thumbs
        .menu_touches
        .retain(|_, ended| window.focused && !*ended);
    if !active {
        touches.clear();
        presses.clear();
        thumbs.menu_touches.clear();
        thumbs.menu_open = false;
        if !menu.rows.is_empty() {
            for entity in &panels {
                commands.entity(entity).despawn();
            }
            *menu = default();
        }
        return;
    }
    let previous = menu.selected.clone();
    if let Some(why) = engine.lan.notice.take() {
        menu.open = true;
        menu.selected = None;
        menu.message = Some(notice(&why).to_string());
    }
    thumbs.menu_keyboard = menu.open;
    let back = presses.read().any(|key| {
        key.state == ButtonState::Pressed
            && !key.repeat
            && key.logical_key == bevy::input::keyboard::Key::BrowserBack
    });
    presses.clear();
    if window.focused
        && let Some(action) = menu.key(&mut keys, back)
    {
        menu.act(action, &mut engine, link.as_deref(), &mut request);
    }
    for event in touches.read() {
        if event.phase == TouchPhase::Started {
            let at = event.position / ui;
            if bounds(&menu.rows).is_some_and(|rect| rect.contains(at)) {
                thumbs.menu_touches.insert(event.id, false);
                if let Some(action) = menu.hit(at) {
                    menu.act(action, &mut engine, link.as_deref(), &mut request);
                }
            }
        } else if matches!(event.phase, TouchPhase::Ended | TouchPhase::Canceled)
            && let Some(ended) = thumbs.menu_touches.get_mut(&event.id)
        {
            *ended = true;
        }
    }
    if !cfg!(target_os = "android")
        && window.focused
        && (!engine.wants_cursor_locked || menu.open)
        && mouse.just_pressed(MouseButton::Left)
        && let Some(at) = window.cursor_position().map(|p| p / ui)
        && bounds(&menu.rows).is_some_and(|b| b.contains(at))
    {
        mouse.reset(MouseButton::Left);
        if thumbs.menu_touches.is_empty()
            && let Some(action) = menu.hit(at)
        {
            menu.act(action, &mut engine, link.as_deref(), &mut request);
        }
    }
    thumbs.menu_open = menu.open;
    thumbs.menu_keyboard |= menu.open;
    let seat = link.as_ref().and_then(|f| f.remote_player());
    #[cfg(target_os = "android")]
    menu.update_share(
        &engine.lan.lobby,
        engine.lan.copied,
        std::time::Instant::now(),
    );
    if engine.lan.lobby.hosted.is_none() {
        menu.copy_result = None;
    }
    if !window.focused || seat.is_some() || menu.code != engine.lan.lobby.hosted {
        menu.code = None;
    }
    let rows = menu.layout(
        room,
        &engine.lan.lobby,
        engine.project.multiplayer.announce,
        seat,
    );
    if menu.rows == rows && menu.selected == previous {
        return;
    }
    if !rows.iter().any(|r| r.action == menu.selected) {
        menu.selected = None;
    }
    menu.rows = rows;
    for entity in &panels {
        commands.entity(entity).despawn();
    }
    if menu.face.is_none()
        && let Some(fonts) = fonts.as_mut()
    {
        menu.face = Some(fonts.add(Font::from_bytes(
            include_bytes!("../../../res/fonts/AtkinsonHyperlegibleNext-SemiBold.ttf").to_vec(),
        )));
    }
    if menu.open
        && let Some(rect) = bounds(&menu.rows)
    {
        commands.spawn((
            Panel,
            GlobalZIndex(47),
            Node {
                position_type: PositionType::Absolute,
                left: px(rect.min.x),
                top: px(rect.min.y),
                width: px(rect.width()),
                height: px(rect.height()),
                border_radius: BorderRadius::all(px(9.)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.08, 0.10, 0.13)),
        ));
    }
    for row in &menu.rows {
        let rect = row.rect;
        let button = row.action.is_some();
        if !button
            && let Some(invite) = &menu.code
            && let Some(images) = images.as_mut()
            && let Some(image) = private_code(invite)
        {
            commands.spawn((
                Panel,
                GlobalZIndex(48),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(rect.min.x),
                    top: px(rect.min.y),
                    width: px(rect.width()),
                    height: px(rect.height()),
                    ..default()
                },
                ImageNode::new(images.add(image)),
                named(Role::Label, &row.label),
            ));
            continue;
        }
        commands
            .spawn((
                Panel,
                GlobalZIndex(48),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(rect.min.x),
                    top: px(rect.min.y),
                    width: px(rect.width()),
                    height: px(rect.height()),
                    border_radius: BorderRadius::all(px(6.)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(if button && menu.selected == row.action {
                    Color::srgb(0.19, 0.36, 0.61)
                } else if button {
                    Color::srgb(0.18, 0.21, 0.26)
                } else {
                    Color::srgb(0.08, 0.10, 0.13)
                }),
                named(if button { Role::Button } else { Role::Label }, &row.label),
            ))
            .with_child((
                Text::new(&row.label),
                TextFont {
                    font: menu.face.clone().unwrap_or_default().into(),
                    font_size: FontSize::Px(14.),
                    ..default()
                },
                TextLayout::justify(Justify::Center),
                TextColor(Color::WHITE),
                Node {
                    max_width: Val::Percent(96.),
                    ..default()
                },
            ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lan::Lobby;
    use blockloom_net::announce::Heard;

    fn invite(port: u16) -> Invite {
        Invite::decode(&format!(
            "blockloom-lan/1|127.0.0.1:{port}|{}|{}|{}",
            "ab".repeat(32),
            "cd".repeat(32),
            "ef".repeat(32)
        ))
        .unwrap()
    }

    fn room() -> Room {
        Room {
            size: Vec2::new(732., 330.),
            insets: [32., 8., 24., 16.],
        }
    }

    #[test]
    fn share_countdown_applies_only_to_the_copied_empty_room() {
        use std::time::{Duration, Instant};
        let mut menu = Menu {
            open: true,
            ..default()
        };
        let host = invite(7777);
        let now = Instant::now();
        let until = now + Duration::from_millis(59400);
        let copied = Some((host.fingerprint.0, until));
        let mut lobby = Lobby {
            hosted: Some(host),
            ..default()
        };
        menu.update_share(&lobby, copied, now);
        assert_eq!(menu.share_seconds, Some(60));
        menu.update_share(&lobby, copied, now + Duration::from_secs(50));
        assert!(
            menu.layout(room(), &lobby, false, None)
                .iter()
                .any(|row| row.label == "Copied. Return within 10 s.")
        );
        menu.update_share(&lobby, copied, until);
        assert!(menu.share_seconds.is_none());
        menu.update_share(&lobby, Some(([0; 32], until)), now);
        assert!(menu.share_seconds.is_none());
        menu.update_share(&lobby, None, now);
        assert!(menu.share_seconds.is_none());
        lobby.seats.push((7, 1));
        menu.update_share(&lobby, copied, now);
        assert!(menu.share_seconds.is_none());
        menu.update_share(&Lobby::default(), copied, now);
        assert!(
            menu.layout(room(), &Lobby::default(), false, None)
                .iter()
                .all(|row| !row.label.contains("Copied"))
        );
    }

    #[test]
    fn private_relay_needs_confirmation_and_waits_before_sharing() {
        let secret = "ab".repeat(32);
        let pass = HostPass::decode(&format!(
            "blockloom-host/1|127.0.0.1:7780|{secret}|{secret}"
        ))
        .unwrap();
        let menu = Menu {
            open: true,
            pass: Some(pass.clone()),
            ..default()
        };
        let rows = menu.layout(room(), &Lobby::default(), true, None);
        assert!(rows.iter().any(|row| row.label == "Host via 127.0.0.1:7780"
            && row.action == Some(Action::Relay(pass.clone()))));
        assert!(rows.iter().all(|row| !row.label.contains(&secret)));
        let connecting = Lobby {
            connecting: true,
            ..default()
        };
        let rows = menu.layout(room(), &connecting, true, None);
        assert!(rows.iter().any(|row| row.action == Some(Action::Stop)));
        assert!(
            rows.iter()
                .all(|row| !matches!(row.action, Some(Action::Copy(_) | Action::ShowCode(_))))
        );
        let text = format!(
            "blockloom-relay/1|127.0.0.1:7780|{secret}|{secret}|{secret}|{secret}|{secret}"
        );
        let invite = Invite::decode(&text).unwrap();
        assert!(private_code(&invite).is_some());
        let hosted = Lobby {
            hosted: Some(invite),
            ..default()
        };
        assert!(
            menu.layout(room(), &hosted, true, None)
                .iter()
                .any(|row| row.label.starts_with("Private relay"))
        );
    }

    #[test]
    fn multiplayer_menu_respects_cutouts_and_the_host_only_manages_guests() {
        let lobby = Lobby {
            hosted: Some(invite(7777)),
            seats: vec![(7, 1), (14, 2)],
            ..default()
        };
        let menu = Menu {
            open: true,
            page: 1,
            ..default()
        };
        let rows = menu.layout(room(), &lobby, true, None);
        assert!(
            rows.iter().all(|row| row.rect.max.x <= 708.
                && row.rect.min.y >= 8.
                && row.rect.max.y <= 314.)
        );
        assert!(
            rows.iter()
                .any(|row| matches!(row.action, Some(Action::Kick(14))))
        );
        assert!(
            rows.iter()
                .any(|row| matches!(row.action, Some(Action::Stop)))
        );
        assert!(
            !rows
                .iter()
                .any(|row| matches!(row.action, Some(Action::Leave)))
        );
        let guest = menu.layout(room(), &lobby, false, Some(3));
        assert!(guest.iter().any(|row| row.label == "Playing as Player 3"));
        assert!(
            guest
                .iter()
                .any(|row| matches!(row.action, Some(Action::Leave)))
        );
        assert!(
            !guest
                .iter()
                .any(|row| matches!(row.action, Some(Action::Kick(_) | Action::Stop)))
        );
    }

    #[test]
    fn a_private_code_stays_with_its_room_and_fits_the_short_screen_edge() {
        let private = invite(7000);
        let pixels = private_code(&private).unwrap();
        let size = pixels.width() as usize;
        let bytes = pixels.data.unwrap();
        assert!(bytes[..4 * size * 4].iter().all(|&x| x == 255));
        assert_eq!(&bytes[(4 * size + 4) * 4..][..4], &[0, 0, 0, 255]);
        let mut lobby = Lobby {
            hosted: Some(private.clone()),
            ..default()
        };
        let mut menu = Menu {
            open: true,
            ..default()
        };
        let regular = menu.layout(room(), &lobby, false, None);
        assert!(
            regular
                .iter()
                .any(|row| row.action == Some(Action::ShowCode(private.clone())))
        );
        menu.code = Some(private);
        let rows = menu.layout(room(), &lobby, false, None);
        assert_eq!(rows.len(), 2);
        assert!(matches!(rows[0].action, Some(Action::HideCode)));
        let rect = rows[1].rect;
        assert_eq!(rect.width(), rect.height());
        assert!(rect.max.x <= 708. && rect.max.y <= 314.);
        lobby.hosted = Some(invite(7001));
        assert!(
            menu.layout(room(), &lobby, false, None)
                .iter()
                .all(|row| row.action != Some(Action::HideCode))
        );
    }

    #[test]
    fn keyboard_uses_the_highlighted_guest_only_and_eats_menu_input() {
        use KeyCode::*;
        let mut lobby = Lobby {
            hosted: Some(invite(7777)),
            seats: vec![(7, 1)],
            ..default()
        };
        let mut menu = Menu::default();
        let mut keys = ButtonInput::default();
        assert!(menu.key(&mut keys, true).is_none());
        keys.press(F8);
        assert!(matches!(menu.key(&mut keys, false), Some(Action::Toggle)));
        assert!(!keys.pressed(F8));
        menu.open = true;
        menu.rows = menu.layout(room(), &lobby, false, None);
        for _ in 0..3 {
            keys.press(ArrowUp);
            assert!(menu.key(&mut keys, false).is_none());
            assert!(!keys.pressed(ArrowUp));
        }
        keys.press(Enter);
        assert!(matches!(menu.key(&mut keys, false), Some(Action::Kick(7))));
        assert!(!keys.just_pressed(Enter));
        lobby.seats[0].0 = 42;
        menu.rows = menu.layout(room(), &lobby, false, None);
        keys.press(Enter);
        assert!(menu.key(&mut keys, false).is_none());
        keys.press(Escape);
        assert!(matches!(menu.key(&mut keys, false), Some(Action::Toggle)));
        assert!(!keys.pressed(Escape));
        assert!(matches!(menu.key(&mut keys, true), Some(Action::Toggle)));
    }

    #[test]
    fn pagination_uses_the_visible_invite_and_keeps_tokens_private() {
        let games = (1..4)
            .map(|port| Heard {
                name: format!("Match {port}"),
                invite: invite(port),
            })
            .collect();
        let lobby = Lobby { games, ..default() };
        let menu = Menu {
            open: true,
            page: 4,
            ..default()
        };
        let rows = menu.layout(room(), &lobby, false, None);
        let selected = rows
            .iter()
            .find(|row| matches!(row.action, Some(Action::Join(_))))
            .unwrap();
        assert_eq!(selected.label, "Join Match 2");
        assert!(selected.action == Some(Action::Join(invite(2))));
        assert!(!format!("{lobby:?}").contains(&"cd".repeat(32)));
    }
}
