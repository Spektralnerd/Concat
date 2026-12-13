// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

// Lattice Wipe: the frame laid out in square cells, a diamond in each that
// opens from its middle onto the next shot. The cells open one after
// another as a front sweeps over them from a side or from the middle, each
// taking a little under half the transition, so a wave of diamonds crosses
// the frame and the last ones close the lattice up at the very end. A
// diamond's edge is softened in the cell's own size, so it stays crisp
// with many small cells and few large ones.

struct Params { cells: f32, direction: f32, softness: f32 }

// How far a cell's middle lies along the sweep, 0 where it starts and 1
// where it ends.
fn along(middle: vec2<f32>, choice: i32) -> f32 {
    if (choice == 1) {
        return middle.x;
    }
    if (choice == 2) {
        return 1.0 - middle.y;
    }
    if (choice == 3) {
        return middle.y;
    }
    if (choice == 4) {
        return clamp(length(middle - vec2<f32>(0.5)) * 1.41421356, 0.0, 1.0);
    }
    return 1.0 - middle.x;
}

fn transition(uv: vec2<f32>, progress: f32) -> vec4<f32> {
    let p = clamp(progress, 0.0, 1.0);
    let choice = i32(round(clamp(params.direction, 0.0, 4.0)));
    let across = max(round(params.cells), 2.0);
    // Square cells: as many down as the frame's shape allows.
    let grid = vec2<f32>(across, max(across * frame.size.y / frame.size.x, 1.0));
    let q = uv * grid;
    let cell = floor(q);
    let inside = fract(q) - vec2<f32>(0.5);
    // A diamond's distance: 0 at the cell's middle, 1 at its corners.
    let d = (abs(inside.x) + abs(inside.y));
    let middle = (cell + vec2<f32>(0.5)) / grid;
    // The front reaches a cell at 0.55 of its place along the sweep, and
    // the cell opens over the next 0.45 of the transition: the last is
    // open just as the transition ends.
    let local = clamp((p - along(middle, choice) * 0.55) / 0.45, 0.0, 1.0);
    let soft = max(clamp(params.softness, 0.0, 100.0) / 100.0 * 0.25, 0.02);
    // From just inside nothing to just past the corners.
    let radius = local * (1.0 + 2.0 * soft) - soft;
    let w = 1.0 - smoothstep(radius - soft, radius + soft, d);
    return mix(from_at(uv), to_at(uv), w);
}
