//! Geometry for strokes that are drawn like Flash Player draws them to a bitmap.
//!
//! Flash Player builds the outline of such a stroke from points that are whole quarters of
//! a pixel away from the stroke's path. Where they end up depends on where the path is on
//! the screen, so the vertices here only say which part of the outline they are, and the
//! shader places them.

use lyon::geom::{CubicBezierSegment, LineSegment, QuadraticBezierSegment};
use lyon::math::Point;
use lyon::path::{Event, Path};

/// A vertex of the outline of a stroke.
#[derive(Clone, Copy, Debug)]
pub struct SnappedStrokeVertex {
    /// The end of the segment that this vertex is at.
    pub from: [f32; 2],

    /// The other end of the segment.
    pub to: [f32; 2],

    /// The point that precedes `from` on the path, or `from` if there is none.
    pub before: [f32; 2],

    /// Which part of the outline this vertex belongs to.
    pub part: SnappedStrokePart,

    /// Whether the segment is a piece of a curve.
    pub of_curve: bool,

    /// Half of the width of the stroke on the screen, in quarters of a pixel.
    pub half_width: f32,

    pub color: swf::Color,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnappedStrokePart {
    /// A corner of the band along the segment, on the given side of it (1 or -1).
    Band(i8),

    /// One of the 16 corners of the round end at `from`.
    RoundEnd(u8),

    /// One of the 6 corners of the two triangles that fill the gap between this segment's
    /// band and that of the segment before it.
    Join(u8),
}

const ROUND_END_CORNERS: u32 = 16;
const JOIN_CORNERS: u32 = 6;

/// The geometry of a stroke, as a triangle list.
#[derive(Default)]
pub struct SnappedStroke {
    pub vertices: Vec<SnappedStrokeVertex>,
    pub indices: Vec<u32>,
}

/// One straight piece of a stroke's path.
#[derive(Clone, Copy)]
struct Segment {
    from: Point,
    to: Point,
    of_curve: bool,
}

impl SnappedStroke {
    /// Builds the geometry of a stroke along `path`.
    ///
    /// Curves are flattened with the given `tolerance`. `width` is the width of the stroke
    /// on the screen, in pixels.
    pub fn new(path: &Path, color: swf::Color, width: f32, tolerance: f32) -> Self {
        // Flash Player draws strokes a whole number of half pixels wide, and at least one pixel.
        let half_width = (width * 2.0).round_ties_even().max(2.0);
        let mut stroke = Self::default();
        let mut subpath = Vec::new();

        for event in path.iter() {
            let mut push = |line: &LineSegment<f32>, of_curve| {
                if line.from != line.to {
                    subpath.push(Segment {
                        from: line.from,
                        to: line.to,
                        of_curve,
                    });
                }
            };
            match event {
                Event::Begin { .. } => {}
                Event::Line { from, to } => push(&LineSegment { from, to }, false),
                Event::Quadratic { from, ctrl, to } => QuadraticBezierSegment { from, ctrl, to }
                    .for_each_flattened(tolerance, &mut |line| push(line, true)),
                Event::Cubic {
                    from,
                    ctrl1,
                    ctrl2,
                    to,
                } => CubicBezierSegment {
                    from,
                    ctrl1,
                    ctrl2,
                    to,
                }
                .for_each_flattened(tolerance, &mut |line| push(line, true)),
                Event::End { last, first, close } => {
                    if close {
                        push(
                            &LineSegment {
                                from: last,
                                to: first,
                            },
                            false,
                        );
                    }
                    stroke.add_subpath(&subpath, color, half_width);
                    subpath.clear();
                }
            }
        }

        stroke
    }

    fn add_subpath(&mut self, segments: &[Segment], color: swf::Color, half_width: f32) {
        let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
            return;
        };
        let is_closed = segments.len() > 1 && first.from == last.to;
        // A stroke that is one pixel wide only has round ends where its path ends.
        // Wider strokes are round wherever two segments meet as well.
        let is_wide = half_width > 2.0;

        for (index, segment) in segments.iter().enumerate() {
            let before = if index > 0 {
                Some(segments[index - 1].from)
            } else if is_closed {
                Some(last.from)
            } else {
                None
            };
            let vertex = |from: Point, to: Point, part| SnappedStrokeVertex {
                from: from.to_array(),
                to: to.to_array(),
                before: before.unwrap_or(from).to_array(),
                part,
                of_curve: segment.of_curve,
                half_width,
                color,
            };
            let Segment { from, to, .. } = *segment;

            self.add_fan([
                vertex(from, to, SnappedStrokePart::Band(1)),
                vertex(from, to, SnappedStrokePart::Band(-1)),
                vertex(to, from, SnappedStrokePart::Band(1)),
                vertex(to, from, SnappedStrokePart::Band(-1)),
            ]);
            if before.is_none() || is_wide {
                self.add_fan(
                    (0..ROUND_END_CORNERS)
                        .map(|corner| vertex(from, to, SnappedStrokePart::RoundEnd(corner as u8))),
                );
            }
            if index + 1 == segments.len() && !is_closed {
                self.add_fan(
                    (0..ROUND_END_CORNERS)
                        .map(|corner| vertex(to, from, SnappedStrokePart::RoundEnd(corner as u8))),
                );
            }
            if before.is_some() && !is_wide {
                let first = self.vertices.len() as u32;
                self.vertices.extend(
                    (0..JOIN_CORNERS)
                        .map(|corner| vertex(from, to, SnappedStrokePart::Join(corner as u8))),
                );
                self.indices.extend(first..first + JOIN_CORNERS);
            }
        }
    }

    /// Adds a convex polygon.
    fn add_fan(&mut self, vertices: impl IntoIterator<Item = SnappedStrokeVertex>) {
        let first = self.vertices.len() as u32;
        self.vertices.extend(vertices);
        let last = self.vertices.len() as u32 - 1;
        for corner in first + 1..last {
            self.indices.extend([first, corner, corner + 1]);
        }
    }
}
