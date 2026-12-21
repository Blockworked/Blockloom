//! Each lane ends at the next ancestor it is waiting for.
use super::*;

const COLORS: [&str; 5] = [
    "accentHover",
    "warning",
    "running",
    "partBlockOutline",
    "danger",
];
const SPACING: f32 = 12.;
const MAX_LANES: usize = 8;

#[derive(Clone, Default)]
pub(super) struct Row {
    lane: usize,
    color: usize,
    incoming: bool,
    through: Vec<(usize, usize, usize)>,
    parents: Vec<(usize, usize)>,
}

pub(super) fn layout(commits: &[Commit]) -> (Vec<Row>, f32) {
    let mut lanes: Vec<(&str, usize)> = Vec::new();
    let mut next = 0;
    let mut allocate = || {
        let color = next % COLORS.len();
        next += 1;
        color
    };
    let mut width = 1;
    let mut rows = Vec::new();
    for commit in commits {
        let lane = lanes
            .iter()
            .position(|l| l.0 == commit.id)
            .unwrap_or(lanes.len());
        let incoming = lane < lanes.len();
        let mut after = lanes;
        let color = if incoming {
            after.remove(lane).1
        } else {
            allocate()
        };
        let mut row = Row {
            lane,
            color,
            incoming,
            ..Default::default()
        };
        let mut insert = lane;
        for (i, parent) in commit.parents.iter().enumerate() {
            if !after.iter().any(|l| l.0 == parent) {
                after.insert(insert, (parent, if i == 0 { color } else { allocate() }));
                insert += 1;
            }
        }
        // Existing lanes stay in order. Only the consumed lane and inserted parents shift them.
        for (to, &(id, tone)) in after.iter().enumerate() {
            if commit.parents.iter().any(|p| p == id) {
                row.parents
                    .push((to, if commit.parents[0] == id { color } else { tone }));
            }
            if to < lane {
                if to < MAX_LANES {
                    row.through.push((to, to, tone));
                }
            } else if to >= insert {
                let from = to - insert + lane + usize::from(incoming);
                if from < MAX_LANES || to < MAX_LANES {
                    row.through.push((from, to, tone));
                }
            }
        }
        width = width.max(lane + 1).max(after.len());
        rows.push(row);
        lanes = after;
    }
    (rows, 12. + SPACING * width.min(MAX_LANES) as f32)
}

impl Row {
    pub(super) fn draw(&self, kit: &Kit, width: f32, merge: bool) -> Div {
        let colors = COLORS.map(|token| kit.c(token));
        let row = self.clone();
        let x = |lane: usize| 11. + lane.min(MAX_LANES - 1) as f32 * SPACING;
        let lines = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let mut edge = |from, start, to, end, color: usize| {
                    let point_at =
                        |lane, y| bounds.origin + point(px(x(lane)), bounds.size.height * y);
                    let mut path = PathBuilder::stroke(px(1.5));
                    path.move_to(point_at(from, start));
                    let mid = (start + end) * 0.5;
                    path.cubic_bezier_to(point_at(to, end), point_at(from, mid), point_at(to, mid));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, colors[color]);
                    }
                };
                for (from, to, color) in row.through {
                    edge(from, 0., to, 1., color);
                }
                if row.incoming {
                    edge(row.lane, 0., row.lane, 0.5, row.color);
                }
                for (to, color) in row.parents {
                    edge(row.lane, 0.5, to, 1., color);
                }
            },
        );
        let radius = if merge { 5. } else { 3.5 };
        div()
            .relative()
            .overflow_hidden()
            .w(px(width))
            .h_full()
            .flex_none()
            .child(lines.size_full())
            .child(
                div()
                    .absolute()
                    .left(px(x(self.lane) - radius))
                    .top(px(11. - radius))
                    .size(px(radius * 2.))
                    .rounded_full()
                    .bg(colors[self.color])
                    .when(merge, |s| {
                        s.border_2()
                            .border_color(colors[self.color])
                            .bg(kit.c("panel"))
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Commit, layout};
    fn commit(id: &str, parents: &[&str]) -> Commit {
        Commit {
            id: id.into(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            author: String::new(),
            subject: String::new(),
            date: String::new(),
        }
    }
    #[test]
    fn split_and_join_share_the_common_ancestor() {
        let (rows, _) = layout(&[
            commit("merge", &["a", "b"]),
            commit("b", &["root"]),
            commit("a", &["root"]),
            commit("root", &[]),
        ]);
        assert_eq!(rows[0].parents, [(0, 0), (1, 1)]);
        assert_eq!(rows[1].lane, 1);
        assert_eq!(rows[1].through, [(0, 0, 0)]);
        assert_eq!(rows[2].through, [(1, 0, 1)]);
        assert_eq!(rows[2].parents, [(0, 0)]);
        assert!(rows[3].incoming && rows[3].parents.is_empty() && rows[3].through.is_empty());
    }
}
