// setup.py puts the board module and the authored plane above this actor script.
use blockloom::*;
use board::*;

const JOURNAL: &str = "Crossing";

fn record(me: &Actor, board: &Board) {
    me.set_data_text("game", &board.log);
    me.set_variable_text(JOURNAL, &board.log);
    me.save_variable(JOURNAL);
}

fn announce(me: &Actor, text: &str) {
    me.actor("Guide").say(text);
}

fn select(me: &Actor, board: &Board, cell: Cell, refresh: bool) {
    let (q, r) = cell;
    me.set_data("q", f64::from(q));
    me.set_data("r", f64::from(r));
    let options = board.routes(BUDGET);
    let pick = options.get(&cell).filter(|path| !refresh && path.price > 0);
    me.set_data_text("offer", &pick.map(Route::receipt).unwrap_or_default());
    let [x, z] = PLANE.center(cell);
    me.actor("Target").go_to(x as f32, 0.23, z as f32);
    if refresh {
        let [x, z] = PLANE.center(board.pawn);
        me.go_to(x as f32, 0.46, z as f32);
        me.actor("Barrier").set_visible(!board.open);
    }
    for (a, b) in cells().filter(|&at| at != HOLE) {
        let at = (a, b);
        let mark = me.actor(&format!("Mark {a} {b}"));
        if refresh {
            let price = board.costs.get(&at).copied().unwrap_or(0);
            me.actor(&format!("Stone {a} {b}")).set_visible(price != 0);
            mark.set_visible(price != 0);
            mark.set_scale(0.55 + f32::from(price) * 0.45);
        }
        let color = if pick.is_some_and(|path| path.cells.contains(&at)) {
            "#F85D21"
        } else if at == GOAL {
            "#FFFFE2"
        } else {
            match options.get(&at).map(|path| path.price) {
                Some(0 | 1) => "#06CF99",
                Some(_) => "#2175CA",
                None => "#344054",
            }
        };
        mark.set_color(color);
    }
    let detail = if board.pawn == GOAL && board.pawn == cell {
        "Crossing complete".into()
    } else if cell == board.pawn {
        "Choose a tile".into()
    } else if let Some(path) = pick {
        format!("Cost {}/3", path.price)
    } else {
        "Out of range".into()
    };
    announce(me, &format!("{detail}\nSpent {}   H for help", board.spent));
}

fn start(me: &Actor) {
    let saved = me.variable_text(JOURNAL);
    let game = if saved == "0" || saved.is_empty() {
        Ok(Board::new_game())
    } else {
        Board::load(&saved)
    };
    match game {
        Err(why) => {
            me.set_data("invalid", 1.);
            announce(me, why);
        }
        Ok(board) => {
            me.set_data("invalid", 0.);
            me.set_data_text("game", &board.log);
            select(me, &board, board.pawn, true);
        }
    }
}

// One event per action, even if a frame spans several simulation ticks.
fn event(me: &Actor, event: &Event) {
    let Event::Action(action) = event else {
        return;
    };
    if me.data("invalid") != 0. {
        return;
    }
    if action.eq_ignore_ascii_case("Help") {
        let open = me.data("help") == 0.;
        me.set_data("help", if open { 1. } else { 0. });
        if open {
            announce(
                me,
                "Click, then Space. P paints, T cuts, U restores, G moves the gate. H closes.",
            );
        } else if let Ok(board) = Board::load(&me.data_text("game")) {
            let cell = (me.data("q") as i16, me.data("r") as i16);
            select(me, &board, cell, true);
            announce(me, "Select a tile. Space confirms.");
        }
        me.set_data("capture", 1.);
        return;
    }
    if me.data("help") != 0. || me.data("capture") != 0. {
        return;
    }
    let step = [
        "East",
        "South east",
        "South west",
        "West",
        "North west",
        "North east",
    ]
    .iter()
    .position(|name| action.eq_ignore_ascii_case(name));
    let edit = ["Paint", "Cut", "Restore", "Barrier"]
        .iter()
        .position(|name| action.eq_ignore_ascii_case(name));
    let enter = action.eq_ignore_ascii_case("Confirm");
    if step.is_none() && edit.is_none() && !enter {
        return;
    }
    let Ok(mut board) = Board::load(&me.data_text("game")) else {
        return;
    };
    let cell = (me.data("q") as i16, me.data("r") as i16);
    if let Some(i) = edit {
        let rev = board.revision;
        let (q, r) = cell;
        let paint = board.costs.get(&cell).copied().unwrap_or(0) % 3 + 1;
        let action = match i {
            0 => format!("{rev} paint {q} {r} {paint}"),
            1 => format!("{rev} paint {q} {r} 0"),
            2 => {
                let Some((u, v)) = cells().find(|at| *at != HOLE && !board.costs.contains_key(at))
                else {
                    announce(me, "No tiles to restore.");
                    return;
                };
                format!("{rev} paint {u} {v} 1")
            }
            _ => format!("{rev} bridge"),
        };
        if let Err(why) = board.apply(&action) {
            announce(me, why);
            return;
        }
        record(me, &board);
        // Keep the exact old offer for stale confirmation, never retarget it.
        let old = me.data_text("offer");
        select(me, &board, cell, true);
        me.set_data_text("offer", &old);
        announce(me, "Board changed. Select a tile again.");
    } else if enter {
        let offer = me.data_text("offer");
        if offer.is_empty() {
            announce(me, "Choose a reachable tile first.");
        } else if let Err(why) = board.apply(&offer) {
            announce(me, why);
        } else {
            record(me, &board);
            select(me, &board, board.pawn, true);
        }
    } else if let Some(i) = step {
        let delta = STEPS[i];
        let next = (cell.0 + delta.0, cell.1 + delta.1);
        if board.costs.contains_key(&next) {
            select(me, &board, next, false);
        } else {
            select(me, &board, board.pawn, false);
            announce(me, "No tile there. Pick another direction.");
        }
    }
}

fn tick(me: &Actor, _dt: f32) {
    if me.data("invalid") != 0. {
        return;
    }
    let touches = me.touch_count();
    let held = me.mouse_button_down("left") || touches == 1;
    if !held && me.data("held") != 0. {
        me.set_data("held", 0.);
    }
    if me.data("help") != 0. || touches > 1 {
        me.set_data("capture", 1.);
        return;
    }
    if me.data("capture") != 0. {
        if !held {
            me.set_data("capture", 0.);
        }
        return;
    }
    if !held {
        return;
    }
    let (x, z) = if touches == 1 {
        me.touch(1)
    } else {
        me.mouse()
    };
    let first = me.data("held") == 0.;
    // The camera is fixed. A resting pointer needs no additional replay.
    if !first && me.data("x") == f64::from(x) && me.data("z") == f64::from(z) {
        return;
    }
    me.set_data("held", 1.);
    me.set_data("x", x.into());
    me.set_data("z", z.into());
    let Ok(board) = Board::load(&me.data_text("game")) else {
        return;
    };
    let cell = (me.data("q") as i16, me.data("r") as i16);
    let (a, b, c) = me.camera_position();
    match board.pick(
        PLANE,
        [x.into(), z.into()],
        [a.into(), b.into(), c.into()],
        false,
    ) {
        Some(at) if at != cell || first => select(me, &board, at, false),
        None if first || cell != board.pawn => {
            select(me, &board, board.pawn, false);
            announce(me, "No tile in view. Choose an open tile.");
        }
        _ => {}
    }
}

blockloom::export!(start = start, tick = tick, event = event);
