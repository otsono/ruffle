use crate::bitmap::BitmapSource;
use crate::shape_utils::{DistilledShape, DrawCommand, DrawPath, GradientType};
use indexmap::IndexSet;
use lyon::path::Path;
use lyon::path::iterator::PathIterator;
use lyon::tessellation::{
    self, FillTessellator, FillVertex, StrokeTessellator, StrokeVertex, StrokeVertexConstructor,
    geometry_builder::{BuffersBuilder, FillVertexConstructor, VertexBuffers},
};
use lyon::tessellation::{FillOptions, StrokeOptions};
use swf::GradientRecord;
use tracing::instrument;

pub struct ShapeTessellator {
    fill_tess: FillTessellator,
    stroke_tess: StrokeTessellator,
    mesh: Vec<Draw>,
    gradients: IndexSet<Gradient>,
    lyon_mesh: VertexBuffers<Vertex, u32>,
    mask_index_count: Option<u32>,
    is_stroke: bool,
}

const TESSELLATION_EPSILON: f32 = 0.0000001;

/// How wide a stroke is drawn, in pixels on screen, below which it is drawn the way Flash
/// Player draws strokes into a bitmap. Strokes of every width are.
pub const THIN_STROKE_LIMIT: f32 = f32::INFINITY;

impl ShapeTessellator {
    pub fn new() -> Self {
        Self {
            fill_tess: FillTessellator::new(),
            stroke_tess: StrokeTessellator::new(),
            mesh: Vec::new(),
            gradients: IndexSet::new(),
            lyon_mesh: VertexBuffers::new(),
            mask_index_count: None,
            is_stroke: false,
        }
    }

    #[instrument(level = "debug", skip_all)]
    pub fn tessellate_shape(
        &mut self,
        shape: DistilledShape,
        bitmap_source: &dyn BitmapSource,
    ) -> Mesh {
        self.tessellate(shape, bitmap_source, 1.0, false)
    }

    #[instrument(level = "debug", skip_all)]
    pub fn tessellate_shape_with_scale(
        &mut self,
        shape: DistilledShape,
        bitmap_source: &dyn BitmapSource,
        scale: f32,
    ) -> Mesh {
        self.tessellate(shape, bitmap_source, scale, false)
    }

    /// Like [`Self::tessellate_shape_with_scale`], but the strokes too thin to be drawn at their
    /// own width at this scale are given as [`DrawType::ThinStrokes`], for a backend that can
    /// draw those the way Flash Player does.
    #[instrument(level = "debug", skip_all)]
    pub fn tessellate_shape_with_thin_strokes(
        &mut self,
        shape: DistilledShape,
        bitmap_source: &dyn BitmapSource,
        scale: f32,
    ) -> Mesh {
        self.tessellate(shape, bitmap_source, scale, true)
    }

    fn tessellate(
        &mut self,
        shape: DistilledShape,
        bitmap_source: &dyn BitmapSource,
        scale: f32,
        thin_strokes: bool,
    ) -> Mesh {
        self.mesh = Vec::new();
        self.gradients = IndexSet::new();
        self.lyon_mesh = VertexBuffers::new();

        for path in shape.paths {
            if thin_strokes
                && let DrawPath::Stroke {
                    style,
                    commands,
                    is_closed,
                } = &path
                && let swf::FillStyle::Color(color) = style.fill_style()
            {
                // What came before is drawn before, and what comes after starts afresh.
                self.flush_draw(DrawType::Color);
                self.is_stroke = false;
                // Flash Player draws a stroke a whole number of half pixels wide, and at least
                // one pixel. This is half of that, in quarters of a pixel.
                let width = (style.width().to_pixels() as f32 * scale.abs() * 2.0)
                    .round_ties_even()
                    .max(2.0);
                self.thin_stroke(
                    &ruffle_path_to_lyon_path(commands, *is_closed),
                    *color,
                    scale,
                    width,
                );
                continue;
            }

            let (fill_style, lyon_path, next_is_stroke) = match &path {
                DrawPath::Fill {
                    style,
                    commands,
                    winding_rule: _,
                } => (*style, ruffle_path_to_lyon_path(commands, true), false),
                DrawPath::Stroke {
                    style,
                    commands,
                    is_closed,
                } => (
                    style.fill_style(),
                    ruffle_path_to_lyon_path(commands, *is_closed),
                    true,
                ),
            };

            let (draw, color, needs_flush) = match fill_style {
                swf::FillStyle::Color(color) => (DrawType::Color, *color, false),
                swf::FillStyle::LinearGradient(gradient) => {
                    let uniform =
                        swf_gradient_to_uniforms(GradientType::Linear, gradient, swf::Fixed8::ZERO);
                    let (gradient_index, _) = self.gradients.insert_full(uniform);

                    (
                        DrawType::Gradient {
                            matrix: swf_to_gl_matrix(gradient.matrix.into()),
                            gradient: gradient_index,
                        },
                        swf::Color::WHITE,
                        true,
                    )
                }
                swf::FillStyle::RadialGradient(gradient) => {
                    let uniform =
                        swf_gradient_to_uniforms(GradientType::Radial, gradient, swf::Fixed8::ZERO);
                    let (gradient_index, _) = self.gradients.insert_full(uniform);
                    (
                        DrawType::Gradient {
                            matrix: swf_to_gl_matrix(gradient.matrix.into()),
                            gradient: gradient_index,
                        },
                        swf::Color::WHITE,
                        true,
                    )
                }
                swf::FillStyle::FocalGradient {
                    gradient,
                    focal_point,
                } => {
                    let uniform =
                        swf_gradient_to_uniforms(GradientType::Focal, gradient, *focal_point);
                    let (gradient_index, _) = self.gradients.insert_full(uniform);
                    (
                        DrawType::Gradient {
                            matrix: swf_to_gl_matrix(gradient.matrix.into()),
                            gradient: gradient_index,
                        },
                        swf::Color::WHITE,
                        true,
                    )
                }
                swf::FillStyle::Bitmap {
                    id,
                    matrix,
                    is_smoothed,
                    is_repeating,
                } => {
                    if let Some(bitmap) = bitmap_source.bitmap_size(*id) {
                        (
                            DrawType::Bitmap(Bitmap {
                                matrix: swf_bitmap_to_gl_matrix(
                                    (*matrix).into(),
                                    bitmap.width,
                                    bitmap.height,
                                ),
                                bitmap_id: *id,
                                is_smoothed: *is_smoothed,
                                is_repeating: *is_repeating,
                            }),
                            swf::Color::WHITE,
                            true,
                        )
                    } else {
                        // Missing bitmap -- incorrect character ID in SWF?
                        continue;
                    }
                }
            };

            if needs_flush || (self.is_stroke && !next_is_stroke) {
                // We flush separate draw calls in these cases:
                // * Non-solid color fills which require their own shader.
                // * Strokes followed by fills, because strokes need to be omitted
                //   when using this shape as a mask.
                self.flush_draw(DrawType::Color);
            } else if !self.is_stroke && next_is_stroke {
                // Bake solid color fills followed by strokes into a single draw call, and adjust
                // the index count to omit the strokes when rendering this shape as a mask.
                assert!(self.mask_index_count.is_none());
                self.mask_index_count = Some(self.lyon_mesh.indices.len() as u32);
            }
            self.is_stroke = next_is_stroke;

            let mut buffers_builder =
                BuffersBuilder::new(&mut self.lyon_mesh, RuffleVertexCtor { color });
            let result = match path {
                DrawPath::Fill { winding_rule, .. } => {
                    // Larger scales require more precise tessellation to avoid artifacts
                    let tolerance = FillOptions::DEFAULT_TOLERANCE / scale;
                    self.fill_tess.tessellate_path(
                        &lyon_path,
                        &FillOptions::default()
                            .with_fill_rule(winding_rule.into())
                            .with_tolerance(tolerance),
                        &mut buffers_builder,
                    )
                }
                DrawPath::Stroke { style, .. } => {
                    // This calculation ensures that hairline strokes are rendered with
                    // a minimum width of 1 pixel, while still allowing for proper scaling
                    let width = style.width().to_pixels() as f32;
                    let min_screen_width = if f32::abs(scale) > TESSELLATION_EPSILON {
                        1.0 / scale
                    } else {
                        1.0
                    };
                    let width = width.max(min_screen_width);

                    // Larger scales require more precise tessellation to avoid artifacts
                    let tolerance = StrokeOptions::DEFAULT_TOLERANCE / scale;
                    let mut stroke_options = StrokeOptions::default()
                        .with_line_width(width)
                        .with_tolerance(tolerance)
                        .with_start_cap(match style.start_cap() {
                            swf::LineCapStyle::None => tessellation::LineCap::Butt,
                            swf::LineCapStyle::Round => tessellation::LineCap::Round,
                            swf::LineCapStyle::Square => tessellation::LineCap::Square,
                        })
                        .with_end_cap(match style.end_cap() {
                            swf::LineCapStyle::None => tessellation::LineCap::Butt,
                            swf::LineCapStyle::Round => tessellation::LineCap::Round,
                            swf::LineCapStyle::Square => tessellation::LineCap::Square,
                        });

                    let line_join = match style.join_style() {
                        swf::LineJoinStyle::Round => tessellation::LineJoin::Round,
                        swf::LineJoinStyle::Bevel => tessellation::LineJoin::Bevel,
                        swf::LineJoinStyle::Miter(limit) => {
                            // Avoid lyon assert with small miter limits.
                            let limit = limit.to_f32();
                            if limit >= StrokeOptions::MINIMUM_MITER_LIMIT {
                                stroke_options = stroke_options.with_miter_limit(limit);
                                tessellation::LineJoin::MiterClip
                            } else {
                                tessellation::LineJoin::Bevel
                            }
                        }
                    };
                    stroke_options = stroke_options.with_line_join(line_join);
                    self.stroke_tess.tessellate_path(
                        &lyon_path,
                        &stroke_options,
                        &mut buffers_builder,
                    )
                }
            };
            match result {
                Ok(_) => {
                    if needs_flush {
                        // Non-solid color fills are isolated draw calls; flush immediately.
                        self.flush_draw(draw);
                    }
                }
                Err(e) => {
                    // This may simply be a degenerate path.
                    tracing::error!("Tessellation failure: {:?}", e);
                }
            }
        }

        // Flush the final pending draw.
        self.flush_draw(DrawType::Color);

        self.lyon_mesh = VertexBuffers::new();
        Mesh {
            draws: std::mem::take(&mut self.mesh),
            gradients: std::mem::take(&mut self.gradients).into_iter().collect(),
        }
    }

    /// Gives a stroke as its line segments, each a quad whose corners all carry both ends of
    /// the segment: where the quad lies is worked out from where those ends fall on screen.
    fn thin_stroke(&mut self, path: &Path, color: swf::Color, scale: f32, width: f32) {
        let scale = if scale.abs() > TESSELLATION_EPSILON {
            scale.abs()
        } else {
            1.0
        };
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let mut vertex_count = 0u32;
        // The band along a segment, the caps at its ends, and the corner at its start if the
        // stroke came there from `before`. Which of these Flash Player draws, and where,
        // depends on where the segment falls on screen, so the shader places them all.
        let mut segment = |before: Option<lyon::math::Point>,
                           from: lyon::math::Point,
                           to: lyon::math::Point,
                           starts_stroke: bool,
                           ends_stroke: bool,
                           of_curve: bool| {
            let of_curve = if of_curve { THIN_STROKE_OF_CURVE } else { 0.0 };
            let mut vertex = |from: lyon::math::Point, to: lyon::math::Point, side, part: f32| {
                let part = part + of_curve;
                vertices.push(ThinStrokeVertex {
                    from: [from.x, from.y],
                    to: [to.x, to.y],
                    side,
                    color,
                    before: before.map(|p| [p.x, p.y]).unwrap_or([from.x, from.y]),
                    part,
                    width,
                });
            };
            let first = vertex_count;
            vertex(from, to, 1.0, THIN_STROKE_BAND);
            vertex(from, to, -1.0, THIN_STROKE_BAND);
            vertex(to, from, 1.0, THIN_STROKE_BAND);
            vertex(to, from, -1.0, THIN_STROKE_BAND);
            indices.extend([first, first + 1, first + 2, first, first + 2, first + 3]);
            vertex_count += 4;
            // A stroke one pixel wide has caps at the two ends of an open stroke only, and its
            // corners are filled with wedges. A wider one is round wherever a segment ends.
            let wide = width > 2.0;
            for (from, to, rounded) in [(from, to, starts_stroke || wide), (to, from, ends_stroke)]
            {
                if !rounded {
                    continue;
                }
                let first = vertex_count;
                for corner in 0..16 {
                    vertex(from, to, 0.0, THIN_STROKE_CAP + corner as f32);
                }
                for corner in 1..15 {
                    indices.extend([first, first + corner, first + corner + 1]);
                }
                vertex_count += 16;
            }
            if before.is_some() && !wide {
                let first = vertex_count;
                for corner in 0..6 {
                    vertex(from, to, 0.0, THIN_STROKE_JOIN + corner as f32);
                }
                indices.extend([first, first + 1, first + 2, first + 3, first + 4, first + 5]);
                vertex_count += 6;
            }
        };
        // The segments of the subpath being walked.
        let mut run: Vec<(lyon::math::Point, lyon::math::Point, bool)> = Vec::new();
        let mut finish = |run: &mut Vec<(lyon::math::Point, lyon::math::Point, bool)>,
                          closed: bool| {
            for (index, (from, to, of_curve)) in run.iter().enumerate() {
                let before = if index > 0 {
                    Some(run[index - 1].0)
                } else if closed {
                    run.last().map(|last| last.0)
                } else {
                    None
                };
                segment(
                    before,
                    *from,
                    *to,
                    !closed && index == 0,
                    !closed && index + 1 == run.len(),
                    *of_curve,
                );
            }
            run.clear();
        };
        let tolerance = StrokeOptions::DEFAULT_TOLERANCE / scale;
        for event in path.iter() {
            match event {
                lyon::path::Event::Line { from, to } => {
                    if from != to {
                        run.push((from, to, false));
                    }
                }
                lyon::path::Event::Quadratic { from, ctrl, to } => {
                    let mut last = from;
                    lyon::geom::QuadraticBezierSegment { from, ctrl, to }.for_each_flattened(
                        tolerance,
                        &mut |line: &lyon::geom::LineSegment<f32>| {
                            if last != line.to {
                                run.push((last, line.to, true));
                            }
                            last = line.to;
                        },
                    );
                }
                lyon::path::Event::Cubic {
                    from,
                    ctrl1,
                    ctrl2,
                    to,
                } => {
                    let mut last = from;
                    lyon::geom::CubicBezierSegment {
                        from,
                        ctrl1,
                        ctrl2,
                        to,
                    }
                    .for_each_flattened(
                        tolerance,
                        &mut |line: &lyon::geom::LineSegment<f32>| {
                            if last != line.to {
                                run.push((last, line.to, true));
                            }
                            last = line.to;
                        },
                    );
                }
                lyon::path::Event::End { last, first, close } => {
                    if close && last != first {
                        run.push((last, first, false));
                    }
                    let closed = close
                        || run
                            .first()
                            .zip(run.last())
                            .is_some_and(|(start, end)| start.0 == end.1);
                    let closed = closed && run.len() > 1;
                    finish(&mut run, closed);
                }
                _ => {}
            }
        }
        if !indices.is_empty() {
            self.mesh.push(Draw {
                draw_type: DrawType::ThinStrokes(vertices),
                vertices: Vec::new(),
                indices,
                // Strokes are left out of a mask.
                mask_index_count: 0,
            });
        }
    }

    fn flush_draw(&mut self, draw: DrawType) {
        if self.lyon_mesh.vertices.is_empty() || self.lyon_mesh.indices.len() < 3 {
            // Ignore degenerate fills
            self.lyon_mesh = VertexBuffers::new();
            self.mask_index_count = None;
            return;
        }
        let draw_mesh = std::mem::replace(&mut self.lyon_mesh, VertexBuffers::new());
        self.mesh.push(Draw {
            draw_type: draw,
            mask_index_count: self
                .mask_index_count
                .unwrap_or(draw_mesh.indices.len() as u32),
            vertices: draw_mesh.vertices,
            indices: draw_mesh.indices,
        });
        self.mask_index_count = None;
    }
}

impl Default for ShapeTessellator {
    fn default() -> Self {
        Self::new()
    }
}

pub struct Mesh {
    pub draws: Vec<Draw>,
    pub gradients: Vec<Gradient>,
}

pub struct Draw {
    pub draw_type: DrawType,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub mask_index_count: u32,
}

pub enum DrawType {
    Color,
    Gradient {
        matrix: [[f32; 3]; 3],
        gradient: usize,
    },
    Bitmap(Bitmap),
    /// Line segments to be drawn one pixel wide. The draw's own `vertices` are empty; its
    /// `indices` are into these.
    ThinStrokes(Vec<ThinStrokeVertex>),
}

/// A corner of the quad drawn for one segment of a thin stroke.
#[derive(Clone, Copy, Debug)]
pub struct ThinStrokeVertex {
    /// The end of the segment this corner is at.
    pub from: [f32; 2],
    /// The other end.
    pub to: [f32; 2],
    /// Which side of the segment the corner is on, facing from `from` to `to`: 1 or -1.
    pub side: f32,
    pub color: swf::Color,
    /// The point the stroke came to `from` from, for the corner between the two segments.
    pub before: [f32; 2],
    /// What this vertex is part of, one of the `THIN_STROKE_*` values.
    pub part: f32,
    /// Half of how wide the stroke is drawn, in quarters of a pixel.
    pub width: f32,
}

/// A corner of the band along a segment.
pub const THIN_STROKE_BAND: f32 = 0.0;
/// The first of the sixteen corners of the cap around `from`; the others follow it.
pub const THIN_STROKE_CAP: f32 = 1.0;
/// The first of the six corners of the two wedges that fill the corner at `from`.
pub const THIN_STROKE_JOIN: f32 = 17.0;
/// Added to the above for a segment that stands for a piece of a curve.
pub const THIN_STROKE_OF_CURVE: f32 = 32.0;

impl DrawType {
    pub fn name(&self) -> &'static str {
        match self {
            Self::ThinStrokes(_) => "ThinStrokes",
            Self::Color => "Color",
            Self::Gradient { .. } => "Gradient",
            Self::Bitmap { .. } => "Bitmap",
        }
    }
}

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
pub struct Gradient {
    pub gradient_type: GradientType,
    pub repeat_mode: swf::GradientSpread,
    pub focal_point: swf::Fixed8,
    pub interpolation: swf::GradientInterpolation,
    pub records: Vec<GradientRecord>,
}

#[derive(Clone, Debug)]
pub struct Vertex {
    pub x: f32,
    pub y: f32,
    pub color: swf::Color,
}

#[derive(Clone, Debug)]
pub struct Bitmap {
    pub matrix: [[f32; 3]; 3],
    pub bitmap_id: u16,
    pub is_smoothed: bool,
    pub is_repeating: bool,
}

#[expect(clippy::many_single_char_names)]
fn swf_to_gl_matrix(m: crate::matrix::Matrix) -> [[f32; 3]; 3] {
    let tx = m.tx.get() as f32;
    let ty = m.ty.get() as f32;
    let det = m.a * m.d - m.c * m.b;
    let mut a = m.d / det;
    let mut b = -m.c / det;
    let mut c = -(tx * m.d - m.c * ty) / det;
    let mut d = -m.b / det;
    let mut e = m.a / det;
    let mut f = (tx * m.b - m.a * ty) / det;

    a *= 20.0 / 32768.0;
    b *= 20.0 / 32768.0;
    d *= 20.0 / 32768.0;
    e *= 20.0 / 32768.0;

    c /= 32768.0;
    f /= 32768.0;
    c += 0.5;
    f += 0.5;
    [[a, d, 0.0], [b, e, 0.0], [c, f, 1.0]]
}

#[expect(clippy::many_single_char_names)]
fn swf_bitmap_to_gl_matrix(
    m: crate::matrix::Matrix,
    bitmap_width: u32,
    bitmap_height: u32,
) -> [[f32; 3]; 3] {
    let bitmap_width = bitmap_width as f32;
    let bitmap_height = bitmap_height as f32;

    let tx = m.tx.get() as f32;
    let ty = m.ty.get() as f32;
    let det = m.a * m.d - m.c * m.b;
    let mut a = m.d / det;
    let mut b = -m.c / det;
    let mut c = -(tx * m.d - m.c * ty) / det;
    let mut d = -m.b / det;
    let mut e = m.a / det;
    let mut f = (tx * m.b - m.a * ty) / det;

    a *= 20.0 / bitmap_width;
    b *= 20.0 / bitmap_width;
    d *= 20.0 / bitmap_height;
    e *= 20.0 / bitmap_height;

    c /= bitmap_width;
    f /= bitmap_height;

    [[a, d, 0.0], [b, e, 0.0], [c, f, 1.0]]
}

fn ruffle_path_to_lyon_path(commands: &[DrawCommand], is_closed: bool) -> Path {
    fn point(point: swf::Point<swf::Twips>) -> lyon::math::Point {
        lyon::math::Point::new(point.x.to_pixels() as f32, point.y.to_pixels() as f32)
    }

    let mut builder = Path::builder();
    let mut cursor = Some(swf::Point::ZERO);
    for command in commands {
        match command {
            DrawCommand::MoveTo(move_to) => {
                if cursor.is_none() {
                    builder.end(false);
                }
                cursor = Some(*move_to);
            }
            DrawCommand::LineTo(line_to) => {
                if let Some(cursor) = cursor.take() {
                    builder.begin(point(cursor));
                }
                builder.line_to(point(*line_to));
            }
            DrawCommand::QuadraticCurveTo { control, anchor } => {
                if let Some(cursor) = cursor.take() {
                    builder.begin(point(cursor));
                }
                builder.quadratic_bezier_to(point(*control), point(*anchor));
            }
            DrawCommand::CubicCurveTo {
                control_a,
                control_b,
                anchor,
            } => {
                if let Some(cursor) = cursor.take() {
                    builder.begin(point(cursor));
                }
                builder.cubic_bezier_to(point(*control_a), point(*control_b), point(*anchor));
            }
        }
    }

    if cursor.is_none() {
        if is_closed {
            builder.close();
        } else {
            builder.end(false);
        }
    }

    builder.build()
}

/// Converts a gradient to the uniforms used by the shader.
fn swf_gradient_to_uniforms(
    gradient_type: GradientType,
    gradient: &swf::Gradient,
    focal_point: swf::Fixed8,
) -> Gradient {
    Gradient {
        records: gradient.records.clone(),
        gradient_type,
        repeat_mode: gradient.spread,
        focal_point,
        interpolation: gradient.interpolation,
    }
}

struct RuffleVertexCtor {
    color: swf::Color,
}

impl FillVertexConstructor<Vertex> for RuffleVertexCtor {
    fn new_vertex(&mut self, vertex: FillVertex) -> Vertex {
        Vertex {
            x: vertex.position().x,
            y: vertex.position().y,
            color: self.color,
        }
    }
}

impl StrokeVertexConstructor<Vertex> for RuffleVertexCtor {
    fn new_vertex(&mut self, vertex: StrokeVertex) -> Vertex {
        Vertex {
            x: vertex.position().x,
            y: vertex.position().y,
            color: self.color,
        }
    }
}
