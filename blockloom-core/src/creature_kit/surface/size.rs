//! Give a part the exact outside size a body asks for.
use super::{loft::Form, *};

impl Surface {
    fn bounds(&self) -> Result<[Vec3; 2], String> {
        let bare = Self {
            stencil: None,
            ..self.clone()
        };
        let form = Form::new(&bare, false)?;
        Ok([form.min, form.max])
    }

    /// Whole millimetres of the drawn sections. A Cubic bake rounds to its cells.
    pub fn size_mm(&self) -> Result<[i32; 3], String> {
        let [low, high] = self.bounds()?;
        Ok((high - low).to_array().map(|x| (x * 10.).round() as i32))
    }

    /// Scale the sections and centre them. A locked marking keeps its place and shape.
    pub fn resize(&mut self, mm: [u16; 3]) -> Result<(), String> {
        if mm.iter().any(|n| !(10..=4000).contains(n)) {
            return Err("cannot have that size: use 10 to 4000 mm on each axis".into());
        }
        let want = Vec3::from_array(mm.map(|n| f32::from(n) * 0.1));
        let mut next = self.clone();
        let percent = Vec3::new(f32::from(self.span), f32::from(self.height), 100.) * 0.01;
        // A bend keeps its own offset, so close in on the size around it.
        for _ in 0..24 {
            let [low, high] = next.bounds()?;
            let scale = want / (high - low);
            let middle = (low + high) * 0.5;
            if (want - (high - low)).abs().max_element() < 0.004
                && middle.abs().max_element() < 0.004
            {
                break;
            }
            let shift = middle * scale / percent;
            for ring in next.layers.iter_mut().flat_map(|l| &mut l.rings) {
                for (i, axis) in [(0, 0), (1, 1), (2, 2)] {
                    ring[i] = ring[i] * scale[axis] - shift[axis];
                }
                ring[3] *= scale.y;
                ring[4] *= scale.z;
            }
            if let Some(mark) = next.stencil.as_mut().filter(|m| !m.locked) {
                for p in &mut mark.points {
                    p[0] = (p[0] - middle.x) * scale.x;
                    p[1] = (p[1] - middle.y) * scale.y;
                }
            }
        }
        let [low, high] = next.bounds()?;
        if (want - (high - low)).abs().max_element() > 0.05
            || (low + high).abs().max_element() > 0.05
        {
            return Err("cannot reach that size: shorten its layer bends first".into());
        }
        Form::new(&next, false)?;
        *self = next;
        Ok(())
    }
}
