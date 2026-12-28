//! Lay out every slice in order. Internal conflicts remain visible.
use super::{BTreeMap, Cell, outline::Mark};
use blockloom_plugin_sdk::serde_json::{Value, json};
use std::fmt::Write;

pub(super) fn draw(
    low: Cell,
    size: Cell,
    marks: &BTreeMap<Cell, Mark>,
    blocked: bool,
) -> (Value, String) {
    let [u, v, d] = [[0, 1, 2], [2, 1, 0], [0, 2, 1]]
        .into_iter()
        .min_by_key(|axes| size[axes[2]])
        .unwrap();
    let [w, h, n] = [u, v, d].map(|a| size[a] as usize);
    let (width, height, cols) = (1..=n)
        .map(|cols| ((w + 1) * cols - 1, (h + 1) * n.div_ceil(cols) - 1, cols))
        .min_by_key(|&(x, y, _)| (x.max(y), y > x, x * y))
        .unwrap();
    let side = (1024 / width.max(height)).min(16);
    let (px, py) = (width * side, height * side);
    let mut pixels = vec!["191F29"; px * py];
    for k in 0..n {
        let (left, top) = ((k % cols) * (w + 1), (k / cols) * (h + 1));
        for x in 0..w {
            for y in 0..h {
                let mut cell = low;
                cell[u] += x as i32;
                cell[v] += if v == 1 { h - 1 - y } else { y } as i32;
                cell[d] += k as i32;
                let mark = marks.get(&cell);
                let color = match mark {
                    Some(m) if m.destructive && blocked => "EB6965",
                    Some(m) if m.destructive => "F1AF4B",
                    Some(m) if m.clear => "8CBBEF",
                    Some(_) => "78DBB4",
                    None => "343F4E",
                };
                for j in 0..side {
                    for i in 0..side {
                        let edge = i == 0 || j == 0;
                        let ink = mark.is_some_and(|m| {
                            let minus = m.clear
                                && j.abs_diff(side / 2) <= side / 16
                                && i >= side / 4
                                && i < side - side / 4;
                            let margin = if side < 6 { 1 } else { 2 };
                            let band = i >= margin
                                && j >= margin
                                && i + margin <= side
                                && j + margin <= side;
                            let slash = (i + j).abs_diff(side) <= side / 16;
                            minus
                                || (m.destructive
                                    && band
                                    && (slash || (blocked && i.abs_diff(j) <= side / 16)))
                        });
                        let index = ((top + y) * side + j) * px + (left + x) * side + i;
                        if !edge {
                            pixels[index] = if ink { "101823" } else { color };
                        }
                    }
                }
            }
        }
    }
    let axis = ["X", "Y", "Z"];
    let mut view = format!("{} by {}, {} {}", axis[u], axis[v], axis[d], low[d]);
    if n > 1 {
        write!(
            view,
            " through {} in reading order",
            low[d] + (n as i32 - 1)
        )
        .unwrap();
    }
    view.push('.');
    let picture = json!({"width":px,"height":py,"rgb":pixels.concat(),"sampling":"nearest"});
    (picture, view)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_column_preserves_its_aspect_and_the_smallest_conflict_marks() {
        let marks = BTreeMap::from([(
            [0, 0, 0],
            Mark {
                clear: false,
                destructive: true,
            },
        )]);
        let (conflict, _) = draw([0; 3], [1, 256, 1], &marks, true);
        let (replace, _) = draw([0; 3], [1, 256, 1], &marks, false);
        assert_eq!(conflict["width"], 4);
        assert_eq!(conflict["height"], 1024);
        let ink = |p: &Value| p["rgb"].as_str().unwrap().matches("101823").count();
        assert_eq!((ink(&conflict), ink(&replace)), (5, 3));
    }
}
