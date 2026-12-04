/// Common WGSL shared among many Ruffle shaders.
/// This is prepended to a lot of shaders at runtime before compiling them.
/// The `common__` identifier prefix serves as pseudo-namespacing.

/// Global uniforms that are constant throughout a frame.
struct common__Globals {
    // The view matrix determined by the viewport and stage.
    global_matrix: mat4x4<f32>,

    // The number of samples per pixel along each axis if the target is
    // supersampled, or zero. Only the first component is used.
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

/// Rounds to the nearest integer, with ties to even, like Flash Player does.
/// The built-in `round` may round ties either way, depending on the backend.
fn common__round_half_even(value: vec2<f32>) -> vec2<f32> {
    let nearest = floor(value + 0.5);
    let is_half = select(vec2<f32>(0.0), vec2<f32>(1.0), fract(value) == vec2<f32>(0.5));
    let is_odd = nearest - 2.0 * floor(nearest * 0.5);
    return nearest - is_half * is_odd;
}

/// Transforms a position from object space to clip space.
///
/// On a supersampled target, this puts the position where Flash Player's rasterizer
/// would: it is rounded to the sample grid before the object is translated, and the
/// translation is rounded down to the grid. A sample is then covered by a shape that
/// covers the top of its row, not the center.
fn common__to_clip_space(world_matrix: mat4x4<f32>, position: vec4<f32>) -> vec4<f32> {
    var placed = world_matrix * position;
    let grid = common__globals.sample_grid.x;
    if (grid > 0.0) {
        let origin = (world_matrix * vec4<f32>(0.0, 0.0, 0.0, 1.0)).xy;
        placed = vec4<f32>(
            common__round_half_even((placed.xy - origin) * grid) / grid
                + floor(origin * grid + 0.001) / grid
                // Flash Player rounds ties between two samples to even. We can't do that,
                // but rounding them up is closer than rounding them down.
                + vec2<f32>(1.0 / 256.0, 0.5 / grid),
            placed.z,
            placed.w
        );
    }
    return common__globals.global_matrix * placed;
}

/// Returns the UV of the center of the pixel that a sample belongs to.
///
/// Flash Player colors a pixel once, however many of its samples a shape covers.
/// `stage` is the stage position that `uv` belongs to, and `grid` is the number
/// of samples per pixel along each axis, or zero.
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
