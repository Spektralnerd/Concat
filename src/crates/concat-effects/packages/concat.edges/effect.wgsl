// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

// Edges: the picture's outlines found by a Sobel filter on its brightness
// - how steeply the display level changes across and down each pixel - and
// drawn as light on black, in white or a colour, then mixed back over the
// picture. On a flat colour there is nothing to draw: black.

struct Params { strength: f32, mix: f32, colour: f32 }

fn level(uv: vec2<f32>) -> f32 {
    return luma(sample(uv).rgb);
}

fn tint(choice: i32) -> vec3<f32> {
    if (choice == 1) {
        return vec3<f32>(0.35, 1.0, 1.0);
    }
    if (choice == 2) {
        return vec3<f32>(1.0, 0.3, 0.85);
    }
    if (choice == 3) {
        return vec3<f32>(1.0, 0.78, 0.3);
    }
    return vec3<f32>(1.0);
}

fn effect(uv: vec2<f32>) -> vec4<f32> {
    let c = sample(uv);
    let px = vec2<f32>(1.0) / frame.size;
    let tl = level(uv + vec2<f32>(-px.x, -px.y));
    let t = level(uv + vec2<f32>(0.0, -px.y));
    let tr = level(uv + vec2<f32>(px.x, -px.y));
    let l = level(uv + vec2<f32>(-px.x, 0.0));
    let r = level(uv + vec2<f32>(px.x, 0.0));
    let bl = level(uv + vec2<f32>(-px.x, px.y));
    let b = level(uv + vec2<f32>(0.0, px.y));
    let br = level(uv + vec2<f32>(px.x, px.y));
    let gx = (tr + 2.0 * r + br) - (tl + 2.0 * l + bl);
    let gy = (bl + 2.0 * b + br) - (tl + 2.0 * t + tr);
    let gain = 1.0 + clamp(params.strength, 0.0, 100.0) / 100.0 * 7.0;
    let edge = clamp(sqrt(gx * gx + gy * gy) * gain, 0.0, 1.0);
    let lines = tint(i32(round(clamp(params.colour, 0.0, 3.0)))) * edge;
    let m = clamp(params.mix, 0.0, 100.0) / 100.0;
    return vec4<f32>(mix(c.rgb, lines, m), c.a);
}
