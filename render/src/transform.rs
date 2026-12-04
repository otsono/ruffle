use crate::matrix::Matrix;
use crate::perspective_projection::PerspectiveProjection;
use swf::{ColorTransform, Twips};

/// Represents the transform for a DisplayObject.
/// This includes both the transformation matrix and the color transform.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transform {
    pub matrix: Matrix,
    pub tz: f64,
    pub color_transform: ColorTransform,
    pub perspective_projection: Option<PerspectiveProjection>,
}

pub struct TransformStack(Vec<Transform>, bool);

/// A quarter of a pixel, which is as fine as Flash Player places things in a bitmap.
const QUARTER_PIXEL: i32 = Twips::TWIPS_PER_PIXEL / 4;

impl TransformStack {
    pub fn new() -> Self {
        Self(vec![Transform::default()], false)
    }

    /// A stack that places objects where Flash Player places them when it draws into a
    /// bitmap. The first transform pushed is that of the draw itself, which is moved down
    /// and right onto a quarter of a pixel, and what each object after it adds to where
    /// things are is rounded to a quarter of a pixel on its own.
    pub fn for_bitmap_draw() -> Self {
        Self(vec![Transform::default()], true)
    }

    pub fn push(&mut self, transform: &Transform) {
        let cur_transform = self.transform();
        let mut matrix = cur_transform.matrix * transform.matrix;
        if self.1 {
            if self.0.len() == 1 {
                let down = |twips: Twips| {
                    Twips::new(twips.get().div_euclid(QUARTER_PIXEL) * QUARTER_PIXEL)
                };
                matrix.tx = down(matrix.tx);
                matrix.ty = down(matrix.ty);
            } else {
                let nearest = |from: Twips, to: Twips| {
                    let moved = to.get() - from.get();
                    let quarters = (2 * moved + QUARTER_PIXEL).div_euclid(2 * QUARTER_PIXEL);
                    Twips::new(from.get() + quarters * QUARTER_PIXEL)
                };
                matrix.tx = nearest(cur_transform.matrix.tx, matrix.tx);
                matrix.ty = nearest(cur_transform.matrix.ty, matrix.ty);
            }
        }
        let color_transform = cur_transform.color_transform * transform.color_transform;
        let tz = cur_transform.tz + transform.tz;
        self.0.push(Transform {
            matrix,
            color_transform,
            // TODO: Merge perspective_projections from cur_transform and transform properly
            perspective_projection: Default::default(),
            tz,
        });
    }

    pub fn pop(&mut self) {
        assert!(self.0.len() > 1, "Transform stack underflow");
        self.0.pop();
    }

    pub fn transform(&self) -> Transform {
        self.0[self.0.len() - 1].clone()
    }
}

impl Default for TransformStack {
    fn default() -> Self {
        TransformStack::new()
    }
}
