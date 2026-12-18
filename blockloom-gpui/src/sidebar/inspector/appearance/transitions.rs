//! Match the Qt state editor's compact transition syntax.
use blockloom_core::animation::{Compare, Transition, TransitionWhen};

const SIGNS: [(&str, Compare); 7] = [
    ("<=", Compare::LessOrEqual),
    (">=", Compare::GreaterOrEqual),
    ("!=", Compare::NotEqual),
    ("==", Compare::Equal),
    ("<", Compare::Less),
    (">", Compare::Greater),
    ("=", Compare::Equal),
];

pub(super) fn format(items: &[Transition]) -> String {
    items
        .iter()
        .map(|t| {
            let condition = match &t.when {
                TransitionWhen::Ended => "on end".into(),
                TransitionWhen::Marker { name } => format!("on marker {name}"),
                TransitionWhen::Trigger { name } => format!("on trigger {name}"),
                TransitionWhen::Variable {
                    name,
                    compare,
                    value,
                } => {
                    let sign = SIGNS.iter().find(|(_, c)| c == compare).unwrap().0;
                    format!("if {name} {sign} {value}")
                }
            };
            let blend = if t.blend >= 0. {
                format!(" blend {}", t.blend)
            } else {
                String::new()
            };
            format!("{} {condition}{blend}", t.to)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn parse_one(line: &str) -> Option<Transition> {
    let lower = line.to_ascii_lowercase();
    let (line, blend) = match lower.rfind(" blend ") {
        Some(i) => {
            let n = line[i + 7..].trim().parse::<f32>().ok()?;
            if !n.is_finite() || n < 0. {
                return None;
            }
            (line[..i].trim_end(), n)
        }
        None => (line, -1.),
    };
    let lower = &lower[..line.len()];
    let (to, when) = if let Some(i) = lower.rfind(" if ") {
        let mut test = line[i + 4..].trim();
        let name = test[..test.find(['<', '>', '=', '!'])?].trim().to_owned();
        test = test[name.len()..].trim_start();
        let &(symbol, compare) = SIGNS.iter().find(|(symbol, _)| test.starts_with(symbol))?;
        let value = test[symbol.len()..].trim().to_owned();
        if name.is_empty() || value.is_empty() {
            return None;
        }
        (
            &line[..i],
            TransitionWhen::Variable {
                name,
                compare,
                value,
            },
        )
    } else if lower.ends_with(" on end") {
        (&line[..line.len() - 7], TransitionWhen::Ended)
    } else {
        let i = lower.rfind(" on ")?;
        let (kind, name) = line[i + 4..].trim().split_once(' ')?;
        let name = name.trim().to_owned();
        if name.is_empty() {
            return None;
        }
        let when = match kind.to_ascii_lowercase().as_str() {
            "marker" => TransitionWhen::Marker { name },
            "trigger" => TransitionWhen::Trigger { name },
            _ => return None,
        };
        (&line[..i], when)
    };
    Some(Transition {
        to: to.trim().into(),
        when,
        blend,
    })
}

pub(super) fn parse(text: &str) -> Result<Vec<Transition>, String> {
    text.split([';', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            parse_one(s)
                .ok_or_else(|| "Invalid transition: use idle on end or run if speed > 2".into())
        })
        .collect()
}

#[test]
fn conditions_round_trip_without_losing_priority_or_blend() {
    let list = parse(
        "Run if speed>2 blend 0.5; attacks on trigger smash; Turn on marker Spin; Idle on end",
    )
    .unwrap();
    assert_eq!(list.len(), 4);
    assert_eq!(parse(&format(&list)).unwrap(), list);
    assert!(parse("Idle on end; missing condition").is_err());
}
