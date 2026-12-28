// The lens glass: what is behind a window, bent by a soft round bevel at its edges,
// blurred, saturated and lit along its rim.
Texture2D behind : register(t0);
SamplerState linear_clamp : register(s0);

cbuffer Params : register(b0) {
    float2 source_size;  // the screen read, px
    float2 origin;       // the window's top-left inside it, px
    float4 outline;      // x, y, width, height in window px
    float radius;
    float scale;
    float bevel;         // how far in the bevel curves, logical px; 0 for a clear panel
    float bending;       // how much it bends, 1 as made
    float blur;          // the blur's standard deviation, px
    float fringe;        // how much its colours split where it bends, 1 as made
    float capsule_blur;  // the page capsule's own, px
    float melted;        // the drop: 0 solid, not here yet, to 1 glass
    float4 capsule;      // x, y, width, height in window px; none has no height
    float4 drop;         // the same, of the drop held over the capsule
    float4 finish;       // how much light, shade and colour it has, 1 as made
    float4 petals;       // how many round the panel's middle, the first's angle, and their band, px;
                         // none for a form of its own, which is `held`, bent as far in as petal.y
    float4 petal;        // half the gap between two, their corners, the middle's radius, px, and
                         // how far the middle runs into them
    float4 held;         // corners of the drop held over them, and how far it runs into them, px
    float4 held_round;   // a circle that holds it: its middle and radius, px
    float4 outline_held[32]; // those corners, from the middle, px
};

struct Vertex { float4 pos : SV_Position; };

Vertex vs(uint id : SV_VertexID) {
    Vertex o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}

float shape(float2 p, float4 box, float corner) {
    float2 half_size = box.zw * 0.5;
    float2 q = abs(p - box.xy - half_size) - half_size + corner;
    return length(max(q, 0)) + min(max(q.x, q.y), 0) - corner;
}

// Out from the nearest edge.
float2 outward(float2 p, float4 box, float corner) {
    float2 x = float2(1, 0);
    float2 y = float2(0, 1);
    return normalize(float2(
        shape(p + x, box, corner) - shape(p - x, box, corner),
        shape(p + y, box, corner) - shape(p - y, box, corner)) + 1e-5);
}

// A Gaussian of `blur`, as taps on a golden-angle spiral out to two deviations, each read from
// a mip level whose texels are about half a deviation: a grid of taps would line up with fine
// patterns behind and keep them.
static const int TAPS = 16;

float3 blurred(float2 px, float blur) {
    float lod = max(log2(blur * 0.5), 0);
    float3 sum = 0;
    float total = 0;
    [unroll] for (int i = 0; i < TAPS; i++) {
        float r = 2 * blur * sqrt((i + 0.5) / TAPS);
        float a = i * 2.39996323;
        float2 at = clamp(px + r * float2(cos(a), sin(a)), 0.5, source_size - 0.5);
        float weight = exp(-0.5 * (r * r) / (blur * blur));
        sum += behind.SampleLevel(linear_clamp, at / source_size, lod).rgb * weight;
        total += weight;
    }
    return sum / total;
}

// How far the very edge of a soft bevel bends, logical px, and how much its colours split, as a share
// of that.
static const float STRENGTH = 34.0;
static const float DISPERSION = 0.08;
// The brightest soft glass shows what is behind it, so white text reads over a white window. What is
// well under it shows as it is.
static const float BRIGHTEST = 0.3;

// The window's own shape: soft glass.
float4 soft_glass(float2 p) {
    float d = shape(p, outline, radius);
    float alpha = saturate(0.5 - d);
    if (alpha <= 0) return 0;

    float2 normal = outward(p, outline, radius);

    // 1 at the edge, 0 where the bevel meets the flat face. A soft round bevel bends gently
    // from far in and most at the edge.
    float rim = 1 - saturate(-d / (bevel * scale));
    float bend = rim * rim;
    float2 displacement = normal * bend * STRENGTH * bending * scale;

    float2 q = p + origin;
    float3 color;
    color.r = blurred(q + displacement * (1 + DISPERSION * fringe), blur).r;
    color.g = blurred(q + displacement, blur).g;
    color.b = blurred(q + displacement * (1 - DISPERSION * fringe), blur).b;

    float luma = dot(color, float3(0.2126, 0.7152, 0.0722));
    color = lerp(luma, color, 1.35 * finish.z);
    float over = luma * luma / (BRIGHTEST * BRIGHTEST);
    color *= lerp(1, pow(1 + over * over, -0.25), finish.y);

    // Light from above left: a soft bright rim, brighter where it faces the light, and a
    // darker inner rim on the far side for thickness.
    float2 light = normalize(float2(-0.55, -0.85));
    float facing = saturate(dot(normal, light) * 0.5 + 0.5);
    color += pow(rim, 6) * (0.10 + 0.35 * facing * facing) * finish.x;
    color *= 1 - 0.15 * pow(rim, 3) * (1 - facing) * finish.y;

    return float4(color * alpha, alpha);
}

// The page capsule, and the window switcher's panel: clear glass, as iOS's bars are. Its face shows
// what is behind it true and darker; its rim turns light inward, so what is near the edge shows
// again beyond it, mirrored. At `d` from the nearest edge, which is out along `normal`, of a shape
// as thick at its rim as one of `corner`.
float4 clear_face(float2 p, float d, float2 normal, float corner, float amount, float held) {
    float alpha = saturate(0.5 - d);
    float rim = 1 - saturate(-d / (corner * 0.6));
    float bend = 1 - sqrt(max(1 - rim * rim, 0));
    float2 displacement = -normal * bend * corner * 1.1 * bending;

    float2 q = p + origin;
    float3 color = blurred(q + displacement, amount);
    if (bend > 0.01) {
        color.r = blurred(q + displacement * (1 - 0.05 * fringe), amount).r;
        color.b = blurred(q + displacement * (1 + 0.05 * fringe), amount).b;
    }

    // The brighter it is behind, the more it is held down, so white icons read over white, and
    // smoke evens out what is left, so they read over text too. `held` is how much of both.
    float luma = dot(color, float3(0.2126, 0.7152, 0.0722));
    color = max(lerp(luma, color, 1.15 * finish.z), 0);
    color *= lerp(1, 0.8 / (1 + 0.45 * luma), held * finish.y);
    color = lerp(color, 0.17, 0.12 * held * finish.y);

    // Lit from above: a hairline along the top and the bottom, giving way to shade at the ends.
    float inside = max(-d, 0) / scale;
    float hairline = 1 - smoothstep(0.3, 1.0, inside);
    float lit = normal.y * normal.y;
    color *= 1 - 0.25 * hairline * (1 - lit) * finish.y;
    float light = lit * (0.38 * hairline + 0.05 * exp(-inside / 2)) * finish.x;
    color = lerp(color, 1, light);
    return float4(color * alpha, alpha);
}

float4 clear_glass(float2 p, float4 box, float corner, float amount, float held) {
    float d = shape(p, box, corner);
    if (d >= 0.5) return 0;
    return clear_face(p, d, outward(p, box, corner), corner, amount, held);
}

float4 capsule_glass(float2 p) {
    return clear_glass(p, capsule, capsule.w * 0.5, capsule_blur, 1);
}

// The capsule over what is behind it.
float3 under(float2 p, float amount) {
    float4 bar = capsule_glass(p);
    if (bar.a >= 1) return bar.rgb;
    return bar.rgb + blurred(p + origin, amount) * (1 - bar.a);
}

// Two shapes, running into each other over `by` px as two drops do.
float joined(float one, float other, float by) {
    float near = max(by - abs(one - other), 0) / max(by, 0.001);
    return min(one, other) - near * near * by * 0.25;
}

// A petal, `p` from the ring's middle and turned so that the petal is straight up.
float petal_shape(float2 p) {
    float half_width = 3.14159265 / petals.x;
    float out_by = length(p);
    float corner = min(petal.y, (petals.w - petals.z) * 0.5);
    float side = abs(p.x) * cos(half_width) + p.y * sin(half_width) + petal.x;
    float band = max(out_by - petals.w, petals.z - out_by);
    float2 q = float2(side, band) + corner;
    return length(max(q, 0)) + min(max(q.x, q.y), 0) - corner;
}

float2 turned(float2 p, float by) {
    return float2(p.x * cos(by) + p.y * sin(by), p.y * cos(by) - p.x * sin(by));
}

float2 held_corner(uint at) {
    float4 pair = outline_held[at / 2];
    return at % 2 == 0 ? pair.xy : pair.zw;
}

// How far the outline turns at a corner, outward more than none, as the slope of a curve through it.
// A sharp corner stays one.
float outline_slope(float2 before, float2 corner, float2 after) {
    float2 one = corner - before;
    float2 next = after - corner;
    float turn = atan2(one.x * next.y - one.y * next.x, dot(one, next));
    return abs(turn) > 0.6 ? 0 : turn * 0.5;
}

// The drop, a curve through its corners as gpui::Glass draws it.
float held_shape(float2 p) {
    uint count = uint(held.x);
    float nearest = 1e12;
    float side = -1;
    uint by = 0;
    float along = 0;
    float2 start = held_corner(count - 1);
    [loop] for (uint i = 0; i < count; i++) {
        float2 to = held_corner(i);
        float2 edge = to - start;
        float2 w = p - start;
        float part = clamp(dot(w, edge) / max(dot(edge, edge), 0.0001), 0, 1);
        float2 off = w - edge * part;
        float apart = dot(off, off);
        if (apart < nearest) {
            nearest = apart;
            by = i;
            along = part;
        }
        if ((start.y > p.y) != (to.y > p.y) && p.x < edge.x * w.y / edge.y + start.x) side = -side;
        start = to;
    }
    float2 one = held_corner((by + count - 1) % count);
    float2 other = held_corner(by);
    float leaving = outline_slope(held_corner((by + count - 2) % count), one, other);
    float landing = outline_slope(one, other, held_corner((by + 1) % count));
    float back = 1 - along;
    float bulge = length(other - one) * along * back * (leaving * back + landing * along);
    return -side * sqrt(nearest) - bulge;
}

// Petals of glass round a round one, and the drop that runs into those it passes.
float floating(float2 p) {
    float whole;
    if (petals.x < 1) {
        // Without petals it is a form of its own.
        whole = held_shape(p);
    } else {
        whole = length(p) - petal.z;
        float width = 6.2831853 / petals.x;
        float angle = atan2(p.x, -p.y) - petals.y;
        float nearest = round(angle / width);
        float off = angle - nearest * width;
        float own = petal_shape(turned(p, petals.y + nearest * width));
        float next = petal_shape(turned(p, petals.y + (nearest + sign(off)) * width));
        whole = joined(min(own, next), whole, petal.w);
        float far = length(p - held_round.xy) - held_round.z;
        // Out of its reach, or deeper than any edge matters.
        if (held.x >= 3 && far <= whole + held.y && whole >= -30 * scale) {
            whole = joined(whole, held_shape(p), held.y);
        }
    }
    return whole;
}

float4 petal_glass(float2 at) {
    float2 p = at - outline.xy - outline.zw * 0.5;
    bool past = length(p - held_round.xy) > held_round.z + scale;
    if (past && length(p) > max(petals.w, petal.z) + 24 * scale) return 0;
    float d = floating(p);
    if (d >= 0.5) return 0;
    bool ring = petals.x >= 1;
    float thick = ring ? 30 * scale : petal.y;
    float2 normal = float2(0, 1);
    if (d > -thick * 0.6) {
        float2 x = float2(1, 0);
        float2 y = float2(0, 1);
        normal = normalize(float2(
            floating(p + x) - floating(p - x),
            floating(p + y) - floating(p - y)) + 1e-5);
    }
    // Darker than a panel, which GPUI fills under its words.
    float4 face = clear_face(at, d, normal, thick, blur, 1);
    return float4(face.rgb * (ring ? 1 - 0.24 * finish.y : 1), face.a);
}

// How much of what is round it the drop's edges show.
static const float SQUEEZE = 0.11;

// The drop its highlight turns into while held: a lens over the capsule and what is round it. It
// only bends them; GPUI draws its light and shade, and bends the icons in it (gpui::Glass).
float4 drop_glass(float2 p) {
    float corner = drop.w * 0.5;
    float d = shape(p, drop, corner);
    float alpha = saturate(0.5 - d) * min(melted * 4, 1);
    if (alpha <= 0) return 0;

    float along = max(-d, 0) / corner;
    float lip = max(1 - along / 0.12, 0);
    float squeeze = smoothstep(0, 0.32, along) * (1 - smoothstep(0.36, 0.92, along));
    float2 reach = outward(p, drop, corner) * corner * (SQUEEZE * squeeze - 0.15 * lip * lip) * bending;
    float amount = capsule_blur * lerp(3, 0.5, melted);
    float3 color = under(p + reach, amount);
    if (length(reach) > scale * 0.5) {
        color.r = under(p + reach * (1 - 0.12 * fringe), amount).r;
        color.b = under(p + reach * (1 + 0.12 * fringe), amount).b;
    }
    return float4(color * alpha, alpha);
}

// A panel, or the petals in its place, over the pane its window can have too: the capsule, with the
// panel's corners. Nothing is read off it, so it is held down far less.
static const float PANE_HELD = 0.3;
float4 over_pane(float4 over, float2 p) {
    if (over.a >= 1 || capsule.w <= 0) return over;
    return over + clear_glass(p, capsule, radius, blur, PANE_HELD) * (1 - over.a);
}

float4 ps(Vertex input) : SV_Target {
    if (bevel <= 0) return over_pane(clear_glass(input.pos.xy, outline, radius, blur, 1), input.pos.xy);
    float4 over = soft_glass(input.pos.xy);
    if (over.a >= 1 || capsule.w <= 0) return over;
    // The capsule and its drop slide out from under the window's shape.
    float4 bar = 0;
    float4 held = 0;
    if (drop.w > 0) held = drop_glass(input.pos.xy);
    if (held.a < 1) bar = capsule_glass(input.pos.xy);
    return over + (held + bar * (1 - held.a)) * (1 - over.a);
}

// Separate petals in a panel's place, an entry of its own: the others needn't wait for its compile.
float4 ps_petals(Vertex input) : SV_Target {
    return over_pane(petal_glass(input.pos.xy), input.pos.xy);
}
