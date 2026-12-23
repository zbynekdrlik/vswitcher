// A picture as other programs offer it, packed the way video is sent: U, Y, V and Y again for two pixels side by
// side.

struct Settings {
    // Where the pairs of colours start behind the brightness, in bytes. 0 for a picture of a screen: red, green,
    // blue and a byte without a meaning for every pixel.
    colours: u32,
}

var<immediate> settings: Settings;

@group(0) @binding(0) var<storage, read> picture: array<u32>;
@group(0) @binding(1) var<storage, read_write> packed: array<u32>;

fn sample(at: u32) -> u32 {
    return (picture[at / 4u] >> (at % 4u * 8u)) & 255u;
}

fn of_camera(pair: u32) -> vec4<u32> {
    let y = pair * 2u;
    let colour = settings.colours + y;
    return vec4<u32>(sample(colour), sample(y), sample(colour + 1u), sample(y + 1u));
}

// BT.709 in the limited range, in parts of 65536, as in `layer.wgsl`.
const Y = vec3<i32>(11966, 40254, 4064);
const U = vec3<i32>(-6596, -22189, 28784);
const V = vec3<i32>(28784, -26145, -2639);

fn luma(rgb: vec3<i32>) -> i32 {
    return (dot(rgb, Y) + 16 * 65536 + 32768) >> 16u;
}

// Of two pixels together.
fn colour(rgb: vec3<i32>, part: vec3<i32>) -> i32 {
    return (dot(rgb, part) + 128 * 131072 + 65536) >> 17u;
}

fn of_screen(pair: u32) -> vec4<u32> {
    let a = vec3<i32>(unpack4xU8(picture[pair * 2u]).rgb);
    let b = vec3<i32>(unpack4xU8(picture[pair * 2u + 1u]).rgb);
    return vec4<u32>(vec4<i32>(colour(a + b, U), luma(a), colour(a + b, V), luma(b)));
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let pair = id.x;
    if pair >= arrayLength(&packed) {
        return;
    }
    if settings.colours == 0u {
        packed[pair] = pack4xU8(of_screen(pair));
    } else {
        packed[pair] = pack4xU8(of_camera(pair));
    }
}
