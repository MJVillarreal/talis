//! What can be put on a capture, with what each mark needs besides its points. (The shapes of `model` are the ones
//! Windows draws; these add the ellipse, the numbered circle, filling, and the pixelated and blurred areas.)

use crate::model::{Point, Shape, Tool};

/// What a mark is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick {
    Pencil,
    Line,
    Arrow,
    Box,
    Ellipse,
    /// A circle with the number of the order it was placed in.
    Number,
    Marker,
    /// What is under it is made of big squares.
    Pixelate,
    /// What is under it is blurred.
    Blur,
}

pub const PICKS: [Pick; 9] = [Pick::Pencil, Pick::Line, Pick::Arrow, Pick::Box, Pick::Ellipse, Pick::Number, Pick::Marker, Pick::Pixelate, Pick::Blur];

impl Pick {
    /// Changes the picture under it instead of drawing over it.
    pub fn is_effect(self) -> bool {
        matches!(self, Pick::Pixelate | Pick::Blur)
    }

    /// Can be filled.
    pub fn fills(self) -> bool {
        matches!(self, Pick::Box | Pick::Ellipse | Pick::Number)
    }

    /// The tool of `model` that follows the mouse the same way.
    fn tool(self) -> Tool {
        match self {
            Pick::Pencil => Tool::Pencil,
            Pick::Line => Tool::Line,
            Pick::Arrow => Tool::Arrow,
            Pick::Marker => Tool::Marker,
            Pick::Box | Pick::Ellipse | Pick::Pixelate | Pick::Blur => Tool::Box,
            // One point: it does not follow the mouse.
            Pick::Number => Tool::Text,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Mark {
    pub pick: Pick,
    /// Its points and how it follows the mouse; `color` and `width` are here.
    pub shape: Shape,
    pub fill: bool,
    /// The number written in a numbered circle.
    pub number: u32,
    /// The color of that number; without one, white on a filled circle and the color of the ring on an empty one.
    pub ink: Option<u32>,
}

impl Mark {
    pub fn new(pick: Pick, color: u32, width: i32, at: Point, fill: bool, number: u32, ink: Option<u32>) -> Mark {
        let shape = Shape { tool: pick.tool(), color, width, points: vec![at], text: if pick == Pick::Number { "#".into() } else { String::new() }, font: 0, angle: 0.0, straight: None, fill: false, number: 0, ink: None };
        Mark { pick, shape, fill: fill && pick.fills(), number, ink }
    }

    /// Follows the mouse while it is drawn; `straight` (Shift) makes lines straight and boxes and ellipses round.
    pub fn extend(&mut self, p: Point, straight: bool) {
        self.shape.extend(p, straight);
    }

    /// Nothing to see: a click without dragging.
    pub fn empty(&self) -> bool {
        self.pick != Pick::Number && self.shape.empty()
    }

    /// The color of the number: the one chosen, or what suits the circle.
    pub fn number_color(&self) -> u32 {
        self.ink.unwrap_or(if self.fill { 0xffffff } else { self.shape.color })
    }

    /// The radius of a numbered circle, from the thickness.
    pub fn radius(&self) -> f32 {
        (14.0 + 4.0 * self.shape.width as f32) / 2.0
    }

    /// The box of a mark with two corners: its left, top, right and bottom.
    pub fn corners(&self) -> Option<(i32, i32, i32, i32)> {
        let (a, b) = (self.shape.points.first()?, self.shape.points.get(1)?);
        Some((a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)))
    }

    /// How strong the pixelating or blurring is, from the thickness.
    pub fn level(&self) -> f32 {
        match self.pick {
            Pick::Pixelate => 3.0 + 2.0 * self.shape.width as f32,
            _ => 2.0 + self.shape.width as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::point;

    #[test]
    fn a_numbered_circle_is_made_by_one_click_and_the_rest_by_dragging() {
        let number = Mark::new(Pick::Number, 0xe5484d, 3, point(5, 5), true, 1, None);
        assert!(!number.empty());
        let mut ellipse = Mark::new(Pick::Ellipse, 0xe5484d, 3, point(5, 5), false, 0, None);
        assert!(ellipse.empty());
        ellipse.extend(point(30, 20), false);
        assert!(!ellipse.empty());
        assert_eq!(ellipse.corners(), Some((5, 5, 30, 20)));
    }

    #[test]
    fn the_number_takes_the_color_that_suits_the_circle() {
        let filled = Mark::new(Pick::Number, 0x2f7df6, 3, point(0, 0), true, 1, None);
        assert_eq!(filled.number_color(), 0xffffff);
        let empty = Mark::new(Pick::Number, 0x2f7df6, 3, point(0, 0), false, 1, None);
        assert_eq!(empty.number_color(), 0x2f7df6);
        let chosen = Mark::new(Pick::Number, 0x2f7df6, 3, point(0, 0), true, 1, Some(0x111111));
        assert_eq!(chosen.number_color(), 0x111111);
    }

    #[test]
    fn only_shapes_with_an_inside_can_be_filled() {
        assert!(Mark::new(Pick::Box, 0, 3, point(0, 0), true, 0, None).fill);
        assert!(!Mark::new(Pick::Line, 0, 3, point(0, 0), true, 0, None).fill);
    }
}
