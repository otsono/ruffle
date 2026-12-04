/// Common WGSL shared among many Ruffle shaders.
/// This is prepended to a lot of shaders at runtime before compiling them.
/// The `common__` identifier prefix serves as pseudo-namespacing.

/// Global uniforms that are constant throughout a frame.
struct common__Globals {
    // The view matrix determined by the viewport and stage.
    global_matrix: mat4x4<f32>,

    // How many samples a pixel holds along each axis when the target is
    // supersampled, in the first component; zero when it is not.
    sample_grid: vec4<f32>,
};

/// Transform uniforms that are changed per object.
struct common__Transforms {
    /// The world matrix that transforms this object into stage space.
    world_matrix: mat4x4<f32>,

    /// The multiplicative color transform of this object.
    mult_color: vec4<f32>,

    /// The additive color transform of this object.
    add_color: vec4<f32>,
};

/// The vertex format shared among most shaders.
struct common__VertexInput {
    /// The position of the vertex in object space.
    @location(0) position: vec2<f32>,
};

struct common__VertexInputUv {
    @location(0) position: vec2<f32>,
    @location(1) uv: vec3<f32>,
};

/// Common uniform layout shared by all shaders.
@group(0) @binding(0) var<uniform> common__globals: common__Globals;

/// Rounds to the nearest whole number, and a half to the even one, as Flash Player does.
/// The built-in `round` is left to the backend where a half is concerned.
fn common__round_half_even(value: vec2<f32>) -> vec2<f32> {
    let nearest = floor(value + 0.5);
    let is_half = select(vec2<f32>(0.0), vec2<f32>(1.0), fract(value) == vec2<f32>(0.5));
    let is_odd = nearest - 2.0 * floor(nearest * 0.5);
    return nearest - is_half * is_odd;
}

/// Takes a position in object space to clip space, through the object's world matrix.
///
/// On a supersampled target the position is put where Flash Player's rasterizer has it. A
/// point is rounded to the grid of samples before the object is moved into place, and the
/// move itself is rounded down to that grid. A sample then belongs to a shape that covers
/// the top of its row, not the middle.
fn common__to_clip_space(world_matrix: mat4x4<f32>, position: vec4<f32>) -> vec4<f32> {
    var placed = world_matrix * position;
    let grid = common__globals.sample_grid.x;
    if (grid > 0.0) {
        let origin = (world_matrix * vec4<f32>(0.0, 0.0, 0.0, 1.0)).xy;
        placed = vec4<f32>(
            common__round_half_even((placed.xy - origin) * grid) / grid
                + floor(origin * grid + 0.001) / grid
                // An edge that crosses a row exactly between two samples takes the one
                // after it more often than not, hence the nudge across.
                + vec2<f32>(1.0 / 256.0, 0.5 / grid),
            placed.z,
            placed.w
        );
    }
    return common__globals.global_matrix * placed;
}

/// Gives the coordinates a fill is to be looked up at for a sample, on a target with `grid`
/// samples to a pixel along each axis. A pixel has one color, however many of its samples a
/// shape covers, and the fill stays where it is when the edges of its shape are moved onto
/// the samples: so they are the coordinates of the middle of the pixel, going by `stage`,
/// which is where the sample would be on the stage had nothing been moved.
fn common__uv_of_pixel(uv: vec2<f32>, stage: vec2<f32>, position: vec4<f32>, grid: f32) -> vec2<f32> {
    let across = dpdx(uv);
    let down = dpdy(uv);
    if (grid <= 0.0) {
        return uv;
    }
    let middle = floor(position.xy / grid) + vec2<f32>(0.5);
    let offset = (middle - stage) * grid;
    return uv + across * offset.x + down * offset.y;
}

/// Converts a color from linear to sRGB color space.
fn common__linear_to_srgb(linear_: vec4<f32>) -> vec4<f32> {
    var rgb: vec3<f32> = linear_.rgb;
    if (linear_.a > 0.0) {
        rgb = rgb / linear_.a;
    }
    let a = 12.92 * rgb;
    let b = 1.055 * pow(rgb, vec3<f32>(1.0 / 2.4)) - 0.055;
    let c = step(vec3<f32>(0.0031308), rgb);
    return vec4<f32>(mix(a, b, c) * linear_.a, linear_.a);
}

/// Converts a color from sRGB to linear color space.
fn common__srgb_to_linear(srgb: vec4<f32>) -> vec4<f32> {
    var rgb: vec3<f32> = srgb.rgb;
    if (srgb.a > 0.0) {
        rgb = rgb / srgb.a;
    }
    let a = rgb / 12.92;
    let b = pow((rgb + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    let c = step(vec3<f32>(0.04045), rgb);
    return vec4<f32>(mix(a, b, c) * srgb.a, srgb.a);
}
