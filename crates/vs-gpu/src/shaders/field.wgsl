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
    // The number of the scale that gives the colours, from 1. 0 are the colours of the picture.
    scale: u32,
}

const WHOLE = 65536u;
const ALL = 255u * WHOLE;

var<immediate> settings: Settings;

@group(0) @binding(0) var<storage, read> pictures: array<u32>;
@group(0) @binding(1) var<storage, read> layers: array<u32>;
@group(0) @binding(2) var<storage, read_write> view: array<u32>;
// 256 pixels each, one for every level of the brightness.
@group(0) @binding(3) var<storage, read> scales: array<u32>;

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

// BT.709 in the limited range, in parts of WHOLE.
fn rgb(y: i32, u: i32, v: i32) -> vec3<u32> {
    let grey = 76309 * (y - 16) + 32768;
    let red = grey + 117489 * (v - 128);
    let green = grey - 13975 * (u - 128) - 34925 * (v - 128);
    let blue = grey + 138438 * (u - 128);
    return vec3<u32>(clamp(vec3<i32>(red, green, blue) >> vec3<u32>(16u), vec3<i32>(0), vec3<i32>(255)));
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
    view[at] = pack4xU8(vec4<u32>(rgb(y, u, v), 255u));
}
