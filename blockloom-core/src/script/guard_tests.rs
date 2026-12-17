#[cfg(test)]
mod guard_tests {
    use super::*;

    extern "C" fn number(_: *mut c_void, _: u32, _: Str, _: Str, _: f64, _: *mut f64) -> u32 {
        MISSING
    }

    extern "C" fn text(
        _: *mut c_void,
        _: u32,
        _: Str,
        _: Str,
        _: *mut u8,
        _: usize,
        _: *mut usize,
    ) -> u32 {
        MISSING
    }

    extern "C" fn act(
        ctx: *mut c_void,
        what: u32,
        a: Str,
        _: Str,
        _: Str,
        _: *const f64,
        _: usize,
    ) {
        assert_eq!(what, ACT_LOG);
        unsafe { &mut *ctx.cast::<Vec<String>>() }.push(unsafe { a.as_str() }.to_string());
    }

    static API: HostApi = HostApi {
        abi: ABI_VERSION,
        read_number: number,
        read_text: text,
        act,
    };

    fn start(_: &Actor) {
        panic!("start failed");
    }
    fn tick(_: &Actor, _: f32) {
        panic!("tick failed: {}", 42);
    }
    fn event(_: &Actor, _: &Event) {
        std::panic::panic_any(42u32);
    }
    crate::export!(start = start, tick = tick, event = event);

    #[test]
    fn exported_callbacks_report_the_panic_site_and_keep_running() {
        let mut logs = Vec::<String>::new();
        let ctx = (&raw mut logs).cast();
        blockloom_script_start(ctx, &API);
        blockloom_script_tick(ctx, &API, 0.1);
        blockloom_script_event(ctx, &API, EVENT_CLICKED, 0.0, 0.0, 0.0, 0.0);
        blockloom_script_tick(ctx, &API, 0.1);
        assert_eq!(logs.len(), 4);
        for (log, callback, message) in [
            (&logs[0], "start", "start failed"),
            (&logs[1], "tick", "tick failed: 42"),
            (&logs[2], "event", "non-string panic payload"),
            (&logs[3], "tick", "tick failed: 42"),
        ] {
            assert!(
                log.starts_with(&format!("the script panicked in {callback} at ")),
                "{log}"
            );
            let function = format!("fn {callback}(");
            let line = include_str!("guard_tests.rs")
                .lines()
                .position(|line| line.trim_start().starts_with(&function))
                .unwrap()
                + 2;
            assert!(log.contains(&format!("guard_tests.rs:{line}:")), "{log}");
            assert!(log.ends_with(message), "{log}");
        }
    }

    #[test]
    fn nested_guards_and_threads_keep_their_own_panic_details() {
        let threads: Vec<_> = (0..4)
            .map(|id| {
                std::thread::spawn(move || {
                    let mut logs = Vec::<String>::new();
                    let actor = unsafe { Actor::from_raw((&raw mut logs).cast(), &API) };
                    guard(&actor, "outer", || {
                        guard(&actor, "inner", || panic!("inner {id}"));
                        panic!("outer {id}");
                    });
                    guard(&actor, "success", || {});
                    guard(&actor, "later", || panic!("later {id}"));
                    assert_eq!(logs.len(), 3);
                    assert!(logs[0].ends_with(&format!("inner {id}")));
                    assert!(logs[1].ends_with(&format!("outer {id}")));
                    assert!(logs[2].ends_with(&format!("later {id}")));
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
    }
}

/// The typed widget and screen handles lower to the calls the host reads.
/// `BOUND` is what one `bind` sends; a core test parses the same text as the
/// host's bindings, so the two can't drift.
#[cfg(test)]
mod handle_tests {
    use super::*;

    pub const BOUND: &str = r#"[{"property":"Text","source":{"Variable":{"actor":"","name":"score \"best\""}},"converter":{"prefix":"Score: ","suffix":"","decimals":0,"invert":false},"two_way":false},{"property":"Value","source":{"Component":{"actor":"music","component":"Audio","field":"volume"}},"converter":{"prefix":"","suffix":"","scale":100.0,"invert":false},"two_way":true},{"property":"Visible","source":{"Variable":{"actor":"me","name":"dead"}},"converter":{"prefix":"","suffix":"","invert":true},"two_way":false}]"#;

    type Call = (u32, String, String, String, Vec<f64>);

    struct Host {
        calls: Vec<Call>,
        reads: Vec<(u32, String, String)>,
    }

    extern "C" fn number(
        ctx: *mut c_void,
        what: u32,
        a: Str,
        b: Str,
        _: f64,
        out: *mut f64,
    ) -> u32 {
        let host = unsafe { &mut *ctx.cast::<Host>() };
        let (a, b) = unsafe { (a.as_str().to_string(), b.as_str().to_string()) };
        let open = what == READ_VERB && a == "screen_open" && b == r#"["pause"]"#;
        host.reads.push((what, a, b));
        unsafe { *out = if open { 1.0 } else { 0.0 } };
        OK
    }

    extern "C" fn text(
        _: *mut c_void,
        _: u32,
        _: Str,
        _: Str,
        _: *mut u8,
        _: usize,
        _: *mut usize,
    ) -> u32 {
        MISSING
    }

    extern "C" fn act(
        ctx: *mut c_void,
        what: u32,
        a: Str,
        b: Str,
        c: Str,
        numbers: *const f64,
        count: usize,
    ) {
        let host = unsafe { &mut *ctx.cast::<Host>() };
        let numbers = unsafe { std::slice::from_raw_parts(numbers, count) }.to_vec();
        let (a, b, c) = unsafe { (a.as_str(), b.as_str(), c.as_str()) };
        host.calls
            .push((what, a.to_string(), b.to_string(), c.to_string(), numbers));
    }

    static API: HostApi = HostApi {
        abi: ABI_VERSION,
        read_number: number,
        read_text: text,
        act,
    };

    #[test]
    fn widgets_and_screens_lower_to_typed_calls() {
        let mut host = Host {
            calls: Vec::new(),
            reads: Vec::new(),
        };
        let me = unsafe { Actor::from_raw((&raw mut host).cast(), &API) };
        let score = me.widget("score");
        score.set(UiProp::Width, 120.0);
        score.say("hi");
        score.bind(&[
            Binding::variable(UiProp::Text, "score \"best\"")
                .prefix("Score: ")
                .decimals(0),
            Binding::field(UiProp::Value, "music", "Audio", "volume")
                .scale(100.0)
                .two_way(),
            Binding::variable(UiProp::Visible, "dead").of("me").invert(),
        ]);
        me.widget("level").items(&["One", "Two \\ \"3\"", "line\nbreak"]);
        me.widget("level").select(1);
        me.widget("log").scroll_to(40.0);
        let pause = me.screen("pause");
        pause.open();
        pause.close();
        pause.toggle();
        assert_eq!(pause.is_open(), Some(true));
        me.screen("hud").toggle();

        let calls: Vec<(u32, &str, &str, &str, f64)> = host
            .calls
            .iter()
            .map(|(what, a, b, c, n)| (*what, a.as_str(), b.as_str(), c.as_str(), n[0]))
            .collect();
        assert_eq!(
            calls,
            [
                (ACT_UI_SET, "score", "Width", "", 120.0),
                (ACT_UI_SET_TEXT, "score", "Text", "hi", 0.0),
                (ACT_UI_SET_TEXT, "score", "Bind", BOUND, 0.0),
                (
                    ACT_UI_SET_TEXT,
                    "level",
                    "Items",
                    r#"["One","Two \\ \"3\"","line\nbreak"]"#,
                    0.0
                ),
                (ACT_UI_SET, "level", "SelectedIndex", "", 1.0),
                (ACT_UI_SET, "log", "Scroll", "", 40.0),
                (ACT_UI_SCREEN, "pause", "", "", 1.0),
                (ACT_UI_SCREEN, "pause", "", "", 0.0),
                // Open already, so the toggle closes it.
                (ACT_UI_SCREEN, "pause", "", "", 0.0),
                (ACT_UI_SCREEN, "hud", "", "", 1.0),
            ]
        );
        assert!(
            host.reads
                .iter()
                .all(|(what, verb, _)| *what == READ_VERB && verb == "screen_open")
        );
    }
}
