// breve: a control's glass, over a copy of the frame drawn so far beneath it. The Windows renderer
// has the same shader line for line (gpui_renderer_d3d11/src/shaders.hlsl), so the two look alike.
struct Glass {
    bounds: vec4<f32>,   // x, y, width, height in the frame, px
    source: vec4<f32>,   // the copy's place in the frame (x, y) and its size, px
    tint: vec4<f32>,
    squeeze: f32,        // how much of what is around it its edges show
    scale: f32,
    frost: f32,          // 0 clear to 1 frosted
    opacity: f32,
    corners: vec4<f32>,  // the corners' radius, px, the outline's corners, how much it magnifies, and
                         // how much its colours split, 1 as made
    finish: vec4<f32>,   // how much it bends, and its light, shade and colour, 1 as made
    outline: array<vec4<f32>, 32>,  // those corners in the frame, px, two in each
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

fn outline_corner(at: i32) -> vec2<f32> {
    let pair = glass.outline[at / 2];
    return select(pair.xy, pair.zw, at % 2 == 1);
}

// How far the outline turns at a corner, outward more than none, as the slope of a curve through it.
// A sharp corner stays one.
fn outline_slope(before: vec2<f32>, corner: vec2<f32>, after: vec2<f32>) -> f32 {
    let one = corner - before;
    let next = after - corner;
    let turn = atan2(one.x * next.y - one.y * next.x, dot(one, next));
    return select(turn * 0.5, 0.0, abs(turn) > 0.6);
}

// The same as `inside`, for a glass with an outline of its own, `at` in the frame. It is a curve
// through the corners, which go round clockwise, so that no side of it is flat.
fn inside_outline(at: vec2<f32>, count: i32) -> vec3<f32> {
    var nearest = 1e12;
    var away = vec2<f32>(0.0, 1.0);
    var side = -1.0;
    var by = 0;
    var along = 0.0;
    var start = outline_corner(count - 1);
    for (var i = 0; i < count; i++) {
        let to = outline_corner(i);
        let edge = to - start;
        let w = at - start;
        let part = clamp(dot(w, edge) / max(dot(edge, edge), 0.0001), 0.0, 1.0);
        let off = w - edge * part;
        let apart = dot(off, off);
        if (apart < nearest) {
            nearest = apart;
            away = off;
            by = i;
            along = part;
        }
        // Crossing an edge on the way left goes in or out.
        if ((start.y > at.y) != (to.y > at.y) && at.x < edge.x * (at.y - start.y) / edge.y + start.x) {
            side = -side;
        }
        start = to;
    }
    let depth = sqrt(nearest);
    let one = outline_corner((by + count - 1) % count);
    let other = outline_corner(by);
    let leaving = outline_slope(outline_corner((by + count - 2) % count), one, other);
    let landing = outline_slope(one, other, outline_corner((by + 1) % count));
    if ((along <= 0.0 && leaving == 0.0) || (along >= 1.0 && landing == 0.0)) {
        return vec3<f32>(-side * away / max(depth, 0.001), side * depth);
    }
    let edge = other - one;
    let reach = max(length(edge), 0.0001);
    let back = 1.0 - along;
    let bulge = reach * along * back * (leaving * back + landing * along);
    let slope = leaving * back * (1.0 - 3.0 * along) + landing * along * (2.0 - 3.0 * along);
    let straight = vec2<f32>(edge.y, -edge.x) / reach;
    return vec3<f32>(normalize(straight - edge / reach * slope), side * depth + bulge);
}

// `p` from the middle of a glass: which way out from its nearest edge is, and how far in.
fn inside(p: vec2<f32>, half_size: vec2<f32>) -> vec3<f32> {
    if (glass.corners.y > 0.0) {
        return inside_outline(p + glass.bounds.xy + half_size, i32(glass.corners.y));
    }
    let radius = glass.corners.x;
    let q = abs(p) - half_size + radius;
    let corner = max(q, vec2<f32>(0.0));
    let depth = radius - length(corner) - min(max(q.x, q.y), 0.0);
    // Along the corner's arc, or straight at a flat side.
    var normal = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), q.x > q.y);
    if (length(corner) > 0.0001) {
        normal = normalize(corner);
    }
    normal *= select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    return vec3<f32>(normal, depth);
}

@fragment
fn fs_glass(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let half_size = glass.bounds.zw * 0.5;
    let middle_in = min(half_size.x, half_size.y);
    let span = min(2.0 * glass.corners.x, middle_in);
    let p = frag.xy - glass.bounds.xy - half_size;
    let shape = inside(p, half_size);
    let normal = shape.xy;
    let depth = shape.z;
    let coverage = clamp(depth + 0.5, 0.0, 1.0) * glass.opacity;

    // Outside, it stands over the frame: a thin dark outline, and a soft shadow under it.
    let below = inside(p - vec2<f32>(0.0, 3.5 * glass.scale), half_size).z / glass.scale;
    let outline = 0.35 * clamp(depth + 0.6 * glass.scale + 0.5, 0.0, 1.0);
    let dark = 1.0 - (1.0 - outline) * (1.0 - 0.15 * smoothstep(-6.0, 6.0, below));
    let shadow = min(dark * glass.finish.z, 1.0);
    let ground = mix(read(frag.xy), vec4<f32>(0.0, 0.0, 0.0, 1.0), shadow * glass.opacity);
    if (coverage <= 0.0) {
        return ground;
    }

    // The middle is flat. Its last rim turns back in and mirrors what is further in, and
    // before that it may show more of what is around it, squeezed.
    let along = max(depth, 0.0) / glass.corners.x;
    let lip = max(1.0 - max(depth, 0.0) / max(0.22 * span, 1.9 * glass.scale), 0.0);
    let squeeze = smoothstep(0.0, 0.32, along) * (1.0 - smoothstep(0.36, 0.92, along));
    let reach = normal * span * (glass.squeeze * squeeze - 0.45 * lip * lip) * mix(1.0, 0.5, glass.frost)
        * glass.finish.x;
    let shrink = 1.0 - 1.0 / glass.corners.z;
    let split = min(mix(0.06, 0.03, glass.frost) * glass.corners.w, (1.2 - shrink) * glass.scale / max(length(reach), 1.0));
    let seen = frag.xy - p * shrink * smoothstep(0.0, 0.7, along);
    // Where a magnified middle gives way to the edge, several pixels go into one: softened, or fine
    // text there would break into specks.
    let rise = clamp(along / 0.7, 0.0, 1.0);
    let squashed = length(p) * shrink * 6.0 * rise * (1.0 - rise) / (0.7 * glass.corners.x) + 4.0 * lip * shrink;
    let soft = min(0.35 * squashed, 2.5);
    let blur = max(mix(0.25 * clamp(length(reach), 0.0, 1.0), 3.0, glass.frost) * glass.scale, soft);
    let middle = blurred(seen + reach, blur);
    var color = middle.rgb;
    if (length(reach) * split > 0.1) {
        color.r = blurred(seen + reach * (1.0 - split), blur).r;
        color.b = blurred(seen + reach * (1.0 + split), blur).b;
    }
    var alpha = middle.a;
    let luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
    color = clamp(mix(vec3<f32>(luma), color, 1.1 * glass.finish.w), vec3<f32>(0.0), vec3<f32>(alpha));

    // Its own thickness shades it, from above and at the ends: less the flatter it is.
    let shade = 0.2 * glass.corners.x / middle_in * smoothstep(0.0, 0.25, along) * (1.0 - smoothstep(0.25, 0.95, along))
        * (1.0 - max(normal.y, 0.0)) * glass.finish.z;
    color = mix(color, glass.tint.rgb, glass.tint.a) * (1.0 - shade);
    alpha = mix(mix(alpha, 1.0, glass.tint.a), 1.0, shade);

    // Lit from above: a hairline, brightest along the top and the bottom.
    let lit = normal.y * normal.y;
    let hairline = 1.0 - smoothstep(0.3, 1.1, max(depth, 0.0) / glass.scale);
    let light = hairline * (0.07 + 0.26 * lit * lit) * glass.finish.y;
    color = mix(color, vec3<f32>(1.0), light);
    alpha = mix(alpha, 1.0, light);

    return mix(ground, vec4<f32>(color, alpha), coverage);
}
