//! The pictures of the demo studio in [`super::readme_shots`], drawn by arithmetic: they belong
//! to nobody and need no file in the repository.

// reason: colours are read as six digits, and the formulas as they are written on paper.
#![allow(clippy::unreadable_literal, clippy::suboptimal_flops)]

type Rgb = [f32; 3];
type Vec3 = [f32; 3];

/// Width over height, and the colour at `x` (0 to that ratio), `y` (0 at the top, 1 below).
pub(super) type Picture = (f32, fn(f32, f32) -> Rgb);

const HEIGHT: u32 = 1280;
/// How soft an edge is, about a pixel and a half.
const EDGE: f32 = 0.0012;
const WIDE: f32 = 1.5;
const BROAD: f32 = 2.;
const TALL: f32 = 0.75;

pub(super) const PICTURES: &[(&str, Picture)] = &[
    ("ridges", (WIDE, ridges)),
    ("dunes", (WIDE, dunes)),
    ("shore", (WIDE, shore)),
    ("aurora", (WIDE, aurora)),
    ("lake", (WIDE, lake)),
    ("moon", (WIDE, moon)),
    ("stairs", (WIDE, stairs)),
    ("terrace", (WIDE, terrace)),
    ("arches", (WIDE, arches)),
    ("facade", (WIDE, facade)),
    ("tide", (WIDE, tide)),
    ("pines", (WIDE, pines)),
    ("canyon", (WIDE, canyon)),
    ("palm", (WIDE, palm)),
    ("silk", (WIDE, silk)),
    ("spheres", (WIDE, spheres)),
    ("paper", (WIDE, paper)),
    ("glow", (WIDE, glow)),
    ("cards", (WIDE, cards)),
    ("swatches", (WIDE, swatches)),
    ("mark", (BROAD, mark_day)),
    ("mark-night", (BROAD, mark_night)),
    ("shapes", (TALL, shapes)),
    ("arcs", (TALL, arcs)),
    ("sunrise", (TALL, sunrise)),
];

pub(super) fn draw(&(ratio, paint): &Picture) -> image::RgbImage {
    let (width, height) = ((HEIGHT as f32 * ratio) as u32, HEIGHT);
    let mut picture = image::RgbImage::new(width, height);
    let band = (width * 3) as usize * 40;
    std::thread::scope(|scope| {
        for (index, rows) in picture.chunks_mut(band).enumerate() {
            scope.spawn(move || {
                for (at, pixel) in rows.chunks_exact_mut(3).enumerate() {
                    let (x, y) = (at as u32 % width, index as u32 * 40 + at as u32 / width);
                    let unit = |n: u32| (n as f32 + 0.5) / height as f32;
                    let color = paint(unit(x), unit(y));
                    // A little grain, so that long gradients show no bands.
                    let grain = (hash(x as i32, y as i32) - 0.5) * 0.018;
                    for (byte, value) in pixel.iter_mut().zip(color) {
                        *byte = ((value + grain).clamp(0., 1.) * 255.) as u8;
                    }
                }
            });
        }
    });
    picture
}

fn hex(color: u32) -> Rgb {
    [16, 8, 0].map(|shift| (color >> shift & 255) as f32 / 255.)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0., 1.);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn times(a: Rgb, k: f32) -> Rgb {
    a.map(|v| v * k)
}

/// 0 at `from`, 1 at `to`, eased.
fn ease(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// 1 where `depth` is positive, with a clean edge.
fn inside(depth: f32) -> f32 {
    ease(0., EDGE, depth)
}

fn ramp(stops: &[(f32, u32)], t: f32) -> Rgb {
    let mut color = hex(stops[0].1);
    for pair in stops.windows(2) {
        let (from, to) = (pair[0].0, pair[1].0);
        color = mix(color, hex(pair[1].1), (t - from) / (to - from));
    }
    color
}

fn hash(x: i32, y: i32) -> f32 {
    let mut n = (x.wrapping_mul(374_761_393)).wrapping_add(y.wrapping_mul(668_265_263)) as u32;
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0xffff) as f32 / 65535.
}

fn noise(x: f32, y: f32) -> f32 {
    let (cx, cy) = (x.floor(), y.floor());
    let (u, v) = (x - cx, y - cy);
    let (u, v) = (u * u * (3. - 2. * u), v * v * (3. - 2. * v));
    let at = |i, j| hash(cx as i32 + i, cy as i32 + j);
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * u;
    let bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * u;
    top + (bottom - top) * v
}

/// Noise with finer and finer details, around 0.5.
fn fbm(mut x: f32, mut y: f32, octaves: usize) -> f32 {
    let (mut sum, mut weight) = (0., 0.5);
    for _ in 0..octaves {
        sum += weight * noise(x, y);
        (x, y) = (x * 1.6 + y * 1.2 + 3.1, y * 1.6 - x * 1.2 + 7.7);
        weight *= 0.5;
    }
    sum / (1. - weight * 2.)
}

fn far(x: f32, y: f32) -> f32 {
    x.hypot(y)
}

fn stars(x: f32, y: f32) -> f32 {
    let (cx, cy) = ((x * 60.).floor(), (y * 60.).floor());
    let (a, b) = (hash(cx as i32, cy as i32), hash(cy as i32 + 91, cx as i32));
    let near = far(x * 60. - cx - 0.2 - 0.6 * a, y * 60. - cy - 0.2 - 0.6 * b);
    let bright = hash(cx as i32 + 7, cy as i32 + 13);
    ease(0.09, 0.0, near) * ease(0.72, 1., bright)
}

// ---- Places ------------------------------------------------------------------------------

fn ridges(x: f32, y: f32) -> Rgb {
    let sun = far(x - 1.03, y - 0.34);
    let sky = &[
        (0., 0x4F7CA8),
        (0.3, 0x9FBFD2),
        (0.62, 0xF6DDBF),
        (1., 0xF9C08F),
    ];
    let mut color = ramp(sky, y * 1.7);
    color = mix(color, hex(0xFFF0CF), (-sun * 4.2).exp() * 0.95);
    color = mix(color, hex(0xFFFDF4), ease(0.052, 0.049, sun));
    for layer in 0..7 {
        let depth = layer as f32 / 6.;
        let wide = 1.3 + 1.5 * depth;
        let relief = fbm(x * wide + 17.3 * layer as f32, 5.1 * layer as f32, 6) - 0.5;
        let top = 0.44 + 0.46 * depth.powf(1.25) - relief * (0.3 + 0.1 * depth);
        let rock = ramp(
            &[
                (0., 0xB9C3CC),
                (0.45, 0x5E8494),
                (0.75, 0x265260),
                (1., 0x0C2A33),
            ],
            depth,
        );
        // The mist lies in the valley between two ridges.
        let haze = mix(hex(0xF8DCC0), hex(0x9DBBC2), depth);
        let mist = ease(0., 0.2, y - top) * (1. - depth) * 0.85;
        color = mix(color, mix(rock, haze, mist), inside(y - top));
    }
    color
}

fn dunes(x: f32, y: f32) -> Rgb {
    let mut color = ramp(
        &[
            (0., 0x3A5A8C),
            (0.45, 0xC59BA6),
            (0.8, 0xF7C59A),
            (1., 0xFCE0B8),
        ],
        y * 1.9,
    );
    let sun = far(x - 0.24, y - 0.33);
    color = mix(color, hex(0xFFF3D2), (-sun * 5.).exp() * 0.8);
    // Peak, slopes at its left and right, then how the crest winds down.
    let hills = [
        (1.12, 0.40, 0.20, 0.33, 0.35, 0xE9A877, 0x9A5B62),
        (0.42, 0.50, 0.28, 0.24, 0.75, 0xEE9F62, 0x7E4450),
        (0.98, 0.60, 0.30, 0.38, -0.55, 0xF0924C, 0x5E3040),
    ];
    for (index, (peak, top, left, right, lean, lit, shade)) in hills.into_iter().enumerate() {
        let slope = if x < peak { left } else { right };
        let away = (x - peak).abs();
        let wave = (fbm(x * 2.2 + index as f32 * 9., 3., 3) - 0.5) * 0.1 * ease(0., 0.4, away);
        let line = top + slope * away * (0.55 + 0.45 * ease(0., 0.5, away)) + wave;
        let down = y - line;
        let crest = peak
            + lean * (y - top)
            + 0.09 * ((y - top) * 9. + index as f32).sin() * ease(0., 0.2, y - top);
        let sharp = 0.004 + 0.12 * (y - top).max(0.);
        let dark = ease(-sharp, sharp, x - crest);
        let ripple = ((y * 260. + fbm(x * 5., y * 9., 3) * 34.).sin() * 0.5 + 0.5)
            * 0.09
            * ease(0.02, 0.3, down);
        let sand = times(
            mix(hex(lit), hex(0xFFD9A0), ease(0.16, 0., down) * 0.6),
            1. - ripple,
        );
        let cold = times(hex(shade), 1.12 - 0.5 * down);
        color = mix(color, mix(sand, cold, dark), inside(down));
    }
    color
}

fn shore(x: f32, y: f32) -> Rgb {
    let bend = fbm(x * 1.5 + 4., y * 1.5, 5) - 0.5;
    let reach = y * 0.95 - x * 0.34 + 0.42 * bend + 0.34;
    let sea = &[
        (0., 0x06436B),
        (0.24, 0x0B6E8E),
        (0.42, 0x1FA3AE),
        (0.54, 0x6FD3CB),
        (0.6, 0xC4EFE4),
    ];
    let glint = fbm(x * 26., y * 40., 4) - 0.5;
    let mut color = ramp(sea, reach + glint * 0.05);
    let sand = ramp(&[(0.6, 0xC9A678), (0.68, 0xEBD0A4), (1.1, 0xF7E6C6)], reach);
    let grain = (fbm(x * 60., y * 60., 3) - 0.5) * 0.09 + (fbm(x * 5., y * 7., 4) - 0.5) * 0.12;
    color = mix(color, times(sand, 1. + grain), ease(0.597, 0.606, reach));
    // Waves come one after the other, each torn by the wind.
    for (at, size) in [(0.6, 0.016), (0.545, 0.012), (0.47, 0.009), (0.37, 0.006)] {
        let torn = fbm(x * 13. + at * 90., y * 13., 4);
        let gap = reach - at - (torn - 0.5) * 0.045;
        let lace = ease(0.36, 0.62, fbm(x * 34., y * 34. + at * 50., 4));
        let foam =
            ease(size, 0., gap.abs()) + ease(0., size, -gap) * ease(size * 5., 0., -gap) * lace;
        color = mix(
            color,
            hex(0xFFFFFF),
            foam * ease(0.3, 0.5, torn + 0.08) * (0.4 + at * 0.9),
        );
    }
    color
}

fn northern_sky(x: f32, y: f32) -> Rgb {
    let mut color = ramp(&[(0., 0x050B24), (0.5, 0x0B2A48), (1., 0x1D6470)], y * 1.4);
    color = mix(color, [1.; 3], stars(x, y) * 0.9);
    for (index, green) in [0x35F0A0, 0x7CFFC0, 0x2AD7C0].into_iter().enumerate() {
        let shift = index as f32 * 5.3;
        let foot = 0.5 - 0.12 * index as f32
            + 0.17 * (x * (2.1 + 0.4 * shift) + shift).sin()
            + 0.10 * (fbm(x * 2. + shift, shift, 3) - 0.5);
        let up = foot - y;
        let rays = 0.35 + 0.9 * fbm(x * 16. + shift * 3. + up, up * 0.7 + shift, 3);
        let light = ease(-0.02, 0.02, up) * (-up.max(0.) * 4.4).exp() * rays;
        let tint = mix(hex(green), hex(0x9A5BFF), ease(0.05, 0.42, up));
        for (value, add) in color.iter_mut().zip(tint) {
            *value += add * light * 0.72;
        }
    }
    color
}

fn aurora(x: f32, y: f32) -> Rgb {
    let shoreline = 0.74;
    let hills = |y: f32| {
        let back = 0.70 - 0.24 * (fbm(x * 2.4 + 3., 1., 6) - 0.42);
        let color = mix(northern_sky(x, y), hex(0x0A2233), inside(y - back));
        let front = 0.73 - 0.12 * (fbm(x * 4.4 + 40., 1., 6) - 0.40);
        mix(color, hex(0x040D18), inside(y - front))
    };
    if y < shoreline {
        return hills(y);
    }
    let down = y - shoreline;
    let ripple = (fbm(x * 9., y * 90., 3) - 0.5) * 0.09 * ease(0., 0.2, down);
    mix(
        times(hills(shoreline - down + ripple), 0.72),
        hex(0x04101E),
        down * 1.4,
    )
}

fn lake(x: f32, y: f32) -> Rgb {
    let shoreline = 0.63;
    let view = |x: f32, y: f32| {
        let mut color = ramp(
            &[
                (0., 0x7C86C6),
                (0.4, 0xE7A9BE),
                (0.75, 0xFFD2B0),
                (1., 0xFFE8CC),
            ],
            y * 1.7,
        );
        let cloud = ease(0.52, 0.8, fbm(x * 1.6, y * 7., 5));
        color = mix(color, hex(0xFFEFE6), cloud * 0.6);
        for (index, (peak, top, wide)) in [(0.4, 0.2, 0.62), (1.1, 0.13, 0.7), (0.78, 0.36, 0.5)]
            .into_iter()
            .enumerate()
        {
            let seed = index as f32 * 11.;
            let rough = fbm(x * 6. + seed, seed, 6) - 0.5;
            let away = (x - peak).abs();
            let line = top + away * wide + rough * 0.13;
            let down = y - line;
            // Light comes from the left: the far side of every fold is blue.
            let relief = |x: f32| {
                fbm(
                    x * 9. + seed - ((x - peak) * 14.).tanh() * down * 5.,
                    down * 3.4 + seed,
                    6,
                )
            };
            let fold = relief(x) - relief(x + 0.02);
            let light = ease(-0.10, 0.09, fold - (x - peak) * 0.2);
            let snow = mix(hex(0x8391C2), hex(0xFFF1E8), light);
            let stone = mix(hex(0x5A6696), hex(0xC7A3AE), light);
            let bare = ease(0.12, 0.34, down + (fbm(x * 14., y * 14., 4) - 0.5) * 0.3);
            let rock = mix(
                mix(snow, stone, bare),
                hex(0xE9B9BE),
                ease(0.1, 0.5, down) * 0.6,
            );
            color = mix(color, rock, inside(down));
        }
        let trees = shoreline - 0.035 - 0.05 * fbm(x * 3. + 8., 2., 3) - 0.018 * noise(x * 90., 1.);
        mix(color, hex(0x24375A), inside(y - trees) * 0.96)
    };
    if y < shoreline {
        return view(x, y);
    }
    let down = y - shoreline;
    let ripple = (fbm(x * 5., y * 70., 3) - 0.5) * 0.05 * ease(0., 0.25, down);
    let water = view(x + ripple, shoreline - down * 1.15 + ripple);
    let water = mix(water, hex(0x5A6CA8), 0.16 + down * 0.7);
    mix(water, hex(0xFFF1E4), ease(0.012, 0., down) * 0.35)
}

fn moon(x: f32, y: f32) -> Rgb {
    let mut color = ramp(
        &[
            (0., 0x141433),
            (0.4, 0x3B2F6B),
            (0.72, 0xB4567F),
            (1., 0xF59A78),
        ],
        y * 1.35,
    );
    color = mix(color, [1.; 3], stars(x, y) * ease(0.5, 0.1, y));
    let (mx, my) = (x - 0.86, y - 0.40);
    let gap = far(mx, my);
    color = mix(
        color,
        hex(0xFFD9B8),
        (-(gap - 0.2).max(0.) * 6.5).exp() * 0.42,
    );
    let seas = ease(0.46, 0.66, fbm(mx * 7. + 3., my * 7. + 9., 5));
    let disc = mix(hex(0xFFF2DC), hex(0xE3B9A2), seas * 0.75);
    color = mix(
        color,
        times(disc, 1.02 - 0.5 * (gap * 2.).powi(4)),
        inside(0.2 - gap),
    );
    for (index, tone) in [0x8A3F68, 0x54295A, 0x23153B].into_iter().enumerate() {
        let depth = index as f32;
        // Tables of rock: a gentle relief cut flat.
        let relief = fbm(x * (1.7 + depth * 0.5) + depth * 7.7 + 2., depth, 4);
        let table = ease(0.47, 0.54, relief) * 0.13 + relief * 0.08;
        let top = 0.74 + 0.1 * depth - table;
        let layer = mix(
            hex(tone),
            hex(0xF08C74),
            ease(0.0, 0.3, y - top) * 0.22 * (2. - depth),
        );
        color = mix(color, layer, inside(y - top));
    }
    color
}

fn tide(x: f32, y: f32) -> Rgb {
    let horizon = 0.47;
    let sun = far(x - 0.62, (y - 0.36) * 1.);
    if y < horizon {
        let mut color = ramp(
            &[
                (0., 0x2D6C9E),
                (0.35, 0x86B4C4),
                (0.7, 0xFFD58F),
                (1., 0xFF9E62),
            ],
            y / horizon,
        );
        let streak = ease(0.5, 0.78, fbm(x * 2.2 + 1., y * 17., 5));
        color = mix(color, hex(0xFFB48C), streak * 0.7);
        color = mix(color, hex(0xFFEDB8), (-sun * 7.).exp());
        return mix(color, hex(0xFFFBE8), ease(0.062, 0.058, sun));
    }
    let down = (y - horizon) / (1. - horizon);
    let mut color = ramp(
        &[
            (0., 0xE39A73),
            (0.2, 0x7C8FA0),
            (0.6, 0x2B6285),
            (1., 0x123F60),
        ],
        down,
    );
    let near = 1. / (down + 0.05);
    let swell = fbm(x * 3.2 * near.min(12.) * 0.6, near * 5.5, 4);
    color = times(color, 0.8 + 0.42 * swell);
    let path = ease(0.10 + 0.5 * down, 0., (x - 0.62).abs());
    let spark = ease(
        0.50,
        0.66,
        fbm(x * 9. * near.min(8.) * 0.5, near * 9., 4) + path * 0.16,
    );
    color = mix(color, hex(0xFFE3A6), spark * path * (1.1 - down * 0.4));
    mix(color, hex(0xFFD9A0), ease(0.012, 0., y - horizon) * 0.5)
}

fn pines(x: f32, y: f32) -> Rgb {
    let mut color = ramp(&[(0., 0xDDE8E4), (0.6, 0xB9CFCB), (1., 0x94B3B0)], y);
    color = mix(
        color,
        hex(0xFFF7E2),
        (-far(x - 1.1, y - 0.1) * 2.6).exp() * 0.9,
    );
    for layer in 0..6 {
        let depth = layer as f32 / 5.;
        let size = 0.10 + 0.22 * depth;
        let cell = size * 0.34;
        let mut cover: f32 = 0.;
        let ground =
            |x: f32| 0.36 + 0.62 * depth - 0.16 * (fbm(x * 1.5 + layer as f32 * 6., 2., 3) - 0.5);
        for neighbour in -2..=2 {
            let index = (x / cell).floor() as i32 + neighbour;
            let odd = hash(index, layer * 31 + 5);
            let middle = (index as f32 + 0.2 + 0.6 * hash(index + 50, layer)) * cell;
            let tall = size * (0.62 + 0.55 * odd);
            let top = ground(middle) - tall * 0.55;
            let down = y - top;
            // Branches droop: each tier is a small skirt.
            let tier = (down / tall * (9. + 4. * odd)).fract();
            let half = down * 0.2 * (0.62 + 0.5 * tier) + 0.0012;
            let ragged = 0.006 * depth * (noise(x * 300., y * 300.) - 0.5);
            cover = cover.max(inside(half - (x - middle).abs() + ragged) * inside(down));
        }
        let wood = ramp(
            &[
                (0., 0xA9C2C0),
                (0.4, 0x6C9594),
                (0.72, 0x2F5D5C),
                (1., 0x0D2D2E),
            ],
            depth,
        );
        let fog = ease(0.02, 0.26, y - ground(x)) * (1. - depth) * 0.9;
        cover = cover.max(inside(y - ground(x) - 0.03));
        color = mix(color, mix(wood, hex(0xD3E1DD), fog), cover);
    }
    color
}

fn canyon(x: f32, y: f32) -> Rgb {
    let bend = |x: f32, y: f32| {
        let warp = fbm(x * 1.3 + 2., y * 1.1 + 5., 4);
        y * 0.85 + 0.7 * warp + 0.14 * (x * 3.2 + warp * 6.).sin()
    };
    let (here, near) = (bend(x, y), bend(x + 0.012, y - 0.012));
    let light = ease(-0.02, 0.016, near - here + 0.006);
    let tone = ramp(
        &[
            (0.3, 0x4B1530),
            (0.55, 0xA5303A),
            (0.8, 0xE4643B),
            (1.05, 0xF9A45C),
            (1.3, 0xFFD79B),
        ],
        here,
    );
    let layers = noise(here * 62., 0.5) * 0.6 + noise(here * 170., 9.) * 0.4;
    let stone = times(tone, 0.8 + 0.34 * layers);
    let shade = mix(times(stone, 0.55), hex(0x5A2250), 0.25);
    mix(shade, stone, light)
}

fn palm(x: f32, y: f32) -> Rgb {
    let mut color = ramp(
        &[(0., 0xF7B5A0), (0.5, 0xF28F86), (1., 0xDB6A78)],
        (x * 0.5 + y) * 0.65,
    );
    // Foot, direction and length of each leaf; its shadow falls on the wall first.
    let leaves = [
        (0.02, 1.06, -0.85, 1.12),
        (1.62, 0.98, -2.35, 1.05),
        (0.70, 1.16, -1.42, 1.02),
    ];
    for (index, (fx, fy, angle, long)) in leaves.into_iter().enumerate() {
        for shadow in [true, false] {
            let shift = if shadow { 0.045 } else { 0. };
            let (px, py) = (x - fx + shift, y - fy - shift);
            let (sin, cos) = f32::sin_cos(angle);
            let (along, mut side) = (px * cos + py * sin, py * cos - px * sin);
            side += 0.22 * (along / long).powi(2) * if index == 1 { -1. } else { 1. };
            let t = along / long;
            let slant = along - side.abs() * 0.9;
            let gap = 0.03;
            let nearest = ((slant / gap).round() * gap).clamp(0.14, long);
            let reach = 0.42
                * long
                * (nearest / long * 3.0).min(1.)
                * (1. - (nearest / long).powi(3)).max(0.);
            let out = side.abs() / reach.max(0.001);
            let blade = gap * 0.46 * (1. - out.powi(2)).max(0.) - (slant - nearest).abs();
            let stem = 0.006 * (1.1 - t) - side.abs();
            let soft = if shadow { 0.016 } else { EDGE * 1.4 };
            let cover = ease(0., soft, blade).max(ease(0., soft, stem) * inside(long - along))
                * inside(along);
            if shadow {
                color = mix(color, hex(0x9C3558), cover * 0.4);
            } else {
                let lit = if side > 0. { 0.0 } else { 0.55 };
                let green = mix(hex(0x0B5D52), hex(0x2FA583), lit + 0.35 * t - 0.2 * out);
                color = mix(color, green, cover);
            }
        }
    }
    color
}

fn arches(x: f32, y: f32) -> Rgb {
    let sea = 0.60;
    let mut color = ramp(&[(0., 0x4FB3D9), (1., 0xD6F1F0)], y / sea);
    color = mix(
        color,
        ramp(&[(0., 0x1287A8), (1., 0x3FC1C0)], (y - sea) * 4.),
        inside(y - sea),
    );
    for index in (0..6).rev() {
        let k = 0.70_f32.powi(index);
        let (mx, foot) = (0.75 + 0.16 * (1. - k), 0.70 + 0.42 * k);
        let radius = 0.36 * k;
        let spring = foot - 0.66 * k;
        let hole = |r: f32, dx: f32| {
            let (px, py) = (x - mx - dx, (y - spring).min(0.));
            (r - far(px, py)).min(foot - y)
        };
        let thick = 0.05 * k;
        let depth = index as f32 / 5.;
        let wall = mix(hex(0xF4A27C), hex(0xFBD3B4), depth);
        let floor = mix(hex(0xE98E72), hex(0xF9D9BE), depth);
        // The front of the arch, its thickness in light at one side and shade at the other.
        let open = inside(hole(radius, 0.));
        let through = inside(hole(radius, thick).min(hole(radius, 0.)));
        let grain = 1. + (fbm(x * 40., y * 40., 3) - 0.5) * 0.05;
        let front = times(wall, grain * (1.04 - 0.14 * y));
        let thickness = times(
            mix(hex(0xC45F55), hex(0xE08F72), depth),
            1.06 - 0.3 * (y - spring).max(0.),
        );
        let ground = inside(y - foot);
        let mut plane = mix(front, thickness, open);
        // Light comes in from the right and lies on the floor.
        let beam = inside(0.30 * k - (x - mx - 0.1 * k - (y - foot) * 1.5).abs());
        plane = mix(
            plane,
            mix(times(floor, 0.8), mix(floor, hex(0xFFF0D2), 0.55), beam),
            ground,
        );
        color = mix(plane, color, through);
    }
    color
}

fn facade(x: f32, y: f32) -> Rgb {
    let (columns, rows) = (0.25, 0.25);
    let (cx, cy) = ((x / columns).floor(), (y / rows).floor());
    let (u, v) = (x / columns - cx, y / rows - cy);
    let odd = |salt: i32| hash(cx as i32 * 7 + salt, cy as i32 * 13 + salt);
    let wall = mix(hex(0xF6C9B8), hex(0xF0B3A2), y);
    let mut color = times(wall, 1. + (fbm(x * 30., y * 30., 3) - 0.5) * 0.04);
    let edge = EDGE / columns;
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32, soft: f32| {
        let near = (u - x0).min(x1 - u).min(v - y0).min(y1 - v);
        ease(0., soft, near)
    };
    // The balcony throws its shadow down the wall, aslant.
    let slab = inside_band(v, 0.74, 0.80, edge);
    let fall = ease(0.0, edge * 2., 0.28 - (v - 0.80)) * ease(0., edge * 2., v - 0.80);
    let slant = ease(0., edge * 2., u - 0.10 - (v - 0.80) * 0.5)
        * ease(0., edge * 2., 1.02 + (v - 0.80) * 0.5 - u);
    let window = rect(0.24, 0.16, 0.76, 0.74, edge);
    let glass = mix(
        hex(0x2A4C63),
        hex(0x7FB4C4),
        (u - v) * 0.7 + 0.45 + 0.3 * odd(1),
    );
    let shade = [0xF3E7D3, 0xE8695A, 0xF2B544, 0x3E8E89][(odd(3) * 3.99) as usize];
    let drawn = 0.16 + 0.58 * [0., 0.35, 0.6, 1.][(odd(5) * 3.99) as usize];
    let pleat = 0.9 + 0.1 * (v * 190.).sin();
    let mut pane = mix(glass, times(hex(shade), pleat), ease(edge, 0., v - drawn));
    pane = mix(pane, hex(0xFBF3EA), ease(0.012, 0.010, (u - 0.5).abs()));
    pane = mix(
        times(pane, 0.42),
        pane,
        ease(0.0, edge * 2., (u - 0.30).min(v - 0.24)),
    );
    color = mix(color, pane, window);
    let rail = rect(0.08, 0.52, 0.92, 0.75, edge);
    let bars = ease(0.30, 0.24, ((u * 22.).fract() - 0.5).abs());
    let rail = rail * bars.max(ease(0.545, 0.54, v));
    color = mix(color, hex(0xFDF6EC), rail);
    color = mix(color, times(wall, 0.62), fall * slant * 0.75);
    let long = rect(0.05, 0.0, 0.95, 1., edge);
    let lip = if v < 0.755 { 0xFFF6EA } else { 0xD79A8A };
    mix(color, hex(lip), slab * long)
}

fn inside_band(v: f32, from: f32, to: f32, soft: f32) -> f32 {
    ease(0., soft, (v - from).min(to - v))
}

// ---- Volumes, with the shadows of a real sun ----------------------------------------------

#[derive(Clone, Copy)]
enum Solid {
    /// Two opposite corners.
    Box(Vec3, Vec3),
    Ball(Vec3, f32),
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(a: Vec3) -> Vec3 {
    times(a, 1. / dot(a, a).sqrt())
}

fn along(from: Vec3, way: Vec3, t: f32) -> Vec3 {
    std::array::from_fn(|i| from[i] + way[i] * t)
}

impl Solid {
    /// How far the ray goes before it meets this, and what the surface faces there.
    fn meet(self, from: Vec3, way: Vec3) -> Option<(f32, Vec3)> {
        match self {
            Self::Box(low, high) => {
                let (mut near, mut out, mut face) = (0.0005_f32, f32::MAX, None);
                for i in 0..3 {
                    let (a, b) = ((low[i] - from[i]) / way[i], (high[i] - from[i]) / way[i]);
                    if a.min(b) > near {
                        near = a.min(b);
                        let mut normal = [0.; 3];
                        normal[i] = -way[i].signum();
                        face = Some(normal);
                    }
                    out = out.min(a.max(b));
                }
                face.filter(|_| near < out).map(|normal| (near, normal))
            }
            Self::Ball(middle, radius) => {
                let to = along(from, middle, -1.);
                let half = dot(to, way);
                let inner = half * half - dot(to, to) + radius * radius;
                let near = -half - inner.max(0.).sqrt();
                (inner > 0. && near > 0.0005)
                    .then(|| (near, unit(along(along(from, way, near), middle, -1.))))
            }
        }
    }
}

/// The colour at `x`, `y` of `solids` seen from above at an angle, without vanishing point.
fn volumes(x: f32, y: f32, room: f32, sun: Vec3, sky: Rgb, solids: &[(Solid, u32)]) -> Rgb {
    let sun = unit(sun);
    let (way, right) = (unit([-1., -0.82, -1.]), unit([1., 0., -1.]));
    let up = [
        right[1] * way[2] - right[2] * way[1],
        right[2] * way[0] - right[0] * way[2],
        right[0] * way[1] - right[1] * way[0],
    ];
    let mut sum = [0.; 3];
    for (dx, dy) in [(0.25, 0.08), (-0.08, 0.25), (-0.25, -0.08), (0.08, -0.25)] {
        let (sx, sy) = (
            (x + dx / HEIGHT as f32 * 1.4 - 0.75) * room,
            (y + dy / HEIGHT as f32 * 1.4 - 0.5) * room,
        );
        let eye = along(along(times(way, -20.), right, sx), up, -sy);
        let mut seen: Option<(f32, Vec3, u32)> = None;
        for (solid, color) in solids {
            if let Some((t, normal)) = solid.meet(eye, way) {
                if seen.is_none_or(|(best, ..)| t < best) {
                    seen = Some((t, normal, *color));
                }
            }
        }
        let color = seen.map_or(sky, |(t, normal, color)| {
            let spot = along(along(eye, way, t), normal, 0.002);
            let free = !solids
                .iter()
                .any(|(solid, _)| solid.meet(spot, sun).is_some());
            let direct = if free { dot(normal, sun).max(0.) } else { 0. };
            // What the sky and the ground send back.
            let around = 0.44 + 0.13 * normal[1] + 0.05 * normal[0];
            let lit = mix(
                times(hex(color), around),
                times(hex(0x6C78C8), around),
                0.16,
            );
            let warm = [1.04, 0.98, 0.88];
            let mut color: Rgb =
                std::array::from_fn(|i| lit[i] + hex(color)[i] * direct * 0.66 * warm[i]);
            if normal.iter().all(|side| side.abs() < 0.999) {
                let bounce = along(sun, way, -1.);
                let shine = dot(unit(bounce), normal).max(0.).powi(60);
                color = mix(color, [1.; 3], if free { shine * 0.55 } else { 0. });
            }
            color
        });
        sum = along(sum, color, 0.25);
    }
    sum
}

fn stairs(x: f32, y: f32) -> Rgb {
    const ROSE: u32 = 0xF58F86;
    const CORAL: u32 = 0xEE6C5E;
    let mut solids = [(Solid::Box([0.; 3], [0.; 3]), ROSE); 30];
    let mut count = 0;
    let mut add = |low: Vec3, high: Vec3, color: u32| {
        solids[count] = (Solid::Box(low, high), color);
        count += 1;
    };
    // Two flights around a tower.
    for step in 0..10 {
        let s = step as f32;
        add(
            [-1.9 + s * 0.24, -3., 0.9],
            [-1.66 + s * 0.24, -1.3 + s * 0.17, 1.9],
            0xFAB6A4,
        );
        add(
            [0.5, -3., 0.9 - s * 0.24],
            [1.5, 0.4 + s * 0.17, 1.14 - s * 0.24],
            0xFAB6A4,
        );
    }
    add([0.5, -3., 0.9], [1.5, 0.4, 1.9], 0xFAB6A4);
    add([-1.9, -3., 0.62], [0.5, 0.75, 0.9], CORAL);
    add([-0.9, -3., -1.5], [0.22, 1.7, 0.3], ROSE);
    add([0.22, -3., -1.5], [0.5, 2.25, 1.14], CORAL);
    add([-2.6, -3., -2.4], [-1.2, 2.6, -1.1], CORAL);
    add([-3.2, -3., 0.3], [-1.9, 0.1, 2.6], ROSE);
    add([-40., -3.2, -40.], [40., -1.6, 40.], 0x39B7BE);
    let sky = ramp(&[(0., 0x2E9CCB), (1., 0x9ADDE4)], y);
    volumes(x, y - 0.03, 4.7, [0.55, 1.0, 0.95], sky, &solids[..count])
}

fn terrace(x: f32, y: f32) -> Rgb {
    const LIME: u32 = 0xECE6DC;
    const BLUE: u32 = 0x2C6BD6;
    let wall = |low: Vec3, high: Vec3| (Solid::Box(low, high), LIME);
    let solids = [
        (Solid::Box([-40., -3., -40.], [40., -1.5, 40.]), 0xE7C9A2),
        wall([-2.0, -1.5, -2.2], [0.0, 0.7, -0.4]),
        wall([0.0, -1.5, -2.2], [1.7, -0.1, -0.7]),
        wall([-2.2, -1.5, -0.4], [-0.8, -0.2, 1.1]),
        wall([-1.5, 0.7, -1.7], [-0.6, 1.25, -0.9]),
        (Solid::Ball([-1.05, 1.22, -1.3], 0.37), BLUE),
        (Solid::Box([0.45, -1.5, -0.73], [0.85, -0.62, -0.66]), BLUE),
        (Solid::Box([1.12, -0.95, -0.73], [1.42, -0.55, -0.66]), BLUE),
        (Solid::Box([-1.75, -1.5, 1.06], [-1.3, -0.6, 1.14]), BLUE),
        (Solid::Box([0.3, -1.52, 0.5], [2.3, -1.47, 1.9]), 0x4CC7DB),
        (Solid::Ball([0.05, -1.22, 0.35], 0.28), 0xF2A65A),
        (Solid::Ball([2.35, -1.3, -0.2], 0.2), 0xF27A5A),
    ];
    volumes(x, y - 0.03, 4.8, [0.75, 0.95, 0.42], hex(0xBFE3F2), &solids)
}

fn spheres(x: f32, y: f32) -> Rgb {
    let wall = 0xF6C7B6;
    let solids = [
        (Solid::Box([-9., -3., -9.], [9., -1.2, 9.]), wall),
        (Solid::Box([-9., -3., -9.], [-1.9, 9., 9.]), 0xF3B7A8),
        (Solid::Box([-9., -3., -9.], [9., 9., -1.9]), 0xF7CDBD),
        (Solid::Box([-1.1, -1.2, -1.1], [0.3, 0.1, 0.3]), 0xFDF3E6),
        (Solid::Box([0.3, -1.2, -0.9], [1.4, -0.55, 0.2]), 0x3557D6),
        (Solid::Box([-0.9, -1.2, 0.3], [0.1, -0.85, 1.3]), 0xF6B73C),
        (Solid::Ball([-0.4, 0.72, -0.4], 0.62), 0xF2604B),
        (Solid::Ball([0.85, -0.13, -0.35], 0.42), 0xFDF3E6),
        (Solid::Ball([-0.42, -0.5, 0.8], 0.35), 0x3557D6),
        (Solid::Ball([1.0, -0.86, 0.95], 0.34), 0xF2604B),
        (Solid::Ball([0.45, -1.02, 1.5], 0.18), 0xF6B73C),
        (Solid::Ball([-1.45, -1.0, 0.75], 0.2), 0xFDF3E6),
    ];
    volumes(x, y + 0.03, 4.1, [0.95, 1.0, 0.62], hex(wall), &solids)
}

// ---- Works on paper -----------------------------------------------------------------------

fn silk(x: f32, y: f32) -> Rgb {
    let fold = |x: f32, y: f32| {
        let (mut u, mut v) = (x * 2.1 + y * 0.6, y * 2.3 - x * 0.5);
        for k in [1., 2., 3., 4.] {
            u += 0.62 / k * (k * 1.7 * v + 1.3 * k).sin();
            v += 0.52 / k * (k * 1.4 * u + 0.7 * k).cos();
        }
        (u + v).sin() + 0.35 * (u * 2.3).sin()
    };
    let here = fold(x, y);
    let (dx, dy) = (
        (fold(x + 0.004, y) - here) * 34.,
        (fold(x, y + 0.004) - here) * 34.,
    );
    let normal = unit([-dx, -dy, 0.75]);
    let light = dot(normal, unit([-0.45, -0.7, 0.62])).max(0.);
    let shine = dot(normal, unit([-0.3, -0.45, 1.])).max(0.).powi(18);
    let tone = ramp(
        &[
            (-1.2, 0x2A1670),
            (-0.3, 0x5B2FC4),
            (0.5, 0xC04BD0),
            (1.3, 0xFF8FA8),
        ],
        here,
    );
    let cloth = mix(times(tone, 0.28), tone, light * 1.15);
    mix(cloth, hex(0xFFE9F2), shine * 0.62)
}

fn paper(x: f32, y: f32) -> Rgb {
    let height = |x: f32, y: f32| {
        let warp = fbm(x * 1.7 + 6., y * 1.7 + 2., 3) - 0.5;
        far((x - 0.80) * 0.86, y - 0.52) + warp * 0.62
    };
    let (here, lifted) = (height(x, y), height(x - 0.018, y - 0.026));
    let sheets = [
        0x0B2545, 0x134074, 0x1F6FA3, 0x3AA5B9, 0x8FD0C4, 0xF4E3C1, 0xF7B267, 0xF4845F,
    ];
    let mut color = mix(hex(0x061A33), hex(0x0B2545), y);
    for (index, sheet) in sheets.into_iter().enumerate() {
        let rim = 0.10 + index as f32 * 0.088;
        // The sheet above throws its shadow on this one.
        color = mix(
            color,
            times(color, 0.45),
            ease(-0.035, 0.012, lifted - rim) * 0.9,
        );
        let sheet = times(hex(sheet), 1. + (fbm(x * 90., y * 90., 2) - 0.5) * 0.06);
        color = mix(color, sheet, ease(0., EDGE * 1.4, here - rim));
        let cut = ease(EDGE * 5., 0., (here - rim - EDGE * 2.).abs());
        color = mix(color, mix(sheet, [1.; 3], 0.5), cut * 0.55);
    }
    color
}

fn glow(x: f32, y: f32) -> Rgb {
    let wave = 0.16 * (x * 2.4 + 0.6).sin() + 0.12 * (y * 3.1 + x).cos();
    let (u, v) = (x + wave, y + 0.1 * (x * 3.3).sin());
    let spots = [
        (0.1, 0.05, 0x2A3BE0),
        (0.75, 0.2, 0x7A5CFF),
        (1.45, 0.1, 0xFF8A5C),
        (0.2, 0.75, 0x17C3D4),
        (0.8, 0.95, 0x1B49D8),
        (1.4, 0.8, 0xFF4F8B),
        (1.05, 0.5, 0xFFC27A),
    ];
    let (mut sum, mut total) = ([0.; 3], 0.);
    for (sx, sy, color) in spots {
        let weight = (-far(u - sx, v - sy).powi(2) * 9.).exp() + 1e-4;
        sum = along(sum, hex(color), weight);
        total += weight;
    }
    times(sum, 1. / total)
}

/// The mark of the studio around `x`, `y`: a sun over two waves, `size` high.
fn mark(x: f32, y: f32, size: f32) -> f32 {
    let (x, y) = (x / size, y / size);
    let soft = |depth: f32| ease(0., EDGE / size, depth);
    let sun = soft(0.21 - far(x, y + 0.2)) * soft(-0.02 - y + 0.0);
    let wave = |level: f32| {
        let line = level + 0.045 * (x * 8.4).sin();
        soft(0.042 - (y - line).abs()) * soft(0.5 - x.abs())
    };
    sun.max(wave(0.1))
        .max(wave(0.25))
        .max(wave(0.4) * soft(0.32 - x.abs()))
}

fn mark_day(x: f32, y: f32) -> Rgb {
    let ground = mix(hex(0xFF7A59), hex(0xF25C54), y);
    mix(ground, hex(0xFFF6E9), mark(x - 1., y - 0.46, 0.62))
}

fn mark_night(x: f32, y: f32) -> Rgb {
    let ground = mix(hex(0x14324F), hex(0x0B2239), y);
    mix(ground, hex(0xF7C873), mark(x - 1., y - 0.46, 0.62))
}

/// Depth inside a rounded rectangle centred on the origin.
fn panel(x: f32, y: f32, half: (f32, f32), radius: f32) -> f32 {
    let (dx, dy) = (x.abs() - half.0 + radius, y.abs() - half.1 + radius);
    radius - far(dx.max(0.), dy.max(0.)) - dx.max(dy).min(0.)
}

fn cards(x: f32, y: f32) -> Rgb {
    let mut color = mix(hex(0xE9DCCB), hex(0xCDB9A4), (x * 0.4 + y) * 0.7);
    // Light through a blind.
    let bars = ease(0.46, 0.54, ((x * 0.62 + y) * 5.2).fract())
        * ease(1.0, 0.92, ((x * 0.62 + y) * 5.2).fract());
    color = mix(color, hex(0xFFF3DF), bars * 0.42);
    let layout = [
        (0.60, 0.60, -0.42, 0x14324F, 0xF7C873),
        (0.88, 0.43, -0.42, 0xFFFAF1, 0xF25C54),
    ];
    for (mx, my, angle, sheet, ink) in layout {
        let turned = |x: f32, y: f32| {
            let (sin, cos) = f32::sin_cos(angle);
            (x * cos - y * sin, x * sin + y * cos)
        };
        let half = (0.36, 0.215);
        let (sx, sy) = turned(x - mx - 0.03, y - my - 0.045);
        color = mix(
            color,
            hex(0x5A4636),
            ease(-0.05, 0.05, panel(sx, sy, half, 0.02)) * 0.5,
        );
        let (u, v) = turned(x - mx, y - my);
        let face = mix(
            hex(sheet),
            mix(hex(sheet), [1.; 3], 0.16),
            0.5 - v * 1.6 + u * 0.4,
        );
        let printed = mix(face, hex(ink), mark(u, v + 0.012, 0.19));
        color = mix(color, printed, inside(panel(u, v, half, 0.014)));
    }
    color
}

fn swatches(x: f32, y: f32) -> Rgb {
    let mut color = mix(hex(0xF4EFE7), hex(0xE6DED2), y);
    let tones = [0x14324F, 0x1F7A8C, 0x8FD0C4, 0xF7C873, 0xF6955E, 0xF25C54];
    for (index, tone) in tones.into_iter().enumerate() {
        let (u, v) = (
            x - 0.225 - 0.21 * index as f32,
            y - 0.5 - 0.03 * (index as f32 - 2.5).abs(),
        );
        let half = (0.082, 0.33);
        color = mix(
            color,
            hex(0x7A6A58),
            ease(-0.035, 0.03, panel(u - 0.012, v - 0.024, half, 0.082)) * 0.38,
        );
        let chip = mix(mix(hex(tone), [1.; 3], 0.12), hex(tone), v + 0.5);
        color = mix(color, chip, inside(panel(u, v, half, 0.082)));
    }
    color
}

fn shapes(x: f32, y: f32) -> Rgb {
    const INKS: [u32; 5] = [0xF3E9D7, 0x1D2A4D, 0xE8503A, 0xF3B33D, 0x2F8F8B];
    let size = TALL / 3.;
    let (cx, cy) = ((x / size).floor() as i32, (y / size).floor() as i32);
    let (u, v) = (x / size - cx as f32, y / size - cy as f32);
    let pick = |salt: i32, count: f32| (hash(cx * 17 + salt, cy * 29 + salt * 3) * count) as usize;
    let ground = pick(4, 4.99);
    let ink = (ground + 1 + pick(9, 3.99)) % 5;
    let second = (ink + 1 + pick(11, 2.99)) % 5;
    let soft = |depth: f32| ease(0., EDGE / size, depth);
    let (mut u, mut v) = (u, v);
    for _ in 0..pick(6, 3.99) {
        (u, v) = (v, 1. - u);
    }
    let (front, inner) = match pick(2, 5.99) {
        0 => (soft(1. - far(u, v)), soft(0.5 - far(u, v))),
        1 => (
            soft(0.5 - far(u - 0.5, v - 0.5)),
            soft(0.22 - far(u - 0.5, v - 0.5)),
        ),
        2 => (
            soft(0.5 - far(u - 0.5, v)),
            soft(0.5 - far(u - 0.5, v - 1.)),
        ),
        3 => (soft(u - v), 0.),
        4 => (soft(0.25 - ((u * 3.).fract() - 0.5).abs()), 0.),
        _ => (soft(1. - far(u, v)) * soft(1. - far(1. - u, 1. - v)), 0.),
    };
    let color = mix(hex(INKS[ground]), hex(INKS[ink]), front);
    let paper = 1. + (fbm(x * 80., y * 80., 2) - 0.5) * 0.05;
    times(mix(color, hex(INKS[second]), inner), paper)
}

fn arcs(x: f32, y: f32) -> Rgb {
    let mut color = mix(hex(0xF8E8D4), hex(0xF3D8BE), y);
    let tones = [0x20304F, 0x2E7F86, 0xF2B84B, 0xEF7F4D, 0xD94A4A];
    for (mx, my, big) in [(0.24, 0.52, 0.42), (0.56, 1.0, 0.44)] {
        let gap = far(x - mx, (y - my).min(0.));
        for (index, tone) in tones.into_iter().enumerate() {
            let radius = big * (1. - index as f32 * 0.19);
            let ring = inside(radius - gap) * inside(gap - radius + big * 0.135);
            color = mix(
                color,
                hex(tone),
                ring * inside(my + 0.0 - y + if my < 0.9 { 0.48 } else { 1. }),
            );
        }
    }
    let sun = far(x - 0.55, y - 0.2);
    color = mix(color, hex(0xD94A4A), inside(0.12 - sun));
    times(color, 1. + (fbm(x * 80., y * 80., 2) - 0.5) * 0.05)
}

fn sunrise(x: f32, y: f32) -> Rgb {
    let mut color = ramp(&[(0., 0x1C2B5E), (0.5, 0x6C4A9E), (1., 0xF28A7C)], y * 1.3);
    let gap = far(x - 0.375, y - 0.42);
    // A sun cut into bands, thinner and thinner.
    let low = (y - 0.36) / 0.3;
    let cut = ((low * 7.5).fract() - 0.5).abs() - 0.5 * (1. - low.clamp(0., 1.) * 0.85);
    let whole = if low < 0. { 1. } else { ease(0.01, 0., cut) };
    let disc = ramp(&[(0., 0xFFE08A), (1., 0xFF5D6C)], (y - 0.15) / 0.52);
    color = mix(color, disc, inside(0.27 - gap) * whole);
    for index in 0..9 {
        let depth = index as f32 / 8.;
        let line = 0.62
            + 0.05 * index as f32
            + 0.035 * (x * (7. - depth * 2.) + index as f32 * 0.9).sin()
            + 0.012 * (x * 15. + index as f32).sin();
        let tone = ramp(
            &[
                (0., 0xF7A072),
                (0.4, 0xC3476E),
                (0.75, 0x5B2A6E),
                (1., 0x1B1B45),
            ],
            depth,
        );
        color = mix(color, tone, inside(y - line));
    }
    times(color, 1. + (fbm(x * 80., y * 80., 2) - 0.5) * 0.05)
}
