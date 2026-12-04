/// Shader that takes a bitmap to and from a target that holds 4x4 samples for each
/// of its pixels: up, every sample of a pixel is that pixel; down, a pixel is the mean
/// of its samples.

// NOTE: The `common.wgsl` source is prepended to this before compilation.

@group(2) @binding(0) var texture: texture_2d<f32>;
@group(2) @binding(1) var texture_sampler: sampler;

@vertex
fn main_vertex(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4<f32> {
    // Fullscreen triangle, as in `copy.wgsl`.
    let uv = vec2<f32>(
        f32((vertex_index << 1u) & 2u),
        f32(vertex_index & 2u)
    );
    return vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

@fragment
fn main_fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let corner = vec2<i32>(floor(position.xy)) * 4;
    let first = textureLoad(texture, corner, 0);
    var sum = vec4<f32>(0.0);
    var same = true;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let sample = textureLoad(texture, corner + vec2<i32>(x, y), 0);
            sum += sample;
            same = same && all(sample == first);
        }
    }
    // A pixel that is the same all over keeps its color as it is.
    if (same) {
        return first;
    }
    // Flash Player rounds the mean down: one sample of sixteen gives 15, not 16.
    return floor(sum * (255.0 / 16.0) + 0.001) / 255.0;
}

@fragment
fn upsample_fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(texture, vec2<i32>(floor(position.xy / 4.0)), 0);
}
