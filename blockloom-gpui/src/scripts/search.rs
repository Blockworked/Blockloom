//! Literal searches and replacements stay in the open script draft.
use super::*;
use blockstitch_gpui::controls::EditAction;
use std::ops::Range;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Find,
    Line,
}

pub(super) struct Search {
    pub mode: Option<Mode>,
    message: Option<String>,
    pub seed: Option<Range<usize>>,
    query: Entity<StitchControl>,
    replacement: Entity<StitchControl>,
    line: Entity<StitchControl>,
}

impl Search {
    fn term(&self, cx: &App) -> String {
        self.query.read(cx).text().unwrap_or_default()
    }

    pub fn new(kit: &Rc<Kit>, window: &mut Window, cx: &mut Context<Scripts>) -> Self {
        let mut input = |label: &'static str| {
            cx.new(|cx| {
                let mut field = StitchControl::new(
                    Control::Field(Field {
                        enabled: true,
                        placeholder_text: label.into(),
                        ..Default::default()
                    }),
                    kit.clone(),
                    window,
                    cx,
                );
                field.size = Some((148., 28.));
                field.set_accessible_name(Some(label.into()), cx);
                field
            })
        };
        let search = Self {
            mode: None,
            message: None,
            seed: None,
            query: input("Find in script"),
            replacement: input("Replace with"),
            line: input("Line or line:column"),
        };
        cx.subscribe_in(&search.query, window, |this, _, event, window, cx| {
            if matches!(event, ControlEvent::Edited(_)) && this.search.mode == Some(Mode::Find) {
                this.search.message = None;
                this.find(Direction::Here, window, cx);
                cx.notify();
            }
        })
        .detach();
        search
    }
}

#[derive(Clone, Copy)]
enum Direction {
    Here,
    Next,
    Previous,
}

// Search UTF-8 once while counting offsets for StitchControl's UTF-16 selection.
fn locate(
    text: &str,
    query: &str,
    selection: Range<usize>,
    direction: Direction,
) -> Option<Range<usize>> {
    if query.is_empty() {
        return None;
    }
    let len = query.encode_utf16().count();
    let mut first = None;
    let mut previous = None;
    let mut last = None;
    let (mut byte, mut end) = (0, 0);
    for (i, _) in text.match_indices(query) {
        let start = end + text[byte..i].encode_utf16().count();
        byte = i + query.len();
        end = start + len;
        let found = start..end;
        match direction {
            Direction::Previous => {
                if end <= selection.start {
                    previous = Some(found.clone());
                }
                last = Some(found);
            }
            _ => {
                let at = if matches!(direction, Direction::Here) {
                    selection.start
                } else {
                    selection.end
                };
                if start >= at {
                    return Some(found);
                }
                first.get_or_insert(found);
            }
        }
    }
    previous.or(last).or(first)
}

fn destination(text: &str, input: &str) -> Option<(usize, usize)> {
    let (line, column) = input.trim().split_once(':').unwrap_or((input, "1"));
    let line: usize = line.trim().parse().ok()?;
    let column: usize = column.trim().parse().ok()?;
    text.split('\n').nth(line.checked_sub(1)?)?;
    (column > 0).then_some((line, column))
}

fn replacement_edit(
    text: &str,
    query: &str,
    replacement: String,
    selection: Range<usize>,
    all: bool,
) -> Result<Option<(Range<usize>, String)>, &'static str> {
    if query.is_empty() || query == replacement {
        return Ok(None);
    }
    let count = if all {
        text.matches(query).count()
    } else {
        usize::from(
            locate(text, query, selection.clone(), Direction::Here) == Some(selection.clone()),
        )
    };
    if count == 0 {
        return Ok(None);
    }
    let remaining = text.len() - count * query.len();
    if remaining.saturating_add(count.saturating_mul(replacement.len())) > model::MAX_BYTES {
        return Err("Replacement exceeds the script size limit. Use a shorter replacement.");
    }
    Ok(Some(if all {
        (
            0..text.encode_utf16().count(),
            text.replace(query, &replacement),
        )
    } else {
        (selection, replacement)
    }))
}

impl Scripts {
    fn source_range(&self, window: &mut Window, cx: &mut Context<Self>) -> Range<usize> {
        self.source.update(cx, |field, cx| {
            field
                .selected_text_range(false, window, cx)
                .map(|s| s.range)
                .unwrap_or_default()
        })
    }

    fn show_search(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_suggestions();
        self.search.mode = Some(mode);
        self.search.message = None;
        let field = if mode == Mode::Line {
            &self.search.line
        } else {
            &self.search.query
        };
        if mode == Mode::Find && self.source.read(cx).focus_handle(cx).is_focused(window) {
            let range = self.source_range(window, cx);
            if !range.is_empty()
                && let Some(seed) = self.source.update(cx, |field, cx| {
                    field.text_for_range(range.clone(), &mut None, window, cx)
                })
                && !seed.contains(['\n', '\r'])
            {
                field.update(cx, |field, cx| field.set_text(&seed, cx));
                self.search.seed = Some(range);
            }
        }
        field.read(cx).focus_handle(cx).focus(window, cx);
        field.update(cx, |field, cx| field.edit(EditAction::SelectAll, cx));
        cx.notify();
    }

    fn hide_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.mode = None;
        self.source.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn go_to_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.source.read(cx).text().unwrap_or_default();
        let input = self.search.line.read(cx).text().unwrap_or_default();
        if let Some((line, column)) = destination(&text, &input) {
            self.search.mode = None;
            self.jump(line, column, window, cx);
        } else {
            self.search.message = Some(format!(
                "Enter a line from 1 to {} and an optional column.",
                text.matches('\n').count() + 1
            ));
        }
        cx.notify();
    }

    fn find(&self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.source.read(cx).text().unwrap_or_default();
        let query = self.search.term(cx);
        if let Some(range) = locate(&text, &query, self.source_range(window, cx), direction) {
            self.source.update(cx, |field, cx| {
                field.set_selected_text_range(range, window, cx)
            });
            self.reveal(window, cx);
        }
    }

    fn replace_match(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.source.read(cx).text().unwrap_or_default();
        let query = self.search.term(cx);
        let replacement = self.search.replacement.read(cx).text().unwrap_or_default();
        self.search.message = None;
        let selection = self.source_range(window, cx);
        let (range, replacement) =
            match replacement_edit(&text, &query, replacement, selection, all) {
                Ok(Some(edit)) => edit,
                Ok(None) => {
                    self.find(Direction::Here, window, cx);
                    return;
                }
                Err(message) => {
                    self.search.message = Some(message.into());
                    cx.notify();
                    return;
                }
            };
        self.source.update(cx, |field, cx| {
            // Normal keyboard insertion strips carriage returns. Preserve CRLF in untouched lines.
            if replacement.contains('\r') {
                field.replace_and_mark_text_in_range(Some(range), &replacement, None, window, cx);
                field.unmark_text(window, cx);
            } else {
                field.replace_text_in_range(Some(range), &replacement, window, cx);
            }
        });
        if !all {
            self.find(Direction::Next, window, cx);
        }
    }

    pub(super) fn search_key(
        &mut self,
        key: &Keystroke,
        command: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mode = self.search.mode;
        let focused =
            |field: &Entity<StitchControl>| field.read(cx).focus_handle(cx).is_focused(window);
        let query = focused(&self.search.query);
        let replacement = focused(&self.search.replacement);
        let line = focused(&self.search.line);
        match key.key.as_str() {
            "f" | "h" if command => {
                self.show_search(Mode::Find, window, cx);
                if key.key == "h" && !self.search.term(cx).is_empty() {
                    self.search
                        .replacement
                        .read(cx)
                        .focus_handle(cx)
                        .focus(window, cx);
                }
            }
            "g" if command => self.show_search(Mode::Line, window, cx),
            "escape" if mode.is_some() && self.suggestions.is_empty() => {
                self.hide_search(window, cx)
            }
            "enter" if !command && line => self.go_to_line(window, cx),
            "enter" if !command && replacement => self.replace_match(false, window, cx),
            "tab" if query || replacement => {
                let next = if query {
                    &self.search.replacement
                } else {
                    &self.search.query
                };
                next.read(cx).focus_handle(cx).focus(window, cx);
            }
            "f3" | "enter" if key.key == "f3" || query && !command => {
                if self.search.term(cx).is_empty() {
                    self.show_search(Mode::Find, window, cx);
                } else {
                    self.find(
                        if key.modifiers.shift {
                            Direction::Previous
                        } else {
                            Direction::Next
                        },
                        window,
                        cx,
                    );
                }
            }
            _ => return false,
        }
        true
    }

    fn search_button(&self, name: &'static str) -> Stateful<Div> {
        frame::button(&self.kit, name, false)
            .h(px(26.))
            .px_2()
            .text_size(px(12.))
    }

    pub(super) fn search_buttons(&self, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .gap_1()
            .child(self.search_button("Find").on_click(
                cx.listener(|this, _, window, cx| this.show_search(Mode::Find, window, cx)),
            ))
            .child(self.search_button("Go to line").on_click(
                cx.listener(|this, _, window, cx| this.show_search(Mode::Line, window, cx)),
            ))
    }

    pub(super) fn search_bar(&self, cx: &Context<Self>) -> Option<Div> {
        let bar = div()
            .flex()
            .items_center()
            .flex_none()
            .flex_wrap()
            .gap_1()
            .w_full();
        let bar = match self.search.mode? {
            Mode::Line => bar.child(self.search.line.clone()).child(
                self.search_button("Go")
                    .on_click(cx.listener(|this, _, window, cx| this.go_to_line(window, cx))),
            ),
            Mode::Find => {
                let query = self.search.term(cx);
                let count = if query.is_empty() {
                    String::new()
                } else {
                    match self
                        .source
                        .read(cx)
                        .text()
                        .unwrap_or_default()
                        .matches(&query)
                        .count()
                    {
                        0 => "No matches".into(),
                        1 => "1 match".into(),
                        n => format!("{n} matches"),
                    }
                };
                bar.child(self.search.query.clone())
                    .child(self.search_button("Previous").on_click(cx.listener(
                        |this, _, window, cx| this.find(Direction::Previous, window, cx),
                    )))
                    .child(self.search_button("Next").on_click(
                        cx.listener(|this, _, window, cx| this.find(Direction::Next, window, cx)),
                    ))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(self.kit.c("textDim"))
                            .child(count),
                    )
                    .child(self.search.replacement.clone())
                    .child(self.search_button("Replace").on_click(
                        cx.listener(|this, _, window, cx| this.replace_match(false, window, cx)),
                    ))
                    .child(self.search_button("Replace all").on_click(
                        cx.listener(|this, _, window, cx| this.replace_match(true, window, cx)),
                    ))
            }
        };
        let bar = bar.when_some(self.search.message.clone(), |bar, message| {
            bar.child(
                div()
                    .text_size(px(12.))
                    .text_color(self.kit.c("danger"))
                    .child(message),
            )
        });
        Some(
            bar.child(
                self.search_button("Done")
                    .on_click(cx.listener(|this, _, window, cx| this.hide_search(window, cx))),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Direction, destination, locate, model, replacement_edit};

    #[test]
    fn literal_search_wraps_in_both_directions_with_utf16_ranges() {
        let text = "🌱.φ x .φ";
        assert_eq!(locate(text, ".φ", 0..0, Direction::Here), Some(2..4));
        assert_eq!(locate(text, ".φ", 2..4, Direction::Here), Some(2..4));
        assert_eq!(locate(text, ".φ", 2..4, Direction::Next), Some(7..9));
        assert_eq!(locate(text, ".φ", 7..9, Direction::Next), Some(2..4));
        assert_eq!(locate(text, ".φ", 2..4, Direction::Previous), Some(7..9));
        assert_eq!(locate(text, ".φ", 7..9, Direction::Previous), Some(2..4));
        assert_eq!(locate(text, "", 0..0, Direction::Next), None);
        assert_eq!(locate(text, "X", 0..0, Direction::Here), None);
    }

    #[test]
    fn replacement_only_changes_an_exact_selection_or_all_nonoverlapping_matches() {
        let text = "🚀aaa\r\naa";
        let edit = |range, all| replacement_edit(text, "aa", "x".into(), range, all).unwrap();
        assert_eq!(edit(0..2, false), None);
        assert_eq!(edit(2..3, false), None);
        assert_eq!(edit(2..4, false), Some((2..4, "x".into())));
        assert_eq!(edit(0..0, true), Some((0..9, "🚀xa\r\nx".into())));
        assert_eq!(
            replacement_edit(text, "", "x".into(), 0..0, true).unwrap(),
            None
        );
        assert_eq!(
            replacement_edit(text, "a", String::new(), 0..0, true).unwrap(),
            Some((0..9, "🚀\r\n".into()))
        );
        assert!(replacement_edit("aaaa", "a", "x".repeat(model::MAX_BYTES), 0..0, true).is_err());
    }

    #[test]
    fn go_to_line_accepts_one_based_positions_including_a_trailing_empty_line() {
        let text = "fn main() {\n    // 👋\n}\n";
        assert_eq!(destination(text, "2"), Some((2, 1)));
        assert_eq!(destination(text, " 2:8 "), Some((2, 8)));
        assert_eq!(destination(text, "4"), Some((4, 1)));
        for invalid in ["0", "5", "a", "2:0", "1:", "1:4:2"] {
            assert!(destination(text, invalid).is_none());
        }
    }
}
