// A picture with transparency, from pixels to the planes that `mix.wgsl` and `field.wgsl` lay over a camera.
// First come the planes of its colours as in a camera's picture, already multiplied by how much they cover,
// and then in the same order how much each of these bytes covers.

struct Settings {
    // Where it goes, and how many bytes the planes of a picture have. Both in bytes.
    start: u32,
    bytes: u32,
    // The first bits of `Form::flags`.
    flags: u32,
}

const BLUE_FIRST = 1u;
const NOT_MULTIPLIED = 2u;
const COVERS_ALL = 4u;

var<immediate> settings: Settings;

@group(0) @binding(0) var<storage, read> pixels: array<u32>;
@group(0) @binding(1) var<storage, read_write> layers: array<u32>;

fn has(flag: u32) -> bool {
    return (settings.flags & flag) != 0u;
}

// Red, green, blue and how much it covers. The colours are multiplied by it, so none is higher.
fn pixel(i: u32) -> vec4<i32> {
    var p = unpack4xU8(pixels[i]);
    if has(BLUE_FIRST) {
        p = p.bgra;
    }
    if has(COVERS_ALL) {
        p.a = 255u;
    }
    if has(NOT_MULTIPLIED) {
        p = vec4<u32>((p.rgb * p.a + 127u) / 255u, p.a);
    }
    return vec4<i32>(vec4<u32>(min(p.rgb, p.aaa), p.a));
}

// BT.709 in the limited range, in parts of 65536. What covers nothing is 0, also in the two colour planes.
const Y = vec4<i32>(11966, 40254, 4064, 4112);
const U = vec4<i32>(-6596, -22189, 28784, 32896);
const V = vec4<i32>(28784, -26145, -2639, 32896);

// The byte of the planes at `at`, and how much it covers.
fn planes(at: u32) -> vec2<u32> {
    let luma = settings.bytes / 2u;
    if at < luma {
        let p = pixel(at);
        return vec2<u32>(vec2<i32>((dot(p, Y) + 32768) >> 16u, p.a));
    }
    // Two pixels side by side share their colour. A row has an even number of them.
    let colour = at - luma;
    let is_u = colour < luma / 2u;
    let i = select(colour - luma / 2u, colour, is_u) * 2u;
    let p = pixel(i) + pixel(i + 1u);
    let sum = dot(p, select(V, U, is_u));
    return vec2<u32>(vec2<i32>(max(sum + 65536, 0) >> 17u, (p.a + 1) >> 1u));
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let words = settings.bytes / 4u;
    if id.x >= words {
        return;
    }
    var colours = vec4<u32>(0u);
    var covers = vec4<u32>(0u);
    for (var n = 0u; n < 4u; n++) {
        let byte = planes(id.x * 4u + n);
        colours[n] = min(byte.x, byte.y);
        covers[n] = byte.y;
    }
    let start = settings.start / 4u + id.x;
    layers[start] = pack4xU8(colours);
    layers[start + words] = pack4xU8(covers);
}
