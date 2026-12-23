// The two planes of colour of a picture woven into one, as video has them on a card: the two colours of a pair
// of pixels follow each other.

struct Settings {
    // Where the first plane of colour starts in the picture, in bytes, and how long each of them is.
    start: u32,
    length: u32,
}

var<immediate> settings: Settings;

@group(0) @binding(0) var<storage, read> picture: array<u32>;
@group(0) @binding(1) var<storage, read_write> woven: array<u32>;

fn sample(at: u32) -> u32 {
    return (picture[at / 4u] >> (at % 4u * 8u)) & 255u;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i >= arrayLength(&woven) {
        return;
    }
    let u = settings.start + i * 2u;
    let v = u + settings.length;
    woven[i] = sample(u) | sample(v) << 8u | sample(u + 1u) << 16u | sample(v + 1u) << 24u;
}
