// One field of a view: a picture made as big or as small as the field, in RGB. Every pixel of the field is
// the average of the part of the picture that it covers, in whole numbers.

// As in `mix.wgsl`.
struct Over {
    a: vec2<u32>,
    b: vec2<u32>,
    c: vec2<u32>,
    d: vec2<u32>,
    e: vec2<u32>,
    f: vec2<u32>,
}

struct Settings {
    // Where the pictures start, in bytes, and how much of the second one is in the field.
    first: u32,
    second: u32,
    share: u32,
    // The size of the pictures.
    width: u32,
    height: u32,
    // The field.
    x: u32,
    y: u32,
    columns: u32,
    rows: u32,
    // The width of the view.
    view: u32,
    over_first: Over,
    over_second: Over,
    // The number of the scale that gives the colours, or of the LUT that they go through, both from 1. With 0 in both
    // they are the colours of the picture.
    scale: u32,
    lut: u32,
}

const WHOLE = 65536u;
const ALL = 255u * WHOLE;

var<immediate> settings: Settings;

@group(0) @binding(0) var<storage, read> pictures: array<u32>;
@group(0) @binding(1) var<storage, read> layers: array<u32>;
@group(0) @binding(2) var<storage, read_write> view: array<u32>;
// 256 pixels each, one for every level of the brightness.
@group(0) @binding(3) var<storage, read> scales: array<u32>;
// SIDE points of red, green and blue each, where red changes the fastest. Every colour has 10 bits, red the lowest, in
// quarters of a step.
@group(0) @binding(4) var<storage, read> luts: array<u32>;

const SIDE = 33u;

fn byte(at: u32) -> u32 {
    return (pictures[at / 4u] >> (8u * (at % 4u))) & 255u;
}

fn layer_byte(at: u32) -> u32 {
    return (layers[at / 4u] >> (8u * (at % 4u))) & 255u;
}

// A byte with a layer over it.
fn lay(seen: u32, layer: vec2<u32>, at: u32) -> u32 {
    let level = layer.y;
    if level == 0u {
        return seen;
    }
    let there = layer.x + at;
    let cover = layer_byte(there + 2u * settings.width * settings.height);
    if cover == 0u {
        return seen;
    }
    return (seen * (ALL - cover * level) + layer_byte(there) * (level * 255u) + ALL / 2u) / ALL;
}

fn side(picture: u32, at: u32, over: Over) -> u32 {
    let lower = lay(lay(lay(byte(picture + at), over.a, at), over.b, at), over.c, at);
    return lay(lay(lay(lower, over.d, at), over.e, at), over.f, at);
}

// A byte of the picture in the field. The same numbers as in `mix.wgsl`.
fn sample(at: u32) -> u32 {
    let a = side(settings.first, at, settings.over_first);
    if settings.share == 0u {
        return a;
    }
    let b = side(settings.second, at, settings.over_second);
    return (a * (WHOLE - settings.share) + b * settings.share + WHOLE / 2u) / WHOLE;
}

// The average of a plane under a pixel of the field. Lengths are measured so that the pixel is `width` long
// and `height` high; then a pixel of the plane is `columns` long and `rows` high.
fn average(start: u32, width: u32, pixel: vec2<u32>) -> i32 {
    let height = settings.height;
    let left = pixel.x * width;
    let right = left + width;
    let top = pixel.y * height;
    let bottom = top + height;
    var sum = 0u;
    for (var line = top / settings.rows; line * settings.rows < bottom; line++) {
        var row = 0u;
        for (var i = left / settings.columns; i * settings.columns < right; i++) {
            let start_at = max(i * settings.columns, left);
            let end_at = min((i + 1u) * settings.columns, right);
            row += (end_at - start_at) * sample(start + line * width + i);
        }
        let start_at = max(line * settings.rows, top);
        let end_at = min((line + 1u) * settings.rows, bottom);
        sum += (end_at - start_at) * row;
    }
    let whole = width * height;
    return i32((sum + whole / 2u) / whole);
}

// BT.709 in the limited range, in parts of WHOLE, not rounded.
fn rgb(y: i32, u: i32, v: i32) -> vec3<u32> {
    let grey = 76309 * (y - 16);
    let red = grey + 117489 * (v - 128);
    let green = grey - 13975 * (u - 128) - 34925 * (v - 128);
    let blue = grey + 138438 * (u - 128);
    return vec3<u32>(clamp(vec3<i32>(red, green, blue), vec3<i32>(0), vec3<i32>(i32(ALL))));
}

fn point(at: u32) -> vec3<u32> {
    let packed = luts[at];
    return vec3<u32>(packed & 1023u, (packed >> 10u) & 1023u, packed >> 20u);
}

// A colour in parts of WHOLE through a LUT. It lies in a cell between 8 points, and there in one of 6 tetrahedra: on
// the way from the lowest corner to the highest one that goes first along the axis on which it is the farthest. Their
// 4 corners are mixed. So a grey stays a grey, and there are 4 points to read and not 8.
fn through(lut: u32, colour: vec3<u32>) -> vec3<u32> {
    let place = colour * (SIDE - 1u) / 255u;
    // The last point is the end of the last cell.
    let cell = min(place >> vec3<u32>(16u), vec3<u32>(SIDE - 2u));
    let part = place - (cell << vec3<u32>(16u));
    // How far it is along each axis, and how far the next point on it is.
    var a = vec2<u32>(part.x, 1u);
    var b = vec2<u32>(part.y, SIDE);
    var c = vec2<u32>(part.z, SIDE * SIDE);
    if a.x < b.x {
        let other = a;
        a = b;
        b = other;
    }
    if b.x < c.x {
        let other = b;
        b = c;
        c = other;
    }
    if a.x < b.x {
        let other = a;
        a = b;
        b = other;
    }
    let lowest = ((lut * SIDE + cell.z) * SIDE + cell.y) * SIDE + cell.x;
    let sum = (WHOLE - a.x) * point(lowest)
        + (a.x - b.x) * point(lowest + a.y)
        + (b.x - c.x) * point(lowest + a.y + b.y)
        + c.x * point(lowest + a.y + b.y + c.y);
    return (sum + 2u * WHOLE) / (4u * WHOLE);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = id.xy;
    if pixel.x >= settings.columns || pixel.y >= settings.rows {
        return;
    }
    let luma = settings.width * settings.height;
    let half = settings.width / 2u;
    let y = average(0u, settings.width, pixel);
    let at = (settings.y + pixel.y) * settings.view + settings.x + pixel.x;
    if settings.scale > 0u {
        view[at] = scales[(settings.scale - 1u) * 256u + u32(y)];
        return;
    }
    let u = average(luma, half, pixel);
    let v = average(luma + half * settings.height, half, pixel);
    let own = rgb(y, u, v);
    if settings.lut > 0u {
        view[at] = pack4xU8(vec4<u32>(through(settings.lut - 1u, own), 255u));
        return;
    }
    view[at] = pack4xU8(vec4<u32>((own + WHOLE / 2u) / WHOLE, 255u));
}
