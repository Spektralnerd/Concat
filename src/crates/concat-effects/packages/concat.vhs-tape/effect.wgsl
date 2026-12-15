// VHS Tape: the picture as a VCR plays it off tape and a capture takes it,
// built the way the deck builds it rather than laid over it as a texture.
//
// What the tape holds is Y'CbCr with little bandwidth: the luma lowpassed
// along each line (the `ylow` pass, with a wider lowpass beside it that the
// deck's sharpness circuit takes the difference of, which is the halo VHS
// draws beside edges), and the colour far more so (`cbleed`, at an eighth
// of the width). Playing it back, every line starts a little early or late
// - the timing errors a line TBC takes out - so the last pass reads each
// tape line at its own offset: a slow wander down the frame, a ripple,
// each line's own jitter, new every field, the top lines pulled aside
// (flagging) and the bottom few lurching where the heads switch. The colour
// comes late and is the average of two lines, as a PAL deck's delay line
// makes it. Noise runs along the lines in streaks, dropouts flash white,
// and on the Glitches knob the tape now and then throws a tracking band, a
// jump, a burst of rainbow colour or a short tear. Breakup is the tape
// failing outright - the horizontal hold lost, the picture leaning and
// wrapping through the blanking, the colour killed - and is there to be
// keyed up at a cut. The frame bobs on Vertical jitter.
//
// Every length is a share of the frame's height, so the tape looks the
// same at any size, and the raster is `lines` lines over the height.
//
// On a flat picture the lowpasses change nothing, so what the probes pin
// is the levels, the colour and the noise at the middle pixel.

struct Params {
    amount: f32,
    tbc: f32,
    vertical: f32,
    glitches: f32,
    breakup: f32,
    noise: f32,
    softness: f32,
    bleed: f32,
    sharpen: f32,
    head: f32,
    colour: f32,
    lines: f32,
}

const VHS_PI: f32 = 3.14159265;

/// How much of the whole look is on, 0..1. Every knob is scaled by it, so
/// the tape fades in and out as one.
fn vhs_amount() -> f32 {
    return clamp(params.amount, 0.0, 100.0) / 100.0;
}

/// A percentage knob as 0..1, scaled by the amount.
fn vhs_knob(value: f32) -> f32 {
    return clamp(value, 0.0, 100.0) / 100.0 * vhs_amount();
}

/// 0..1 for a pair of numbers, in its own stream.
fn vhs_rnd(a: f32, b: f32, stream: f32) -> f32 {
    return hash(vec2<f32>(a, b), stream);
}

/// Smooth noise along one number, -1..1.
fn vhs_wave(x: f32, stream: f32) -> f32 {
    let i = floor(x);
    let f = x - i;
    let u = f * f * (3.0 - 2.0 * f);
    return mix(vhs_rnd(i, 0.0, stream), vhs_rnd(i + 1.0, 0.0, stream), u) * 2.0 - 1.0;
}

/// Noise along a tape line in streaks about `cell` pixels long, -1..1:
/// its own on every line and in every stream.
fn vhs_streak(x: f32, line: f32, cell: f32, stream: f32) -> f32 {
    let p = x / cell;
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    return mix(vhs_rnd(i, line, stream), vhs_rnd(i + 1.0, line, stream), u) * 2.0 - 1.0;
}

/// Display RGB as Y'CbCr, BT.601: what a VCR records.
fn vhs_ycc(rgb: vec3<f32>) -> vec3<f32> {
    let y = dot(rgb, vec3<f32>(0.299, 0.587, 0.114));
    return vec3<f32>(y, (rgb.b - y) * 0.5643, (rgb.r - y) * 0.7133);
}

/// And back.
fn vhs_rgb(c: vec3<f32>) -> vec3<f32> {
    let r = c.x + c.z * 1.402;
    let b = c.x + c.y * 1.772;
    let g = (c.x - 0.299 * r - 0.114 * b) / 0.587;
    return vec3<f32>(r, g, b);
}

/// The luma's bandwidth, as a Gaussian's sigma in layer pixels.
fn vhs_luma_sigma() -> f32 {
    return frame.size.y * (0.0003 + 0.0042 * vhs_knob(params.softness));
}

/// The colour's, far wider.
fn vhs_chroma_sigma() -> f32 {
    return frame.size.y * (0.001 + 0.022 * vhs_knob(params.bleed));
}

/// The luma lowpassed along the line, and lowpassed wider: the deck's
/// sharpness circuit adds back the difference.
fn ylow(uv: vec2<f32>) -> vec4<f32> {
    let narrow = vhs_luma_sigma();
    let wide = narrow * 2.4;
    let px = 1.0 / max(frame.size.x, 1.0);
    let stride = max(1.0, wide / 5.0);
    let reach = i32(ceil(3.0 * wide / stride));
    var sum_n = 0.0;
    var weight_n = 0.0;
    var sum_w = 0.0;
    var weight_w = 0.0;
    for (var i = -reach; i <= reach; i++) {
        let d = f32(i) * stride;
        let y = dot(sample(uv + vec2<f32>(d * px, 0.0)).rgb, vec3<f32>(0.299, 0.587, 0.114));
        let a = exp(-d * d / (2.0 * narrow * narrow));
        let b = exp(-d * d / (2.0 * wide * wide));
        sum_n += y * a;
        weight_n += a;
        sum_w += y * b;
        weight_w += b;
    }
    return vec4<f32>(sum_n / weight_n, sum_w / weight_w, 0.0, 1.0);
}

/// The colour lowpassed along the line, Cb and Cr carried half up so the
/// picture holds them wherever the device stores it in eight bits.
fn cbleed(uv: vec2<f32>) -> vec4<f32> {
    let sigma = vhs_chroma_sigma();
    let px = 1.0 / max(frame.size.x, 1.0);
    let stride = max(1.0, sigma / 6.0);
    let reach = i32(ceil(3.0 * sigma / stride));
    var sum = vec2<f32>(0.0);
    var total = 0.0;
    for (var i = -reach; i <= reach; i++) {
        let d = f32(i) * stride;
        let c = vhs_ycc(sample(uv + vec2<f32>(d * px, 0.0)).rgb);
        let w = exp(-d * d / (2.0 * sigma * sigma));
        sum += c.yz * w;
        total += w;
    }
    return vec4<f32>(sum / total + vec2<f32>(0.5), 0.0, 1.0);
}

/// What the tape is throwing now.
struct VhsGlitch {
    /// A tracking band's centre down the frame, its height, and how hard.
    band_y: f32,
    band_h: f32,
    band: f32,
    /// Lines the picture has jumped by.
    jump: f32,
    /// A burst of rainbow colour.
    rainbow: f32,
    /// A short tear: a strip of lines leaning off.
    tear: f32,
    /// The event's own number, for where its strip lies.
    seed: f32,
}

/// The tape's events at `t`: each slot of 0.45 s may hold one, likelier
/// the higher `g`, starting anywhere in it and lasting up to half a second.
fn vhs_glitch(t: f32, g: f32) -> VhsGlitch {
    var out = VhsGlitch(0.0, 0.1, 0.0, 0.0, 0.0, 0.0, 0.0);
    if (g <= 0.0) {
        return out;
    }
    let span = 0.45;
    let now = floor(t / span);
    for (var k = -1; k <= 0; k++) {
        let s = now + f32(k);
        if (vhs_rnd(s, 1.0, 31.0) > g * 0.5) {
            continue;
        }
        let start = (s + vhs_rnd(s, 2.0, 32.0)) * span;
        let lasting = 0.06 + pow(vhs_rnd(s, 3.0, 33.0), 2.0) * 0.5;
        if (t < start || t > start + lasting) {
            continue;
        }
        let p = (t - start) / lasting;
        let swell = sin(p * VHS_PI);
        let kind = vhs_rnd(s, 4.0, 34.0);
        out.seed = s;
        if (kind < 0.5) {
            out.band_y = mix(vhs_rnd(s, 5.0, 35.0), vhs_rnd(s, 6.0, 36.0), p);
            out.band_h = 0.05 + vhs_rnd(s, 7.0, 37.0) * 0.15;
            out.band = max(out.band, swell * (0.6 + 0.4 * g));
        } else if (kind < 0.72) {
            out.jump = (vhs_rnd(s, 8.0, 38.0) - 0.5) * 26.0 * (0.35 + 0.65 * g);
        } else if (kind < 0.86) {
            out.rainbow = max(out.rainbow, swell);
        } else {
            out.tear = max(out.tear, swell * (0.5 + 0.5 * g));
        }
    }
    return out;
}

/// The frame bobbing, in lines: a drift, a shake and each frame's own.
fn vhs_bounce(t: f32) -> f32 {
    let v = vhs_knob(params.vertical);
    let frame25 = floor(t * 25.0);
    return v * (vhs_wave(t * 1.3, 21.0) * 2.0 + vhs_wave(t * 6.0, 22.0) * 0.9
        + (vhs_rnd(frame25, 1.0, 23.0) - 0.5) * 1.6);
}

/// Where the deck starts line `l` of `lines`, in layer pixels to the right:
/// the timing errors a line TBC takes out - a slow wander down the frame, a
/// ripple, each line's own jitter, new every field - the top lines'
/// flagging, and the lurch of the last few where the heads switch, which
/// no line TBC takes out.
fn vhs_timing(l: f32, lines: f32, t: f32, field: f32, wv: f32) -> f32 {
    let loose = (1.0 - clamp(params.tbc, 0.0, 100.0) / 100.0) * vhs_amount();
    let y = l / lines;
    let wander = vhs_wave(y * 2.5 + t * 0.4, 11.0) * 0.55 + vhs_wave(y * 9.0 - t * 1.1, 12.0) * 0.3;
    let ripple = vhs_wave(l * 0.31 + field * 3.7, 13.0) * 0.3;
    let jitter = (vhs_rnd(l, field, 14.0) - 0.5) * 0.65;
    var d = loose * (wander + ripple + jitter) * 0.0032 * wv;
    let top = max(0.0, 1.0 - y / 0.08);
    d += loose * top * top * (0.65 + 0.35 * vhs_wave(t * 0.9, 15.0)) * 0.014 * wv;
    let switched = clamp((y - 0.978) / 0.022, 0.0, 1.0);
    d += vhs_knob(params.head) * sqrt(switched) * (0.7 + 0.6 * vhs_rnd(l, field, 16.0)) * 0.06 * wv;
    return d;
}

/// The horizontal hold lost: each run of lines starts a little later than
/// the one before, so the picture leans and wraps round through the
/// blanking. It locks and loses it again several times a second.
fn vhs_sync_loss(l: f32, lines: f32, t: f32, b: f32, size_x: f32) -> f32 {
    let beat = floor(t * 6.0);
    let y = l / lines;
    let cut1 = 0.15 + 0.5 * vhs_rnd(beat, 1.0, 51.0);
    let cut2 = cut1 + 0.1 + 0.4 * vhs_rnd(beat, 2.0, 52.0);
    let run = select(select(2.0, 1.0, y < cut2), 0.0, y < cut1);
    let first = select(select(cut2, cut1, y < cut2), 0.0, y < cut1);
    let lean = (vhs_rnd(beat, run + 3.0, 53.0) - 0.5) * 2.0;
    let start = vhs_rnd(beat, run + 6.0, 54.0);
    let held = smoothstep(0.0, 0.6, b);
    return held * (start * 1.2 * size_x * smoothstep(0.45, 0.85, b) + lean * (y - first) * size_x * 14.0 * b * b);
}

/// Tape line `l` as the deck plays it, at layer pixel `x`: Y', Cb, Cr.
fn vhs_line(x: f32, l: f32, lines: f32, t: f32, field: f32, wv: f32, gl: VhsGlitch, g: f32, b: f32) -> vec3<f32> {
    if (l < 0.0 || l >= lines) {
        // the vertical blanking: black
        return vec3<f32>(0.0);
    }
    let size = frame.size;
    let y = (l + 0.5) / lines;
    var d = vhs_timing(l, lines, t, field, wv);
    var wrapped = b > 0.4;
    var band = 0.0;
    if (gl.band > 0.0) {
        band = gl.band * (1.0 - smoothstep(gl.band_h * 0.3, gl.band_h * 0.5, abs(y - gl.band_y)));
        d += band * (vhs_rnd(l, field, 61.0) - 0.5) * 0.35 * size.x;
        wrapped = wrapped || band > 0.2;
    }
    if (gl.tear > 0.0) {
        let top = vhs_rnd(gl.seed, 9.0, 62.0) * 0.8;
        let tall = 0.03 + vhs_rnd(gl.seed, 10.0, 63.0) * 0.1;
        let inside = step(top, y) * step(y, top + tall);
        d += inside * gl.tear * ((y - top) / tall * 0.9 + vhs_rnd(gl.seed, 11.0, 64.0) * 0.5) * size.x;
        wrapped = wrapped || inside > 0.0;
    }
    if (b > 0.0) {
        d += vhs_sync_loss(l, lines, t, b, size.x);
    }
    var xs = x - d;
    if (wrapped) {
        // round through the blanking into what the line shows next
        let period = size.x * 1.22;
        xs = xs - period * floor(xs / period);
    }
    if (xs < 0.0 || xs >= size.x) {
        // the horizontal blanking: black
        return vec3<f32>(0.0);
    }
    let lum = ylow_at(vec2<f32>(xs / size.x, y));
    var luma = lum.r + vhs_knob(params.sharpen) * 1.8 * (lum.r - lum.g);
    // the colour late, and the average of this line and the one above
    let delay = vhs_knob(params.bleed) * 0.006 * wv;
    var chroma = cbleed_at(vec2<f32>((xs - delay) / size.x, l / lines)).rg - vec2<f32>(0.5);
    let n = vhs_knob(params.noise) * (1.0 + 2.0 * b);
    luma += n * (0.085 * vhs_streak(x, l, size.y / 700.0, field + 71.0)
        + 0.05 * vhs_streak(x, l, size.y / 180.0, field + 72.0));
    chroma += n * 0.09 * vec2<f32>(
        vhs_streak(x, l, size.y / 70.0, field + 73.0),
        vhs_streak(x, l, size.y / 70.0, field + 74.0));
    if (band > 0.0) {
        // the band: hiss across its lines, the colour going
        let hiss = vhs_streak(x, l, size.y / 600.0, field + 75.0);
        luma = mix(luma, 0.55 + 0.45 * hiss, band * step(0.55, vhs_rnd(l, field, 65.0)) * 0.85);
        chroma *= 1.0 - 0.8 * band;
    }
    // dropouts: a white dash where the tape shed its oxide, a dark tail
    let shed = g * 0.012 + b * 0.04;
    if (vhs_rnd(l, field, 81.0) < shed) {
        let x0 = vhs_rnd(l, field, 82.0) * size.x;
        let dash = (0.015 + pow(vhs_rnd(l, field, 83.0), 3.0) * 0.3) * size.x;
        let p = (x - x0) / dash;
        if (p >= 0.0 && p < 1.0) {
            luma = mix(luma, 0.92 + 0.08 * vhs_rnd(floor(x), l, field + 84.0), 0.9);
            chroma *= 0.2;
        } else if (p >= 1.0 && p < 1.35) {
            luma *= 0.55;
        }
    }
    let rainbow = max(gl.rainbow, (smoothstep(0.3, 0.55, b) - smoothstep(0.75, 0.95, b)) * 0.5);
    if (rainbow > 0.0) {
        let phase = l * 0.11 + x / size.y * 7.0 + t * 9.0;
        chroma = mix(chroma, chroma * 1.3 + 0.1 * vec2<f32>(cos(phase), sin(phase)), rainbow);
    }
    // the colour killer, when the burst is lost
    chroma *= 1.0 - smoothstep(0.65, 0.92, b) * 0.92;
    return vec3<f32>(luma, chroma);
}

fn effect(uv: vec2<f32>) -> vec4<f32> {
    let source = sample(uv);
    let s = vhs_amount();
    if (s <= 0.0) {
        return source;
    }
    let size = frame.size;
    let lines = clamp(params.lines, 16.0, 4096.0);
    let t = frame.time;
    let field = floor(t * 50.0);
    // a tape line's length in layer pixels: a 4:3 line over the height
    let wv = size.y * 4.0 / 3.0;
    let g = vhs_knob(params.glitches);
    let b = vhs_knob(params.breakup);
    let gl = vhs_glitch(t, g);
    let x = uv.x * size.x;
    // the tape lines this pixel lies between, the frame bobbing and jumping
    let at = uv.y * lines - vhs_bounce(t) - gl.jump - 0.5;
    let l0 = floor(at);
    let f = at - l0;
    let upper = vhs_line(x, l0, lines, t, field, wv, gl, g, b);
    let lower = vhs_line(x, l0 + 1.0, lines, t, field, wv, gl, g, b);
    var ycc = mix(upper, lower, f);
    // the deck's levels: the blacks a touch up, the gain breathing with
    // the tape's noise, the colour as set
    let breathing = 1.0 + vhs_knob(params.noise) * 0.03 * vhs_wave(t * 2.3, 91.0);
    ycc.x = 0.03 * s + ycc.x * (1.0 - 0.05 * s) * breathing;
    let colour = mix(1.0, clamp(params.colour, 0.0, 150.0) / 100.0, s);
    ycc = vec3<f32>(ycc.x, ycc.yz * colour);
    return vec4<f32>(vhs_rgb(ycc), source.a);
}
