// Adapted from gl-transitions (MIT License) - Dreamy
struct TransitionUniforms {
    progress: f32,
    width: f32,
    height: f32,
    ratio: f32,
    p0: f32,
    p1: f32,
    p2: f32,
    p3: f32,
};

@group(0) @binding(0) var<uniform> u: TransitionUniforms;
@group(0) @binding(1) var from_tex: texture_2d<f32>;
@group(0) @binding(2) var to_tex: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;

struct VertexOutput {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32((idx << 1u) & 2u) * 2.0 - 1.0;
    let y = 1.0 - f32(idx & 2u) * 2.0;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>((x + 1.0) * 0.5, (1.0 - y) * 0.5);
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = clamp(u.progress, 0.0, 1.0);
    let shimmer = sin(p * 3.14159265) * 0.025;
    let offset = vec2<f32>(
        sin(in.uv.y * 18.0 + p * 6.28318) * shimmer,
        cos(in.uv.x * 14.0 + p * 6.28318) * shimmer * 0.5,
    );
    let suv = clamp(in.uv + offset, vec2<f32>(0.0), vec2<f32>(1.0));
    let a = textureSampleLevel(from_tex, samp, suv, 0.0);
    let b = textureSampleLevel(to_tex, samp, suv, 0.0);
    let bloom = sin(p * 3.14159265) * 0.12;
    return clamp(mix(a, b, smoothstep(0.0, 1.0, p)) + vec4<f32>(bloom, bloom, bloom, 0.0), vec4<f32>(0.0), vec4<f32>(1.0));
}
