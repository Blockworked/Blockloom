//! One history item per gesture. The imported bitmap stays out of undo snapshots.
use super::document::{
    Board, Kind, MAX_BRUSH, MAX_CORNERS, MAX_POINTS, MAX_SHAPES, Pt, Shape, Style, bounded,
    constrain,
};
use std::{
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};

const FULL: &str = "Drawing limit reached: remove a shape before adding more.";
const HISTORY: usize = 48;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Tool {
    Select,
    Reshape,
    Draw(Kind),
    Erase,
    Sample,
    Pan,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Change {
    Width,
    Opacity,
    Nudge,
}

#[derive(Clone)]
pub(super) struct Snapshot {
    pub board: Rc<Board>,
    pub selected: Option<usize>,
}

enum Gesture {
    Move(Pt),
    Resize(usize, Pt),
    Vertex(usize, Pt),
    Draw(Kind),
    Erase,
}

pub(super) struct Edit {
    pub current: Snapshot,
    pub tool: Tool,
    pub defaults: Style,
    pub corners: Vec<Pt>,
    pub undo: VecDeque<Snapshot>,
    pub redo: Vec<Snapshot>,
    initial: Rc<Board>,
    drag: Option<(Snapshot, Gesture)>,
    group: Option<(Change, Instant)>,
}

impl Edit {
    pub fn new(board: Board) -> Self {
        let board = Rc::new(board);
        Self {
            initial: board.clone(),
            current: Snapshot {
                board,
                selected: None,
            },
            tool: Tool::Draw(Kind::Brush),
            defaults: Style::default(),
            corners: Vec::new(),
            undo: VecDeque::new(),
            redo: Vec::new(),
            drag: None,
            group: None,
        }
    }

    pub fn dirty(&self) -> bool {
        self.initial != self.current.board
    }

    pub fn selected(&self) -> Option<&Shape> {
        self.current.selected.map(|i| &self.current.board.shapes[i])
    }

    pub fn can_fill(&self) -> bool {
        self.selected().map_or_else(
            || !matches!(self.tool, Tool::Draw(Kind::Brush | Kind::Line)),
            |shape| shape.kind.can_fill(),
        )
    }

    pub fn style(&self) -> &Style {
        self.selected().map_or(&self.defaults, |s| &s.style)
    }

    pub fn select(&mut self, index: Option<usize>) {
        self.current.selected = index;
        self.group = None;
        if let Some(i) = index {
            let shape = &self.current.board.shapes[i];
            let fill = self.defaults.fill.clone();
            self.defaults = shape.style.clone();
            if !shape.kind.can_fill() {
                self.defaults.fill = fill;
            }
        }
    }

    pub fn choose(&mut self, tool: Tool) {
        self.tool = tool;
        if !matches!(
            tool,
            Tool::Select | Tool::Reshape | Tool::Sample | Tool::Pan
        ) {
            self.select(None);
        }
        if !self.can_fill() && self.defaults.stroke.is_none() {
            self.defaults.stroke = self.defaults.fill.clone();
        }
    }

    pub fn set_style(&mut self, style: Style, group: Option<Change>) {
        let before = self.current.clone();
        if let Some(i) = self.current.selected {
            Rc::make_mut(&mut self.current.board).shapes[i].style = style.clone();
        }
        let fill = self.defaults.fill.clone();
        self.defaults = style;
        if !self.can_fill() {
            self.defaults.fill = fill;
        }
        self.record(before, group);
    }

    fn record(&mut self, before: Snapshot, group: Option<Change>) {
        if before.board == self.current.board {
            return;
        }
        let merge = self.group.is_some_and(|(last, time)| {
            Some(last) == group && time.elapsed() < Duration::from_millis(500)
        });
        if !merge {
            self.undo.push_back(before);
            if self.undo.len() > HISTORY {
                self.undo.pop_front();
            }
        }
        self.group = group.map(|change| (change, Instant::now()));
        self.redo.clear();
    }

    pub fn history(&mut self, redo: bool) {
        if self.cancel_drag() {
            return;
        }
        if !self.corners.is_empty() {
            if !redo {
                self.corners.pop();
            }
            return;
        }
        if redo {
            let Some(snapshot) = self.redo.pop() else {
                return;
            };
            self.undo
                .push_back(std::mem::replace(&mut self.current, snapshot));
        } else {
            let Some(snapshot) = self.undo.pop_back() else {
                return;
            };
            self.redo
                .push(std::mem::replace(&mut self.current, snapshot));
        }
        self.select(self.current.selected);
        if self.current.selected.is_some() {
            self.tool = Tool::Select;
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), &'static str> {
        self.finish_polygon()?;
        let before = self.current.clone();
        Rc::make_mut(&mut self.current.board).resize(width, height)?;
        self.record(before, None);
        self.select(self.current.selected);
        Ok(())
    }

    pub fn remove(&mut self) {
        if self.corners.pop().is_some() {
            return;
        }
        let Some(i) = self.current.selected else {
            return;
        };
        let before = self.current.clone();
        Rc::make_mut(&mut self.current.board).shapes.remove(i);
        self.select(None);
        self.record(before, None);
    }

    pub fn reorder(&mut self, forward: bool) {
        let Some(i) = self.current.selected else {
            return;
        };
        let len = self.current.board.shapes.len();
        let next = if forward {
            (i + 1).min(len - 1)
        } else {
            i.saturating_sub(1)
        };
        let before = self.current.clone();
        Rc::make_mut(&mut self.current.board).shapes.swap(i, next);
        self.select(Some(next));
        self.record(before, None);
    }

    fn append(&mut self, shape: Shape) -> Result<(), &'static str> {
        let board = &self.current.board;
        if board.shapes.len() >= MAX_SHAPES || board.point_count() + shape.points.len() > MAX_POINTS
        {
            return Err(FULL);
        }
        self.current.selected = Some(board.shapes.len());
        Rc::make_mut(&mut self.current.board).shapes.push(shape);
        Ok(())
    }

    pub fn duplicate(&mut self) -> Result<(), &'static str> {
        let Some(mut shape) = self.selected().cloned() else {
            return Ok(());
        };
        let before = self.current.clone();
        let delta = (self.current.board.width.min(self.current.board.height) as f32 / 24.).min(12.);
        shape.translate([delta; 2]);
        self.append(shape)?;
        self.tool = Tool::Select;
        self.record(before, None);
        Ok(())
    }

    pub fn transform(&mut self, operation: super::document::TransformShape) {
        let Some(index) = self.current.selected else {
            return;
        };
        let before = self.current.clone();
        Rc::make_mut(&mut self.current.board).shapes[index].transform(operation);
        self.record(before, None);
    }

    pub fn nudge(&mut self, delta: Pt) {
        let Some(i) = self.current.selected else {
            return;
        };
        let before = self.current.clone();
        Rc::make_mut(&mut self.current.board).shapes[i].translate(delta);
        self.record(before, Some(Change::Nudge));
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn cancel_drag(&mut self) -> bool {
        if let Some((before, _)) = self.drag.take() {
            self.current = before;
            self.select(self.current.selected);
            return true;
        }
        false
    }

    fn erase(&mut self, at: Pt, tolerance: f32) {
        if let Some(index) = self.current.board.top(at, tolerance) {
            Rc::make_mut(&mut self.current.board).shapes.remove(index);
            self.current.selected = None;
        }
    }

    pub fn add_corner(&mut self, at: Pt, scale: f32, shift: bool) -> Result<(), &'static str> {
        let n = self.corners.len();
        let near = |p: Pt, radius: f32| (at[0] - p[0]).hypot(at[1] - p[1]) * scale < radius;
        if n >= 3 && near(self.corners[0], 9.) {
            return self.finish_polygon();
        }
        if n >= MAX_CORNERS {
            return Err("Polygon limit reached: finish the shape or undo a point.");
        }
        let board = &self.current.board;
        if board.shapes.len() >= MAX_SHAPES || board.point_count() + (n + 1).max(3) > MAX_POINTS {
            return Err(FULL);
        }
        let mut point = at;
        if let Some(&last) = self.corners.last() {
            if near(last, 1.) {
                return Ok(());
            }
            if shift {
                point = constrain(last, at, true);
            }
        }
        self.corners.push(bounded(point));
        Ok(())
    }

    pub fn finish_polygon(&mut self) -> Result<(), &'static str> {
        if self.corners.is_empty() {
            return Ok(());
        }
        if self.corners.len() < 3 {
            return Err("Unfinished polygon: add at least three points or press Escape to cancel.");
        }
        let before = self.current.clone();
        self.append(Shape {
            kind: Kind::Polygon,
            points: self.corners.clone(),
            style: self.defaults.clone(),
        })?;
        self.corners.clear();
        self.tool = Tool::Reshape;
        self.record(before, None);
        Ok(())
    }

    fn vertex_at(&self, at: Pt, scale: f32) -> Option<(usize, Pt)> {
        let mut distance = 8. / scale;
        let mut nearest = None;
        for (i, &[x, y]) in self.selected()?.vertices().iter().enumerate() {
            let offset = [x - at[0], y - at[1]];
            let d = offset[0].hypot(offset[1]);
            if d < distance {
                distance = d;
                nearest = Some((i, offset));
            }
        }
        nearest
    }

    pub fn remove_vertex(&mut self, at: Pt, scale: f32) -> Result<(), &'static str> {
        let Some((index, _)) = self.vertex_at(at, scale) else {
            return Ok(());
        };
        let before = self.current.clone();
        let shape = self.selected().unwrap();
        let min = match shape.kind {
            Kind::Brush => 1,
            Kind::Polygon => 3,
            _ => return Ok(()),
        };
        if shape.points.len() <= min {
            return Err("Too few points: delete the shape or drag a corner instead.");
        }
        let i = self.current.selected.unwrap();
        Rc::make_mut(&mut self.current.board).shapes[i]
            .points
            .remove(index);
        self.record(before, None);
        Ok(())
    }

    fn reshape(&mut self, at: Pt, scale: f32) -> Result<Option<Gesture>, &'static str> {
        if let Some((handle, offset)) = self.vertex_at(at, scale) {
            return Ok(Some(match self.selected().unwrap().kind {
                Kind::Line | Kind::Ellipse => Gesture::Resize(handle, offset),
                Kind::Rect if self.current.board.point_count() + 2 > MAX_POINTS => {
                    return Err(FULL);
                }
                _ => Gesture::Vertex(handle, offset),
            }));
        }
        if let Some(shape) = self.selected()
            && let Some(edge) = shape.edge_at(at, 6. / scale)
        {
            if shape.points.len() >= MAX_CORNERS || self.current.board.point_count() >= MAX_POINTS {
                return Err("Point limit reached: remove a point before inserting one.");
            }
            let i = self.current.selected.unwrap();
            Rc::make_mut(&mut self.current.board).shapes[i]
                .points
                .insert(edge + 1, bounded(at));
            return Ok(Some(Gesture::Vertex(edge + 1, [0.; 2])));
        }
        self.select(self.current.board.top(at, 3. / scale));
        Ok(None)
    }

    pub fn begin(&mut self, at: Pt, scale: f32) -> Result<(), &'static str> {
        self.finish();
        let before = self.current.clone();
        let gesture = match self.tool {
            Tool::Select => {
                if let Some(handle) = self.selected().and_then(|s| {
                    s.handles()
                        .iter()
                        .position(|p| (at[0] - p[0]).abs().max((at[1] - p[1]).abs()) < 7. / scale)
                }) {
                    let p = self.selected().unwrap().handles()[handle];
                    Gesture::Resize(handle, [p[0] - at[0], p[1] - at[1]])
                } else {
                    self.select(self.current.board.top(at, 3. / scale));
                    if self.current.selected.is_none() {
                        return Ok(());
                    }
                    Gesture::Move(at)
                }
            }
            Tool::Reshape => match self.reshape(at, scale)? {
                Some(action) => action,
                None => return Ok(()),
            },
            Tool::Draw(Kind::Polygon) => return self.add_corner(at, scale, false),
            Tool::Draw(kind) => {
                self.append(Shape::start(kind, at, self.defaults.clone()))?;
                Gesture::Draw(kind)
            }
            Tool::Erase => {
                self.erase(at, 3. / scale);
                Gesture::Erase
            }
            _ => return Ok(()),
        };
        self.drag = Some((before, gesture));
        Ok(())
    }

    pub fn drag_to(&mut self, at: Pt, scale: f32, shift: bool) -> Result<(), &'static str> {
        let Some((before, action)) = &self.drag else {
            return Ok(());
        };
        if matches!(action, Gesture::Erase) {
            self.erase(at, 3. / scale);
            return Ok(());
        }
        let Some(index) = self.current.selected else {
            return Ok(());
        };
        let shape = &mut Rc::make_mut(&mut self.current.board).shapes[index];
        match *action {
            Gesture::Move(start) => {
                *shape = before.board.shapes[index].clone();
                shape.translate([at[0] - start[0], at[1] - start[1]]);
            }
            Gesture::Resize(handle, offset) => {
                *shape = before.board.shapes[index].clone();
                shape.resize(handle, [at[0] + offset[0], at[1] + offset[1]], shift);
            }
            Gesture::Vertex(handle, offset) => {
                let point = bounded([at[0] + offset[0], at[1] + offset[1]]);
                if shape.kind == Kind::Rect {
                    let corners = shape.handles();
                    if corners[handle] == point {
                        return Ok(());
                    }
                    shape.kind = Kind::Polygon;
                    shape.points = corners;
                }
                shape.points[handle] = point;
            }
            Gesture::Draw(Kind::Brush) => {
                let last = shape.points.last().unwrap();
                if (last[0] - at[0]).hypot(last[1] - at[1]) * scale >= 0.75 {
                    if shape.points.len() >= MAX_BRUSH
                        || before.board.point_count() + shape.points.len() >= MAX_POINTS
                    {
                        return Err(
                            "Stroke limit reached: release the brush and start a new stroke.",
                        );
                    }
                    shape.points.push(at);
                }
            }
            Gesture::Draw(kind) => {
                shape.points[1] = if shift {
                    constrain(shape.points[0], at, kind == Kind::Line)
                } else {
                    at
                };
            }
            Gesture::Erase => unreachable!(),
        }
        Ok(())
    }

    pub fn finish(&mut self) {
        let Some((before, action)) = self.drag.take() else {
            return;
        };
        if let Gesture::Draw(kind) = action {
            let shape = self.selected().unwrap();
            if kind == Kind::Brush {
                self.select(None);
            } else if shape.points[0] == shape.points[1]
                || (kind.can_fill()
                    && (0..2).any(|axis| shape.points[0][axis] == shape.points[1][axis]))
            {
                self.current = before;
                return;
            } else {
                self.tool = Tool::Select;
            }
        }
        self.record(before, None);
    }
}
