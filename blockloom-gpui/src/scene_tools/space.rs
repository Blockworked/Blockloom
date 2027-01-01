//! Curved space: open the scene as one, put rooms, halls and travellers in
//! it, and measure the ways between things.
use super::model::{Kind::*, Page, Sheet, field};
use super::operations::Operation::{self, *};
use crate::backend::Command;
use blockloom_core::curved::rooms::SIDES;
use blockloom_core::curved::{Curve, Geometry};
use serde_json::{Map, Value, json};

const CURVES: &[&str] = &["Hyperbolic", "Spherical", "Flat"];
const MOVES: &[&str] = &["Fly", "Walk"];
/// What each side of a room is called on the form.
const WAYS: [(&str, &str); 6] = [
    ("Way through right", "right"),
    ("Way through left", "left"),
    ("Way through above", "ceiling"),
    ("Way through below", "floor"),
    ("Way through behind", "back"),
    ("Way through ahead", "front"),
];

/// What the forms start with: the scene's own space, and the selected actor
/// as the spot to build from.
pub(super) fn source(state: &Value) -> Value {
    let project = &state["project"];
    let mut geometry: Geometry =
        serde_json::from_value(project["world"]["geometry"].clone()).unwrap_or_default();
    if geometry.curve == Curve::Off {
        geometry.curve = Curve::Hyperbolic;
    }
    let from = (project["actors"].as_array().into_iter().flatten())
        .find(|a| a["id"] == state["selected_actor"])
        .and_then(|a| a["name"].as_str())
        .unwrap_or_default();
    json!({
        "space": {"curve": geometry.curve, "radius": geometry.radius, "edge": geometry.edge,
            "sight": geometry.sight, "moves": "Fly"},
        "room": {"name": "Room", "from": from, "right": 0.0, "up": 0.0, "ahead": 0.0,
            "wide": 5.0, "high": 4.0, "long": 5.0, "thick": 0.2, "color": "#9AA7B2",
            "lamp": 60000.0, "way": [1.6, 2.0], "walls": {"right": false, "left": false, "ceiling": true,
                "floor": true, "back": false, "front": true}},
        "hall": {"name": "Hall", "from": from, "to": "", "wide": 2.2, "high": 2.2, "thick": 0.2,
            "start": 0.0, "end": 0.0, "color": "#9AA7B2"},
        "traveller": {"name": "Traveller", "from": from, "right": 0.0, "up": 0.0, "ahead": 0.0,
            "moves": "Fly", "camera": true, "speed": 4.0},
        "measure": {"stops": from},
    })
}

pub(super) fn pages(data: &Value, open: bool) -> Vec<Page> {
    let spot = |at: &str| {
        vec![
            field("From actor", &format!("/{at}/from"), Text),
            field(
                "Right of it (m)",
                &format!("/{at}/right"),
                Number(-5000., 5000.),
            ),
            field("Above it (m)", &format!("/{at}/up"), Number(-5000., 5000.)),
            field(
                "Ahead of it (m)",
                &format!("/{at}/ahead"),
                Number(-5000., 5000.),
            ),
        ]
    };
    let space = Page::new(
        "Space",
        vec![
            field("Curve", "/space/curve", Choice(CURVES)),
            field("Radius (m)", "/space/radius", Number(2., 10000.)),
            field("Edge (m)", "/space/edge", Number(1., 5000.)),
            field("Sight (m)", "/space/sight", Number(1., 10000.)),
            field("Player", "/space/moves", Choice(MOVES)),
        ],
    )
    .hint("The whole scene gets this shape, up and down as much as sideways. A smaller radius curves more. The player becomes a SpaceMover. Undo puts everything back.")
    .actions(vec![OpenSpace]);
    let mut pages = vec![space];
    if !open {
        return pages;
    }
    let mut room = vec![field("Name", "/room/name", Text)];
    room.extend(spot("room"));
    room.extend([
        field("Width inside (m)", "/room/wide", Number(0.1, 1000.)),
        field("Height inside (m)", "/room/high", Number(0.1, 1000.)),
        field("Length inside (m)", "/room/long", Number(0.1, 1000.)),
        field("Wall thickness (m)", "/room/thick", Number(0.01, 50.)),
        field("Color", "/room/color", Color),
        field("Lamp (lumens)", "/room/lamp", Number(0., 10_000_000.)),
        field("Opening width (m)", "/room/way/0", Number(0.1, 1000.)),
        field("Opening height (m)", "/room/way/1", Number(0.1, 1000.)),
    ]);
    room.extend(WAYS.map(|(label, side)| field(label, &format!("/room/walls/{side}"), Toggle)));
    pages.push(
        Page::new("Room", room)
            .hint("Walls that meet in this space, as boxes you can move, color and delete. Leave From actor empty to build in the middle of the scene.")
            .actions(vec![AddRoom]),
    );
    pages.push(
        Page::new(
            "Hall",
            vec![
                field("Name", "/hall/name", Text),
                field("From actor", "/hall/from", Text),
                field("To actor", "/hall/to", Text),
                field("Width inside (m)", "/hall/wide", Number(0.1, 1000.)),
                field("Height inside (m)", "/hall/high", Number(0.1, 1000.)),
                field("Wall thickness (m)", "/hall/thick", Number(0.01, 50.)),
                field("Start later by (m)", "/hall/start", Number(-1000., 1000.)),
                field("End sooner by (m)", "/hall/end", Number(-1000., 1000.)),
                field("Color", "/hall/color", Color),
            ],
        )
        .hint("Runs along the straight way between two actors, up or down as well. Rooms can be empty actors at their middles.")
        .actions(vec![AddHall]),
    );
    let mut who = vec![field("Name", "/traveller/name", Text)];
    who.extend(spot("traveller"));
    who.extend([
        field("Moves", "/traveller/moves", Choice(MOVES)),
        field("Holds the camera", "/traveller/camera", Toggle),
        field("Speed (m/s)", "/traveller/speed", Number(0., 200.)),
    ]);
    pages.push(
        Page::new("Traveller", who)
            .hint("Somebody who flies or walks here. One of them can hold the camera; blocks steer the others.")
            .actions(vec![AddTraveller]),
    );
    pages.push(
        Page::new("Measure", vec![field("Actors, in order", "/measure/stops", Text)])
            .hint("Names with commas between them. Ends where you began for a loop. Says how long the straight ways are and how far they turn something carried along.")
            .actions(vec![MeasureSpace]),
    );
    debug_assert!(
        pages
            .iter()
            .flat_map(|p| &p.fields)
            .all(|f| data.pointer(&f.path).is_some())
    );
    pages
}

/// One page's draft as the command its button sends.
pub(super) fn command(sheet: &Sheet, page: usize, op: Operation) -> Result<Command, String> {
    let mut data = sheet.source.clone();
    for (field, draft) in sheet.pages[page].fields.iter().zip(&sheet.drafts[page]) {
        let slot =
            (data.pointer_mut(&field.path)).ok_or("Reopen the tool to refresh the options.")?;
        *slot = field.parse(draft, slot)?;
    }
    let spot =
        |at: &Value| json!({"from": at["from"], "offset": [at["right"], at["up"], at["ahead"]]});
    let (space, room, hall) = (&data["space"], &data["room"], &data["hall"]);
    Ok(match op {
        OpenSpace => (
            "open_space",
            json!({"curve": space["curve"], "radius": space["radius"], "edge": space["edge"],
                "sight": space["sight"], "walks": space["moves"] == "Walk"}),
        ),
        AddRoom => {
            let walls: Map<String, Value> = (SIDES.iter())
                .filter(|side| room["walls"][**side] == true)
                .map(|side| {
                    (
                        side.to_string(),
                        json!({"is": "opening", "size": room["way"]}),
                    )
                })
                .collect();
            (
                "add_room",
                json!({"name": room["name"], "at": spot(room),
                    "size": [room["wide"], room["high"], room["long"]], "thick": room["thick"],
                    "walls": walls, "dress": {"color": room["color"], "lamp": room["lamp"]}}),
            )
        }
        AddHall => {
            if hall["from"] == "" || hall["to"] == "" {
                return Err("Name the actors the hall runs between.".into());
            }
            (
                "add_hall",
                json!({"name": hall["name"], "from": {"from": hall["from"]},
                    "to": {"from": hall["to"]}, "inside": [hall["wide"], hall["high"]],
                    "trim": [hall["start"], hall["end"]], "thick": hall["thick"],
                    "dress": {"color": hall["color"]}}),
            )
        }
        AddTraveller => {
            let who = &data["traveller"];
            let mut mover = json!(if who["moves"] == "Walk" {
                blockloom_core::curved::free::MoverSpec::walker()
            } else {
                Default::default()
            });
            mover["camera"] = who["camera"].clone();
            mover["speed"] = who["speed"].clone();
            if who["camera"] == false {
                mover["steered"] = json!("Script");
            }
            (
                "add_traveller",
                json!({"name": who["name"], "at": spot(who), "mover": mover}),
            )
        }
        MeasureSpace => {
            let stops: Vec<&str> = (data["measure"]["stops"].as_str().unwrap_or_default())
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if stops.len() < 2 {
                return Err("Name two actors or more, with commas between them.".into());
            }
            ("measure_space", json!({"stops": stops}))
        }
        _ => return Err("Reopen this section and try again.".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(geometry: Value) -> Sheet {
        let state = json!({"selected_actor": "a", "project": {
            "world": {"mode": "ThreeD", "geometry": geometry},
            "actors": [{"id": "a", "name": "Player", "components": []}]
        }});
        Sheet::new("editor.space", &state).unwrap()
    }

    fn send(sheet: &mut Sheet, name: &str, edits: &[(&str, &str)], op: Operation) -> Value {
        let page = sheet.pages.iter().position(|p| p.name == name).unwrap();
        for (path, text) in edits {
            let at = (sheet.pages[page].fields.iter())
                .position(|f| f.path == *path)
                .unwrap_or_else(|| panic!("no {path} on {name}"));
            sheet.drafts[page][at] = text.to_string();
        }
        command(sheet, page, op).unwrap().1
    }

    #[test]
    fn a_plain_scene_can_only_be_opened_as_a_space() {
        let mut plain = sheet(json!({}));
        assert_eq!(plain.pages.len(), 1);
        let open = send(
            &mut plain,
            "Space",
            &[("/space/radius", "9"), ("/space/moves", "Walk")],
            OpenSpace,
        );
        assert_eq!(open["curve"], "Hyperbolic");
        assert_eq!(
            (&open["radius"], &open["walks"]),
            (&json!(9.0), &json!(true))
        );
    }

    #[test]
    fn rooms_halls_and_ways_go_out_as_their_commands() {
        let space = json!(Geometry {
            curve: Curve::Spherical,
            fills: blockloom_core::curved::Fills::Space,
            ..Geometry::default()
        });
        let mut open = sheet(space);
        let room = send(
            &mut open,
            "Room",
            &[("/room/up", "6"), ("/room/walls/front", "false")],
            AddRoom,
        );
        assert_eq!(
            room["at"],
            json!({"from": "Player", "offset": [0.0, 6.0, 0.0]})
        );
        let ways: Vec<&String> = room["walls"].as_object().unwrap().keys().collect();
        assert_eq!(ways, ["ceiling", "floor"]);
        let hall = send(&mut open, "Hall", &[("/hall/to", "Lantern")], AddHall);
        assert_eq!(hall["to"], json!({"from": "Lantern"}));
        let stops = [("/measure/stops", "Player, Lantern ,Player")];
        let measure = send(&mut open, "Measure", &stops, MeasureSpace);
        assert_eq!(measure["stops"], json!(["Player", "Lantern", "Player"]));
        let who = send(
            &mut open,
            "Traveller",
            &[("/traveller/camera", "false")],
            AddTraveller,
        );
        assert_eq!(who["mover"]["steered"], "Script");
        // One with nowhere to go to is told so.
        let hall = open.pages.iter().position(|p| p.name == "Hall").unwrap();
        open.drafts[hall][2].clear();
        assert!(
            command(&open, hall, AddHall)
                .unwrap_err()
                .contains("actors")
        );
    }
}
