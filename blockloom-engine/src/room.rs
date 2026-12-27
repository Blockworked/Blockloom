//! Online rooms on Loom. Loom owns admission, seats, chat and the socket. The
//! game exchanges text with the other players and checks everything it reads.
//!
//! A plugin opts in with [`export_room!`](crate::export_room), which gives its
//! web player the entry points Loom looks for. Everywhere else [`seat`] is
//! `None` and the rest does nothing.
use std::cell::RefCell;
use std::collections::VecDeque;

/// The most a host may send at once. A guest may send [`GUEST_BYTES`].
pub const HOST_BYTES: usize = 48 * 1024;
pub const GUEST_BYTES: usize = 3 * 1024;
/// The longest chat line Loom passes on.
pub const CHAT_CHARS: usize = 200;
const QUEUE: usize = 128;

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Who holds each seat. A new id in a seat is a new connection.
    Roster(Vec<Option<String>>),
    /// Text another player sent. A guest only hears from the host, seat 0.
    Data { from: usize, text: String },
    /// A filtered chat line. Your own lines come back here too.
    Chat { from: usize, text: String },
    /// Loom wants a checkpoint soon: the player is leaving.
    Save,
}

#[derive(Default)]
struct Link {
    seat: Option<usize>,
    saved: String,
    events: VecDeque<Event>,
    data: String,
    chat: VecDeque<String>,
    checkpoint: String,
}

thread_local! {
    static LINK: RefCell<Link> = RefCell::default();
}

/// This player's seat, or `None` when playing alone. Seat 0 hosts.
pub fn seat() -> Option<usize> {
    LINK.with_borrow(|l| l.seat)
}

/// The checkpoint this player last left with. Empty for a new room.
pub fn take_saved() -> String {
    LINK.with_borrow_mut(|l| std::mem::take(&mut l.saved))
}

/// Everything received since the last call, oldest first.
pub fn events() -> Vec<Event> {
    LINK.with_borrow_mut(|l| l.events.drain(..).collect())
}

/// Whether Loom has collected the last [`send`]. Build the next message then.
pub fn ready() -> bool {
    LINK.with_borrow(|l| l.data.is_empty())
}

/// Replaces the message waiting to go out: a host's reaches every guest, a
/// guest's reaches the host. Returns false if it's too long to send.
pub fn send(text: String) -> bool {
    LINK.with_borrow_mut(|l| {
        let most = if l.seat == Some(0) {
            HOST_BYTES
        } else {
            GUEST_BYTES
        };
        let fits = l.seat.is_some() && text.len() <= most;
        if fits {
            l.data = text;
        }
        fits
    })
}

/// Says something to the whole room, this player included.
pub fn say(text: &str) {
    let clean: String = (text.chars().filter(|c| !c.is_control()))
        .take(CHAT_CHARS)
        .collect();
    let clean = clean.trim();
    LINK.with_borrow_mut(|l| {
        if l.seat.is_some() && !clean.is_empty() && l.chat.len() < 4 {
            l.chat.push_back(clean.to_owned());
        }
    });
}

/// Keeps `text` for this player's next visit to the room.
pub fn checkpoint(text: String) {
    LINK.with_borrow_mut(|l| l.checkpoint = text);
}

#[doc(hidden)]
pub mod wire {
    use super::*;
    use blockloom_plugin_sdk::json;
    use blockloom_plugin_sdk::serde_json::{Value, from_str};

    pub fn open(seat: usize, saved: String) {
        LINK.set(Link {
            seat: Some(seat),
            saved,
            ..Link::default()
        });
    }

    fn event(text: &str) -> Option<Event> {
        let v: Value = from_str(text).ok()?;
        let from = || v["from"].as_u64().map(|n| n as usize);
        let said = |key: &str| v[key].as_str().map(str::to_owned);
        Some(match v["type"].as_str()? {
            "roster" => Event::Roster(
                (v["seats"].as_array()?.iter())
                    .map(|s| s.as_str().map(str::to_owned))
                    .collect(),
            ),
            "data" => Event::Data {
                from: from()?,
                text: said("data")?,
            },
            "chat" => Event::Chat {
                from: from()?,
                text: said("text")?,
            },
            "save" => Event::Save,
            _ => return None,
        })
    }

    pub fn receive(text: &str) {
        let Some(event) = event(text) else { return };
        LINK.with_borrow_mut(|l| {
            if l.seat.is_none() {
                return;
            }
            if matches!(event, Event::Roster(_)) {
                // A host's message from before someone joined would skip them.
                if l.seat == Some(0) {
                    l.data.clear();
                }
                l.events.retain(|e| !matches!(e, Event::Roster(_)));
            }
            if l.events.len() >= QUEUE {
                let old = (l.events.iter()).position(|e| matches!(e, Event::Data { .. }));
                l.events.remove(old.unwrap_or(0));
            }
            l.events.push_back(event);
        });
    }

    pub fn send() -> String {
        LINK.with_borrow_mut(|l| {
            let data = std::mem::take(&mut l.data);
            let mut out = Vec::new();
            if let Some(text) = l.chat.pop_front() {
                out.push(json!({"type": "chat", "text": text}));
            }
            if !data.is_empty() {
                out.push(json!({"type": "data", "data": data}));
            }
            if out.is_empty() {
                String::new()
            } else {
                Value::Array(out).to_string()
            }
        })
    }

    pub fn save() -> String {
        LINK.with_borrow_mut(|l| std::mem::take(&mut l.checkpoint))
    }
}

/// Lets Loom open rooms for a game built with this plugin. Call it once, beside
/// `export_module!`. The project's multiplayer setting must be on too.
#[macro_export]
macro_rules! export_room {
    () => {
        #[cfg(target_arch = "wasm32")]
        mod blockloom_room {
            use $crate::room::wire;
            use $crate::wasm_bindgen::{self, prelude::wasm_bindgen};

            #[wasm_bindgen(wasm_bindgen = $crate::wasm_bindgen)]
            pub fn room_open(seat: usize, saved: String) {
                wire::open(seat, saved);
            }
            #[wasm_bindgen(wasm_bindgen = $crate::wasm_bindgen)]
            pub fn room_receive(text: &str) {
                wire::receive(text);
            }
            #[wasm_bindgen(wasm_bindgen = $crate::wasm_bindgen)]
            pub fn room_send() -> String {
                wire::send()
            }
            #[wasm_bindgen(wasm_bindgen = $crate::wasm_bindgen)]
            pub fn room_save() -> String {
                wire::save()
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_room_carries_text_chat_and_saves_both_ways() {
        assert!(!send("alone".into()));
        wire::receive(r#"{"type":"save"}"#);
        assert_eq!((seat(), events()), (None, vec![]));

        wire::open(1, "bag".into());
        assert_eq!((seat(), take_saved()), (Some(1), "bag".into()));
        assert!(take_saved().is_empty() && ready() && wire::send().is_empty());
        for bad in ["", "[]", r#"{"type":"data","data":4,"from":0}"#] {
            wire::receive(bad);
        }
        wire::receive(r#"{"type":"data","data":"hi","from":0}"#);
        wire::receive(r#"{"type":"chat","text":"hello","from":2}"#);
        let text = |s: &str| s.to_owned();
        assert_eq!(
            events(),
            [
                Event::Data {
                    from: 0,
                    text: text("hi")
                },
                Event::Chat {
                    from: 2,
                    text: text("hello")
                },
            ]
        );
        assert!(!send("x".repeat(GUEST_BYTES + 1)));
        assert!(send("move".into()) && !ready());
        say(" on\u{7}e ");
        say("\n");
        assert_eq!(
            wire::send(),
            r#"[{"text":"one","type":"chat"},{"data":"move","type":"data"}]"#
        );
        assert!(ready() && wire::send().is_empty());
        checkpoint("kept".into());
        assert_eq!((wire::save(), wire::save()), (text("kept"), text("")));
    }

    #[test]
    fn a_busy_room_drops_old_data_before_the_roster() {
        wire::open(0, String::new());
        assert!(send("stale".into()));
        wire::receive(r#"{"type":"roster","seats":["a",null]}"#);
        wire::receive(r#"{"type":"roster","seats":["a","b"]}"#);
        assert!(ready());
        for i in 0..QUEUE + 9 {
            wire::receive(&format!(r#"{{"type":"data","data":"{i}","from":1}}"#));
        }
        let all = events();
        assert_eq!(all.len(), QUEUE);
        assert_eq!(
            all[0],
            Event::Roster(vec![Some("a".into()), Some("b".into())])
        );
        assert!(matches!(&all[QUEUE - 1], Event::Data { text, .. } if *text == "136"));
    }
}
