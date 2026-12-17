//! Study 091's binding gate: 1,000 bound labels, 10 writes a tick. Polling is
//! the player's loop today (read, convert, compare every binding every tick);
//! the core only converts what was written.

use blockloom_core::ui::{UiConverter, UiSource};
use blockloom_core::value::Evaluated;
use blockloom_core::vm::Variables;
use blockloom_ui::{Bindings, Bound};
use std::time::Instant;

const LABELS: usize = 1000;
const WRITES: usize = 10;
const TICKS: usize = 2000;

fn source(i: usize) -> UiSource {
    UiSource::Variable {
        actor: String::new(),
        name: format!("v{i}"),
    }
}

fn converter(i: usize) -> UiConverter {
    UiConverter {
        prefix: if i.is_multiple_of(2) {
            "Score: ".into()
        } else {
            String::new()
        },
        decimals: i.is_multiple_of(3).then_some(1),
        ..Default::default()
    }
}

fn setup() -> (Variables, Vec<String>) {
    let variables = Variables::default();
    for i in 0..LABELS {
        variables.write("", &format!("v{i}"), Evaluated::Number(i as f64));
    }
    (variables, vec![String::new(); LABELS])
}

fn write(variables: &Variables, tick: usize, mut mark: impl FnMut(&UiSource)) {
    for w in 0..WRITES {
        let i = (tick * 97 + w * 101) % LABELS;
        variables.write("", &format!("v{i}"), Evaluated::Number((tick + w) as f64));
        mark(&source(i));
    }
}

fn read(variables: &Variables, source: &UiSource) -> Evaluated {
    match source {
        UiSource::Variable { actor, name } => variables.read(actor, name),
        UiSource::Component { .. } => Evaluated::Number(0.),
    }
}

/// Returns (polled ns/tick, dirty ns/tick) for the binding pass alone.
fn run() -> (f64, f64) {
    let converters: Vec<_> = (0..LABELS).map(converter).collect();
    let sources: Vec<_> = (0..LABELS).map(source).collect();

    let (variables, mut shown) = setup();
    let mut polled = 0u128;
    for tick in 0..TICKS {
        write(&variables, tick, |_| {});
        let start = Instant::now();
        let mut writes = Vec::new();
        for i in 0..LABELS {
            let text = converters[i].read(read(&variables, &sources[i])).as_text();
            if shown[i] != text {
                writes.push((i, text));
            }
        }
        for (i, text) in writes {
            shown[i] = text;
        }
        polled += start.elapsed().as_nanos();
    }
    let polled_shown = shown;

    let (variables, mut shown) = setup();
    let mut bindings = Bindings::default();
    for i in 0..LABELS {
        bindings.bind(
            source(i),
            Bound {
                widget: i,
                converter: converter(i),
            },
        );
    }
    let mut dirty = 0u128;
    for tick in 0..TICKS {
        let mut marks = Vec::new();
        write(&variables, tick, |s| marks.push(s.clone()));
        let start = Instant::now();
        for s in &marks {
            bindings.mark(s);
        }
        let mut writes = Vec::new();
        bindings.flush(
            |s| Some(read(&variables, s)),
            |&i, value| {
                let text = value.as_text();
                if shown[i] != text {
                    writes.push((i, text));
                }
            },
        );
        for (i, text) in writes {
            shown[i] = text;
        }
        dirty += start.elapsed().as_nanos();
    }
    assert_eq!(polled_shown, shown, "both ways must end on the same text");
    (polled as f64 / TICKS as f64, dirty as f64 / TICKS as f64)
}

#[test]
fn dirty_bindings_end_where_polling_does() {
    run();
}

#[test]
#[ignore = "timing; run with --release -- --ignored"]
fn dirty_bindings_are_ten_times_cheaper() {
    let (polled, dirty) = run();
    println!(
        "bindings: polled {:.1} us/tick, dirty {:.1} us/tick, {:.0}x",
        polled / 1000.,
        dirty / 1000.,
        polled / dirty
    );
    assert!(polled / dirty >= 10.);
}
