/// Shader used for drawing strokes like Flash Player draws them to a bitmap.
///
/// Flash Player draws each segment of a stroke as a band, whose corners are whole quarters
/// of a pixel away start the ends of the segment. See `snapped_stroke.rs` for the vertices.

// NOTE: The `common.wgsl` source is prepended to this before compilation.

struct VertexInput {
    @location(0) start: vec2<f32>,
    @location(1) end: vec2<f32>,
    @location(2) previous: vec2<f32>,
    @location(3) color: vec4<f32>,
    /// 0 for the band, 1 to 16 for the corners of the round end, 17 to 22 for those of the join.
    @location(4) part: f32,
    /// The side of the segment that a corner of the band is on.
    @location(5) side: f32,
    @location(6) half_width: f32,
    @location(7) of_curve: f32,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@group(1) @binding(0) var<uniform> transforms: array<common__Transforms, max_transforms>;

const ROUND_END: i32 = 1;
const JOIN: i32 = 17;

/// Returns the vector from a segment to the edge of its band, in quarters of a pixel.
///
/// This is the normal of the segment, with the length of `half_width`, rounded to whole
/// quarters of a pixel. `along` is the segment in pixels.
fn band_normal(along: vec2<f32>, half_width: f32, of_curve: bool) -> vec2<f32> {
    let quarters = along * 4.0;
    // Flash Player measures the direction of a segment in half pixels. A piece of a curve
    // is much shorter than the pieces Flash Player splits curves into, so it's used as is.
    var direction = trunc((quarters + sign(quarters) * 0.01) / 2.0);
    if (of_curve) {
        direction = quarters;
    }
    let size = length(direction);
    if (size == 0.0) {
        // Segments that are too short aren't drawn.
        return vec2<f32>(0.0);
    }
    let normal = common__round_half_even(abs(direction.yx) * half_width / size);
    return normal * vec2<f32>(
        select(1.0, -1.0, quarters.y > 0.005),
        select(1.0, -1.0, quarters.x < -0.005),
    );
}

/// Whether a segment is horizontal or vertical, and long enough to be put on whole pixels.
fn is_pixel_aligned(along: vec2<f32>) -> vec2<bool> {
    let reach = abs(along);
    return vec2<bool>(reach.x == 0.0 && reach.y > 3.0, reach.y == 0.0 && reach.x > 3.0);
}

@vertex
fn main_vertex(in: VertexInput, @builtin(instance_index) instanceIndex: u32) -> VertexOutput {
    let world = transforms[instanceIndex].world_matrix;
    let supersampled = common__globals.sample_grid.x > 0.0;
    let part = i32(round(in.part));
    let of_curve = in.of_curve > 0.5;

    // Points are rounded to quarters of a pixel before the object is translated.
    // On a supersampled target, the translation is on quarters of a pixel as well.
    var origin = (world * vec4<f32>(0.0, 0.0, 0.0, 1.0)).xy;
    let placed = world * vec4<f32>(in.start, 0.0, 1.0);
    let start = common__round_half_even((placed.xy - origin) * 4.0) / 4.0;
    let end = common__round_half_even(((world * vec4<f32>(in.end, 0.0, 1.0)).xy - origin) * 4.0) / 4.0;
    let previous = common__round_half_even(((world * vec4<f32>(in.previous, 0.0, 1.0)).xy - origin) * 4.0) / 4.0;
    if (supersampled) {
        origin = floor(origin * 4.0 + 0.001) / 4.0;
    }

    let along = end - start;
    var corner = start + origin;

    if (supersampled || in.half_width > 2.0) {
        let normal = band_normal(along, in.half_width, of_curve);

        // Horizontal and vertical segments of strokes that are 1, 2 or 3 pixels wide are put
        // on whole pixels: between two pixels if the stroke is 2 pixels wide, and in the
        // middle of a pixel otherwise.
        if (part < JOIN && (in.half_width == 2.0 || in.half_width == 4.0 || in.half_width == 6.0)) {
            let middle = select(0.5, 0.0, in.half_width == 4.0);
            let aligned = floor(corner + 0.5 - middle) + middle;
            corner = select(corner, aligned, is_pixel_aligned(along));
        }

        if (part < ROUND_END) {
            corner += normal * in.side / 4.0;
        } else if (part < JOIN) {
            let size = abs(normal);
            if (in.half_width > 2.0) {
                let angle = f32(part - ROUND_END) * radians(22.5);
                corner += common__round_half_even(vec2<f32>(cos(angle), sin(angle)) * in.half_width) / 4.0;
            } else if (size.x != size.y && size.x != 0.0 && size.y != 0.0) {
                // A stroke that is 1 pixel wide only has round ends if its band is neither
                // straight nor diagonal. They go through the eight points that the normal
                // could be, in each octant.
                let octant = (part - ROUND_END) / 2;
                var point = select(size, size.yx, (octant & 3) == 0 || (octant & 3) == 3);
                point.x = select(point.x, -point.x, octant >= 2 && octant <= 5);
                point.y = select(point.y, -point.y, octant >= 4);
                corner += point / 4.0;
            }
        } else {
            // The gap between this band and that of the previous segment is filled with a
            // triangle on each side, unless one of the segments was put on whole pixels.
            let normal_before = band_normal(start - previous, in.half_width, of_curve);
            let side = select(1.0, -1.0, part >= JOIN + 3);
            let which = (part - JOIN) % 3;
            if (!any(is_pixel_aligned(along)) && !any(is_pixel_aligned(start - previous))) {
                if (which == 1) {
                    corner += normal_before * side / 4.0;
                } else if (which == 2) {
                    corner += normal * side / 4.0;
                }
            }
        }
    } else if (part < ROUND_END) {
        // Without supersampling, we only draw strokes that are 1 pixel wide differently:
        // their band is 1 pixel wide measured horizontally or vertically, whichever
        // is closer to the normal.
        let reach = abs(along);
        corner = select(corner, floor(corner) + 0.5, is_pixel_aligned(along));
        if (reach.x >= reach.y) {
            corner.y += sign(along.x) * 0.5 * in.side;
        } else {
            corner.x -= sign(along.y) * 0.5 * in.side;
        }
    }

    if (supersampled) {
        // See `common__to_clip_space`.
        corner += vec2<f32>(1.0 / 256.0, 0.5 / common__globals.sample_grid.x);
    }

    let pos = common__globals.global_matrix * vec4<f32>(corner, placed.z, placed.w);
    let color = saturate(in.color * transforms[instanceIndex].mult_color + transforms[instanceIndex].add_color);
    return VertexOutput(pos, vec4<f32>(color.rgb * color.a, color.a));
}

@fragment
fn main_fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    return in.color;
}
