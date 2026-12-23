// breve: a control's glass, over a copy of the frame drawn so far beneath it. The Windows renderer
// has the same shader line for line (gpui_renderer_d3d11/src/shaders.hlsl), so the two look alike.
struct Glass {
    bounds: vec4<f32>,   // x, y, width, height in the frame, px
    source: vec4<f32>,   // the copy's place in the frame (x, y) and its size, px
    tint: vec4<f32>,
    radius: f32,
    scale: f32,
    frost: f32,          // 0 clear to 1 frosted
    opacity: f32,
}
@group(0) @binding(0) var behind: texture_2d<f32>;
@group(0) @binding(1) var linear_clamp: sampler;
@group(0) @binding(2) var<uniform> glass: Glass;

@vertex
fn vs_glass(@builtin(vertex_index) id: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((id << 1u) & 2u), f32(id & 2u));
    return vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

fn read(px: vec2<f32>) -> vec4<f32> {
    let at = clamp(px - glass.source.xy, vec2<f32>(0.5), glass.source.zw - 0.5);
    return textureSampleLevel(behind, linear_clamp, at / vec2<f32>(textureDimensions(behind)), 0.0);
}

// A Gaussian of `blur` px, as taps on a golden-angle spiral out to two deviations.
fn blurred(px: vec2<f32>, blur: f32) -> vec4<f32> {
    if (blur < 0.3) {
        return read(px);
    }
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var i = 0; i < 32; i++) {
        let r = 2.0 * blur * sqrt((f32(i) + 0.5) / 32.0);
        let a = f32(i) * 2.39996323;
        let weight = exp(-0.5 * (r * r) / (blur * blur));
        sum += read(px + r * vec2<f32>(cos(a), sin(a))) * weight;
        total += weight;
    }
    return sum / total;
}

@fragment
fn fs_glass(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let half_size = glass.bounds.zw * 0.5;
    let span = min(half_size.x, half_size.y);
    let radius = min(glass.radius, span);
    let p = frag.xy - glass.bounds.xy - half_size;
    let q = abs(p) - half_size + radius;
    let corner = max(q, vec2<f32>(0.0));
    let depth = radius - length(corner) - min(max(q.x, q.y), 0.0);
    let coverage = clamp(depth + 0.5, 0.0, 1.0) * glass.opacity;

    // Out from the nearest edge: along the corner's arc, or straight at a flat side.
    var normal = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), q.x > q.y);
    if (length(corner) > 0.0001) {
        normal = normalize(corner);
    }
    normal *= select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));

    // A dome's edge: the middle is flat, and light bends hard only in the last of the
    // rim, from further in, so the edge shows what is near the middle squeezed and mirrored.
    let bevel = min(mix(7.0, 6.0, glass.frost) * glass.scale, span * 0.85);
    let rim = 1.0 - clamp(depth / bevel, 0.0, 1.0);
    let bend = 1.0 - sqrt(1.0 - min(rim * rim, 0.9999));
    let reach = normal * bend * min(span * mix(1.3, 1.1, glass.frost), 18.0 * glass.scale);
    let split = mix(0.07, 0.03, glass.frost);
    let blur = mix(0.25, 1.6, glass.frost) * glass.scale;
    // It makes what is under it a little smaller, so a track wider than the lens is tall still
    // shows its edges.
    let under = frag.xy + p * 0.3 - reach;
    let middle = blurred(under, blur);
    var color = middle.rgb;
    if (bend > 0.02) {
        color.r = blurred(under + reach * split, blur).r;
        color.b = blurred(under - reach * split, blur).b;
    }
    var alpha = middle.a;
    let luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
    color = clamp(mix(vec3<f32>(luma), color, 1.1), vec3<f32>(0.0), vec3<f32>(alpha));

    color = mix(color, glass.tint.rgb, glass.tint.a);
    alpha = mix(alpha, 1.0, glass.tint.a);

    // A hairline of light runs round the rim, brightest where it faces the light above left and,
    // through the glass, straight across from there, with a soft glow inside it.
    let facing = abs(dot(normal, normalize(vec2<f32>(-0.55, -0.85))));
    let inside = max(depth, 0.0) / glass.scale;
    let hairline = 1.0 - smoothstep(0.6, 1.5, inside);
    let glow = 0.20 * rim * rim * rim * facing * facing;
    let light = clamp(hairline * (0.30 + 0.60 * pow(facing, 2.5)) + glow, 0.0, 1.0);
    color = mix(color, vec3<f32>(1.0), light);
    alpha = mix(alpha, 1.0, light);

    return mix(read(frag.xy), vec4<f32>(color, alpha), coverage);
}
