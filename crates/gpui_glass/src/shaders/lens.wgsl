// The lens glass: what is behind a window, bent by a soft round bevel at its edges,
// blurred, saturated and lit along its rim. Ported line for line from the Windows lens
// (lens.hlsl), so the two look the same.
@group(0) @binding(0) var behind: texture_2d<f32>;
@group(0) @binding(1) var linear_clamp: sampler;

struct Params {
    source_size: vec2<f32>,  // the screen read, px
    origin: vec2<f32>,       // the window's top-left inside it, px
    outline: vec4<f32>,      // x, y, width, height in window px
    radius: f32,
    scale: f32,
    bevel: f32,              // how far in the bevel curves, logical px; 0 for a clear panel
    bending: f32,            // how much it bends, 1 as made
    blur: f32,               // the blur's standard deviation, px
    fringe: f32,             // how much its colours split where it bends, 1 as made
    capsule_blur: f32,       // the page capsule's own, px
    melted: f32,             // the drop: 0 solid, not here yet, to 1 glass
    capsule: vec4<f32>,      // x, y, width, height in window px; none has no height
    drop: vec4<f32>,         // the same, of the drop held over the capsule
    finish: vec4<f32>,       // how much light, shade and colour it has, 1 as made
    petals: vec4<f32>,       // how many round the panel's middle, the first's angle, and their band, px;
                             // none for a form of its own, which is `held`, bent as far in as petal.y
    petal: vec4<f32>,        // half the gap between two, their corners, the middle's radius, px, and
                             // how far the middle runs into them
    held: vec4<f32>,         // corners of the drop held over them, and how far it runs into them, px
    held_round: vec4<f32>,   // a circle that holds it: its middle and radius, px
    outline_held: array<vec4<f32>, 32>, // those corners, from the middle, px
}
@group(0) @binding(2) var<uniform> params: Params;

@vertex
fn vs(@builtin(vertex_index) id: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((id << 1u) & 2u), f32(id & 2u));
    return vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

fn shape(p: vec2<f32>, box: vec4<f32>, radius: f32) -> f32 {
    let half_size = box.zw * 0.5;
    let q = abs(p - box.xy - half_size) - half_size + radius;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

// Out from the nearest edge.
fn outward(p: vec2<f32>, box: vec4<f32>, radius: f32) -> vec2<f32> {
    let x = vec2<f32>(1.0, 0.0);
    let y = vec2<f32>(0.0, 1.0);
    return normalize(vec2<f32>(
        shape(p + x, box, radius) - shape(p - x, box, radius),
        shape(p + y, box, radius) - shape(p - y, box, radius),
    ) + vec2<f32>(1e-5));
}

// A Gaussian of `blur`, as taps on a golden-angle spiral out to two deviations, each read from
// a mip level whose texels are about half a deviation: a grid of taps would line up with fine
// patterns behind and keep them.
const TAPS: i32 = 16;

fn blurred(px: vec2<f32>, blur: f32) -> vec3<f32> {
    let lod = max(log2(blur * 0.5), 0.0);
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = 0; i < TAPS; i++) {
        let r = 2.0 * blur * sqrt((f32(i) + 0.5) / f32(TAPS));
        let a = f32(i) * 2.39996323;
        let at = clamp(
            px + r * vec2<f32>(cos(a), sin(a)),
            vec2<f32>(0.5),
            params.source_size - vec2<f32>(0.5),
        );
        let weight = exp(-0.5 * (r * r) / (blur * blur));
        sum += textureSampleLevel(behind, linear_clamp, at / params.source_size, lod).rgb * weight;
        total += weight;
    }
    return sum / total;
}

// How far the very edge of a soft bevel bends, logical px, and how much its colours split, as a share
// of that.
const STRENGTH: f32 = 34.0;
const DISPERSION: f32 = 0.08;
// The brightest soft glass shows what is behind it, so white text reads over a white window. What is
// well under it shows as it is.
const BRIGHTEST: f32 = 0.3;

// The window's own shape: soft glass.
fn soft_glass(p: vec2<f32>) -> vec4<f32> {
    let d = shape(p, params.outline, params.radius);
    let alpha = clamp(0.5 - d, 0.0, 1.0);
    if alpha <= 0.0 {
        return vec4<f32>(0.0);
    }

    let normal = outward(p, params.outline, params.radius);

    // 1 at the edge, 0 where the bevel meets the flat face. A soft round bevel bends gently
    // from far in and most at the edge.
    let rim = 1.0 - clamp(-d / (params.bevel * params.scale), 0.0, 1.0);
    let bend = rim * rim;
    let displacement = normal * bend * STRENGTH * params.bending * params.scale;

    let q = p + params.origin;
    var color: vec3<f32>;
    color.r = blurred(q + displacement * (1.0 + DISPERSION * params.fringe), params.blur).r;
    color.g = blurred(q + displacement, params.blur).g;
    color.b = blurred(q + displacement * (1.0 - DISPERSION * params.fringe), params.blur).b;

    let luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
    color = mix(vec3<f32>(luma), color, 1.35 * params.finish.z);
    let over = luma * luma / (BRIGHTEST * BRIGHTEST);
    color *= mix(1.0, pow(1.0 + over * over, -0.25), params.finish.y);

    // Light from above left: a soft bright rim, brighter where it faces the light, and a
    // darker inner rim on the far side for thickness.
    let light = normalize(vec2<f32>(-0.55, -0.85));
    let facing = clamp(dot(normal, light) * 0.5 + 0.5, 0.0, 1.0);
    color += pow(rim, 6.0) * (0.10 + 0.35 * facing * facing) * params.finish.x;
    color *= 1.0 - 0.15 * pow(rim, 3.0) * (1.0 - facing) * params.finish.y;

    return vec4<f32>(color * alpha, alpha);
}

// The page capsule, and the window switcher's panel: clear glass, as iOS's bars are. Its face shows
// what is behind it true and darker; its rim turns light inward, so what is near the edge shows
// again beyond it, mirrored.
fn clear_glass(p: vec2<f32>, box: vec4<f32>, radius: f32, blur: f32, held: f32) -> vec4<f32> {
    let d = shape(p, box, radius);
    if d >= 0.5 {
        return vec4<f32>(0.0);
    }
    return clear_face(p, d, outward(p, box, radius), radius, blur, held);
}

// The same at `d` from the nearest edge, which is out along `normal`, of a shape as thick at its rim
// as one of `radius`.
fn clear_face(p: vec2<f32>, d: f32, normal: vec2<f32>, radius: f32, blur: f32, held: f32) -> vec4<f32> {
    let alpha = clamp(0.5 - d, 0.0, 1.0);
    let rim = 1.0 - clamp(-d / (radius * 0.6), 0.0, 1.0);
    let bend = 1.0 - sqrt(max(1.0 - rim * rim, 0.0));
    let displacement = -normal * bend * radius * 1.1 * params.bending;

    let q = p + params.origin;
    var color = blurred(q + displacement, blur);
    if bend > 0.01 {
        color.r = blurred(q + displacement * (1.0 - 0.05 * params.fringe), blur).r;
        color.b = blurred(q + displacement * (1.0 + 0.05 * params.fringe), blur).b;
    }

    // The brighter it is behind, the more it is held down, so white icons read over white, and
    // smoke evens out what is left, so they read over text too. `held` is how much of both.
    let luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
    color = max(mix(vec3<f32>(luma), color, 1.15 * params.finish.z), vec3<f32>(0.0));
    color *= mix(1.0, 0.8 / (1.0 + 0.45 * luma), held * params.finish.y);
    color = mix(color, vec3<f32>(0.17), 0.12 * held * params.finish.y);

    // Lit from above: a hairline along the top and the bottom, giving way to shade at the ends.
    let inside = max(-d, 0.0) / params.scale;
    let hairline = 1.0 - smoothstep(0.3, 1.0, inside);
    let lit = normal.y * normal.y;
    color *= 1.0 - 0.25 * hairline * (1.0 - lit) * params.finish.y;
    let light = lit * (0.38 * hairline + 0.05 * exp(-inside / 2.0)) * params.finish.x;
    color = mix(color, vec3<f32>(1.0), light);
    return vec4<f32>(color * alpha, alpha);
}

fn capsule(p: vec2<f32>) -> vec4<f32> {
    return clear_glass(p, params.capsule, params.capsule.w * 0.5, params.capsule_blur, 1.0);
}

// The capsule over what is behind it.
fn under(p: vec2<f32>, blur: f32) -> vec3<f32> {
    let bar = capsule(p);
    if bar.a >= 1.0 {
        return bar.rgb;
    }
    return bar.rgb + blurred(p + params.origin, blur) * (1.0 - bar.a);
}

// Two shapes, running into each other over `by` px as two drops do.
fn joined(one: f32, other: f32, by: f32) -> f32 {
    let near = max(by - abs(one - other), 0.0) / max(by, 0.001);
    return min(one, other) - near * near * by * 0.25;
}

// A petal, `p` from the ring's middle and turned so that the petal is straight up.
fn petal(p: vec2<f32>) -> f32 {
    let half = 3.14159265 / params.petals.x;
    let out = length(p);
    let corner = min(params.petal.y, (params.petals.w - params.petals.z) * 0.5);
    let side = abs(p.x) * cos(half) + p.y * sin(half) + params.petal.x;
    let band = max(out - params.petals.w, params.petals.z - out);
    let q = vec2<f32>(side, band) + corner;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - corner;
}

fn turned(p: vec2<f32>, by: f32) -> vec2<f32> {
    return vec2<f32>(p.x * cos(by) + p.y * sin(by), p.y * cos(by) - p.x * sin(by));
}

fn held_corner(at: i32) -> vec2<f32> {
    let pair = params.outline_held[at / 2];
    return select(pair.zw, pair.xy, at % 2 == 0);
}

// How far the outline turns at a corner, outward more than none, as the slope of a curve through it.
// A sharp corner stays one.
fn outline_slope(before: vec2<f32>, corner: vec2<f32>, after: vec2<f32>) -> f32 {
    let one = corner - before;
    let next = after - corner;
    let turn = atan2(one.x * next.y - one.y * next.x, dot(one, next));
    return select(turn * 0.5, 0.0, abs(turn) > 0.6);
}

// The drop, a curve through its corners as gpui::Glass draws it.
fn held(p: vec2<f32>) -> f32 {
    let count = i32(params.held.x);
    var nearest = 1e12;
    var side = -1.0;
    var by = 0;
    var along = 0.0;
    var start = held_corner(count - 1);
    for (var i = 0; i < count; i++) {
        let to = held_corner(i);
        let edge = to - start;
        let w = p - start;
        let part = clamp(dot(w, edge) / max(dot(edge, edge), 0.0001), 0.0, 1.0);
        let off = w - edge * part;
        let apart = dot(off, off);
        if apart < nearest {
            nearest = apart;
            by = i;
            along = part;
        }
        if (start.y > p.y) != (to.y > p.y) && p.x < edge.x * w.y / edge.y + start.x {
            side = -side;
        }
        start = to;
    }
    let one = held_corner((by + count - 1) % count);
    let other = held_corner(by);
    let leaving = outline_slope(held_corner((by + count - 2) % count), one, other);
    let landing = outline_slope(one, other, held_corner((by + 1) % count));
    let back = 1.0 - along;
    let bulge = length(other - one) * along * back * (leaving * back + landing * along);
    return -side * sqrt(nearest) - bulge;
}

// Petals of glass round a round one, and the drop that runs into those it passes.
fn floating(p: vec2<f32>) -> f32 {
    var whole: f32;
    if params.petals.x < 1.0 {
        // Without petals it is a form of its own.
        whole = held(p);
    } else {
        whole = length(p) - params.petal.z;
        let width = 6.2831853 / params.petals.x;
        let angle = atan2(p.x, -p.y) - params.petals.y;
        let nearest = round(angle / width);
        let off = angle - nearest * width;
        let own = petal(turned(p, params.petals.y + nearest * width));
        let next = petal(turned(p, params.petals.y + (nearest + sign(off)) * width));
        whole = joined(min(own, next), whole, params.petal.w);
        let far = length(p - params.held_round.xy) - params.held_round.z;
        // Out of its reach, or deeper than any edge matters.
        if params.held.x >= 3.0 && far <= whole + params.held.y && whole >= -30.0 * params.scale {
            whole = joined(whole, held(p), params.held.y);
        }
    }
    return whole;
}

fn petals(at: vec2<f32>) -> vec4<f32> {
    let p = at - params.outline.xy - params.outline.zw * 0.5;
    let past = length(p - params.held_round.xy) > params.held_round.z + params.scale;
    if past && length(p) > max(params.petals.w, params.petal.z) + 24.0 * params.scale {
        return vec4<f32>(0.0);
    }
    let d = floating(p);
    if d >= 0.5 {
        return vec4<f32>(0.0);
    }
    let ring = params.petals.x >= 1.0;
    let thick = select(params.petal.y, 30.0 * params.scale, ring);
    var normal = vec2<f32>(0.0, 1.0);
    if d > -thick * 0.6 {
        let x = vec2<f32>(1.0, 0.0);
        let y = vec2<f32>(0.0, 1.0);
        normal = normalize(vec2<f32>(
            floating(p + x) - floating(p - x),
            floating(p + y) - floating(p - y),
        ) + vec2<f32>(1e-5));
    }
    // Darker than a panel, which GPUI fills under its words.
    let face = clear_face(at, d, normal, thick, params.blur, 1.0);
    return vec4<f32>(face.rgb * select(1.0, 1.0 - 0.24 * params.finish.y, ring), face.a);
}

// How much of what is round it the drop's edges show.
const SQUEEZE: f32 = 0.11;

// The drop its highlight turns into while held: a lens over the capsule and what is round it. It
// only bends them; GPUI draws its light and shade, and bends the icons in it (gpui::Glass).
fn drop(p: vec2<f32>) -> vec4<f32> {
    let radius = params.drop.w * 0.5;
    let d = shape(p, params.drop, radius);
    let alpha = clamp(0.5 - d, 0.0, 1.0) * min(params.melted * 4.0, 1.0);
    if alpha <= 0.0 {
        return vec4<f32>(0.0);
    }
    let along = max(-d, 0.0) / radius;
    let lip = max(1.0 - along / 0.12, 0.0);
    let squeeze = smoothstep(0.0, 0.32, along) * (1.0 - smoothstep(0.36, 0.92, along));
    let reach = outward(p, params.drop, radius) * radius * (SQUEEZE * squeeze - 0.15 * lip * lip) * params.bending;
    let blur = params.capsule_blur * mix(3.0, 0.5, params.melted);
    var color = under(p + reach, blur);
    if length(reach) > params.scale * 0.5 {
        color.r = under(p + reach * (1.0 - 0.12 * params.fringe), blur).r;
        color.b = under(p + reach * (1.0 + 0.12 * params.fringe), blur).b;
    }
    return vec4<f32>(color * alpha, alpha);
}

// A panel, or the petals in its place, over the pane its window can have too: the capsule, with the
// panel's corners. Nothing is read off it, so it is held down far less.
const PANE_HELD: f32 = 0.3;
fn over_pane(over: vec4<f32>, p: vec2<f32>) -> vec4<f32> {
    if over.a >= 1.0 || params.capsule.w <= 0.0 {
        return over;
    }
    return over + clear_glass(p, params.capsule, params.radius, params.blur, PANE_HELD) * (1.0 - over.a);
}

@fragment
fn fs(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    if params.petal.z > 0.0 || params.held.x >= 3.0 {
        return over_pane(petals(frag.xy), frag.xy);
    }
    if params.bevel <= 0.0 {
        return over_pane(clear_glass(frag.xy, params.outline, params.radius, params.blur, 1.0), frag.xy);
    }
    let over = soft_glass(frag.xy);
    if over.a >= 1.0 || params.capsule.w <= 0.0 {
        return over;
    }
    // The capsule and its drop slide out from under the window's shape.
    var bar = vec4<f32>(0.0);
    var held = vec4<f32>(0.0);
    if params.drop.w > 0.0 {
        held = drop(frag.xy);
    }
    if held.a < 1.0 {
        bar = capsule(frag.xy);
    }
    return over + (held + bar * (1.0 - held.a)) * (1.0 - over.a);
}
