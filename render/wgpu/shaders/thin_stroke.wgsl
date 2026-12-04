/// Shader used for drawing strokes too thin to be drawn at their own width.
///
/// Flash Player draws such a stroke one pixel thick, measured straight up or straight across,
/// with flat ends. Where a segment of it is level or upright and more than three pixels long,
/// the line is put on whole pixels instead of across two.

// NOTE: The `common.wgsl` source is prepended to this before compilation.

struct VertexInput {
    /// The end of the segment this corner of its quad is at, and the other end.
    @location(0) near: vec2<f32>,
    @location(1) far: vec2<f32>,
    /// The side of the segment the corner is on.
    @location(2) side: f32,
    @location(3) color: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@group(1) @binding(0) var<uniform> transforms: array<common__Transforms, max_transforms>;

/// The nearest quarter of a pixel, which is as fine as Flash Player places a point.
fn quarter(point: vec2<f32>) -> vec2<f32> {
    return floor(point * 4.0 + 0.5) / 4.0;
}

@vertex
fn main_vertex(in: VertexInput, @builtin(instance_index) instanceIndex: u32) -> VertexOutput {
    let world = transforms[instanceIndex].world_matrix;
    // The world matrix gives pixels. A point is rounded before the object is moved into place,
    // not after.
    let origin = world * vec4<f32>(0.0, 0.0, 0.0, 1.0);
    let placed = world * vec4<f32>(in.near, 0.0, 1.0);
    var here = quarter(placed.xy - origin.xy) + origin.xy;
    let there = quarter((world * vec4<f32>(in.far, 0.0, 1.0)).xy - origin.xy) + origin.xy;

    let along = there - here;
    let reach = abs(along);
    if (reach.y == 0.0 && reach.x > 3.0) {
        here.y = floor(here.y) + 0.5;
    } else if (reach.x == 0.0 && reach.y > 3.0) {
        here.x = floor(here.x) + 0.5;
    }

    // The line is a pixel thick measured straight up or straight across, whichever it runs
    // less along, so a sloping one is thinner than a pixel across its own width.
    var across = vec2<f32>(0.0, 0.0);
    if (reach.x >= reach.y) {
        across.y = sign(along.x);
    } else {
        across.x = -sign(along.y);
    }
    let corner = here + across * 0.5 * in.side;

    let pos = common__globals.global_matrix * vec4<f32>(corner, placed.z, placed.w);
    let color = saturate(in.color * transforms[instanceIndex].mult_color + transforms[instanceIndex].add_color);
    return VertexOutput(pos, vec4<f32>(color.rgb * color.a, color.a));
}

@fragment
fn main_fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    return in.color;
}
