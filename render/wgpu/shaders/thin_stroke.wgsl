/// Shader used for drawing strokes too thin to be drawn at their own width.
///
/// Flash Player draws each segment of such a stroke as a band about a pixel thick, whose
/// corners are whole quarters of a pixel from the ends of the segment. Where a segment is level
/// or upright and more than three pixels long, the band is put on whole pixels.

// NOTE: The `common.wgsl` source is prepended to this before compilation.

struct VertexInput {
    /// The end of the segment this vertex is at, and the other end.
    @location(0) near: vec2<f32>,
    @location(1) far: vec2<f32>,
    /// The side of the segment a corner of its band is on.
    @location(2) side: f32,
    @location(3) color: vec4<f32>,
    /// The point the stroke came to `near` from, for the corner there.
    @location(4) before: vec2<f32>,
    /// 0 for a corner of the band, 1 to 16 for the corners of the cap around `near`,
    /// 17 to 22 for the two wedges that fill the corner at `near`. 32 more for a segment that
    /// stands for a piece of a curve.
    @location(5) part: f32,
    /// Half of how wide the stroke is drawn, in quarters of a pixel: 2 for one pixel.
    @location(6) width: f32,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@group(1) @binding(0) var<uniform> transforms: array<common__Transforms, max_transforms>;

/// The nearest quarter of a pixel, which is as fine as Flash Player places a point.
fn quarter(point: vec2<f32>) -> vec2<f32> {
    return common__round_half_even(point * 4.0) / 4.0;
}

/// Half the width of the band Flash Player draws along a segment that runs by `along`
/// pixels, as a vector across it, in quarters of a pixel.
///
/// It is the segment's normal, two quarters long, with each part rounded to a whole quarter:
/// straight up for a gentle slope, one across and two up for a steeper one, one of each near
/// the diagonal. The direction is taken from the segment measured in half pixels, and a
/// segment too short to have one gives nothing. A piece of a curve is much shorter than the
/// pieces Flash Player cuts a curve into, so it goes by its own direction as it is.
fn half_band(along: vec2<f32>, of_curve: bool, width: f32) -> vec2<f32> {
    let quarters = along * 4.0;
    var halves = trunc((quarters + sign(quarters) * 0.01) / 2.0) * 2.0;
    if (of_curve) {
        halves = quarters;
    }
    let reach = length(halves);
    if (reach == 0.0) {
        return vec2<f32>(0.0, 0.0);
    }
    let size = common__round_half_even(abs(vec2<f32>(halves.y, halves.x)) * width / reach);
    var way = vec2<f32>(1.0, 1.0);
    if (quarters.y > 0.005) {
        way.x = -1.0;
    }
    if (quarters.x < -0.005) {
        way.y = -1.0;
    }
    return size * way;
}

@vertex
fn main_vertex(in: VertexInput, @builtin(instance_index) instanceIndex: u32) -> VertexOutput {
    let world = transforms[instanceIndex].world_matrix;
    // The world matrix gives pixels. A point is rounded before the object is moved into place,
    // not after. Where samples are finer than a pixel, the move is rounded down to them.
    var origin = world * vec4<f32>(0.0, 0.0, 0.0, 1.0);
    let placed = world * vec4<f32>(in.near, 0.0, 1.0);
    let unmoved_here = quarter(placed.xy - origin.xy);
    let unmoved_there = quarter((world * vec4<f32>(in.far, 0.0, 1.0)).xy - origin.xy);
    if (common__globals.sample_grid.x > 0.0) {
        origin = vec4<f32>(floor(origin.xy * 4.0 + 0.001) / 4.0, origin.z, origin.w);
    }
    var here = unmoved_here + origin.xy;
    let there = unmoved_there + origin.xy;

    let along = there - here;
    let reach = abs(along);
    var part = i32(round(in.part));
    let of_curve = part >= 32;
    if (of_curve) {
        part -= 32;
    }
    let width = max(round(in.width), 2.0);
    let level = reach.y == 0.0 && reach.x > 3.0;
    let upright = reach.x == 0.0 && reach.y > 3.0;
    var corner = here;

    let fine = common__globals.sample_grid.x > 0.0;
    if (fine || width > 2.0) {
        let band = half_band(along, of_curve, width);
        if (part <= 16) {
            // A level or upright segment of more than three pixels sits on whole pixels, if
            // it is one, two or three pixels wide: its middle between two rows if it is two
            // wide, in the middle of a row otherwise.
            if (width == 2.0 || width == 4.0 || width == 6.0) {
                var middle = 0.5;
                if (width == 4.0) {
                    middle = 0.0;
                }
                if (level) {
                    here.y = floor(here.y + 0.5 - middle) + middle;
                } else if (upright) {
                    here.x = floor(here.x + 0.5 - middle) + middle;
                }
            }
        }
        if (part == 0) {
            corner = here + band * in.side / 4.0;
        } else if (part <= 16) {
            let size = abs(band);
            if (width > 2.0) {
                // A wide stroke is round wherever a segment ends.
                let turn = f32(part - 1) * 0.39269908;
                corner = here + common__round_half_even(vec2<f32>(cos(turn), sin(turn)) * width) / 4.0;
            } else if (size.x != size.y && size.x != 0.0 && size.y != 0.0) {
                // Of the bands one pixel wide, only one that is neither straight nor diagonal
                // has its ends rounded off, with a cap through the eight points its corners
                // could be at.
                let eighth = (part - 1) / 2;
                var across = size;
                if ((eighth & 3) == 0 || (eighth & 3) == 3) {
                    across = size.yx;
                }
                if (eighth >= 2 && eighth <= 5) {
                    across.x = -across.x;
                }
                if (eighth >= 4) {
                    across.y = -across.y;
                }
                corner = here + across / 4.0;
            }
        } else {
            // The wedge between this band and the one of the segment before, on each side.
            let behind = quarter((world * vec4<f32>(in.before, 0.0, 1.0)).xy - origin.xy) + origin.xy;
            let band_before = half_band(here - behind, of_curve, width);
            // Segments that were put on whole pixels meet without one.
            let reach_before = abs(here - behind);
            let on_whole_pixels = level
                || upright
                || (reach_before.y == 0.0 && reach_before.x > 3.0)
                || (reach_before.x == 0.0 && reach_before.y > 3.0);
            var sign_of_side = 1.0;
            if (part >= 20) {
                sign_of_side = -1.0;
            }
            let which = (part - 17) % 3;
            if (on_whole_pixels) {
                corner = here;
            } else if (which == 1) {
                corner = here + band_before * sign_of_side / 4.0;
            } else if (which == 2) {
                corner = here + band * sign_of_side / 4.0;
            }
        }
        if (fine) {
            // A sample belongs to a shape that covers the top of its row, not the middle.
            corner.y += 0.5 / common__globals.sample_grid.x;
            // An edge that crosses a row exactly between two samples takes the one after it
            // more often than not.
            corner.x += 1.0 / 256.0;
        }
    } else if (part == 0) {
        if (reach.y == 0.0 && reach.x > 3.0) {
            here.y = floor(here.y) + 0.5;
        } else if (reach.x == 0.0 && reach.y > 3.0) {
            here.x = floor(here.x) + 0.5;
        }

        // Without samples finer than a pixel the band is a pixel thick measured straight up
        // or straight across, whichever the segment runs less along.
        var across = vec2<f32>(0.0, 0.0);
        if (reach.x >= reach.y) {
            across.y = sign(along.x);
        } else {
            across.x = -sign(along.y);
        }
        corner = here + across * 0.5 * in.side;
    }

    let pos = common__globals.global_matrix * vec4<f32>(corner, placed.z, placed.w);
    let color = saturate(in.color * transforms[instanceIndex].mult_color + transforms[instanceIndex].add_color);
    return VertexOutput(pos, vec4<f32>(color.rgb * color.a, color.a));
}

@fragment
fn main_fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    return in.color;
}
