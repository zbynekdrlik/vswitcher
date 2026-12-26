// The program from one picture or from two, each with what lies over it. The planes of a picture follow each
// other in one run of bytes and all are mixed the same way, so the shader does not need to know where a plane
// starts.

// The layers over one picture, from below: where each starts, in bytes, and how much of it there is, in parts
// of WHOLE.
struct Over {
    a: vec2<u32>,
    b: vec2<u32>,
    c: vec2<u32>,
    d: vec2<u32>,
    e: vec2<u32>,
    f: vec2<u32>,
}

struct Settings {
    // How much of the second picture is in the program, in parts of WHOLE. 0 is a cut.
    share: u32,
    // The bytes of a picture. So far behind the colours of a layer is how much they cover.
    bytes: u32,
    over_first: Over,
    over_second: Over,
}

const WHOLE = 65536u;
// So much of a layer that covers all, in the units of `cover * level`.
const ALL = 255u * WHOLE;

var<immediate> settings: Settings;

@group(0) @binding(0) var<storage, read> first: array<u32>;
@group(0) @binding(1) var<storage, read> second: array<u32>;
@group(0) @binding(2) var<storage, read> layers: array<u32>;
@group(0) @binding(3) var<storage, read_write> program: array<u32>;

// Four bytes with a layer over them.
fn lay(seen: vec4<u32>, layer: vec2<u32>, i: u32) -> vec4<u32> {
    let level = layer.y;
    if level == 0u {
        return seen;
    }
    let at = layer.x / 4u + i;
    let colour = unpack4xU8(layers[at]);
    let cover = unpack4xU8(layers[at + settings.bytes / 4u]);
    // No colour is higher than its cover, so this fits 32 bits.
    return (seen * (ALL - cover * level) + colour * (level * 255u) + ALL / 2u) / ALL;
}

fn side(picture: u32, i: u32, over: Over) -> vec4<u32> {
    let lower = lay(lay(lay(unpack4xU8(picture), over.a, i), over.b, i), over.c, i);
    return lay(lay(lay(lower, over.d, i), over.e, i), over.f, i);
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i >= arrayLength(&program) {
        return;
    }
    let a = side(first[i], i, settings.over_first);
    // The second picture was not copied to the card.
    if settings.share == 0u {
        program[i] = pack4xU8(a);
        return;
    }
    // The same whole numbers as `Share::mix`, so both give the same bytes.
    let b = side(second[i], i, settings.over_second);
    let sum = a * (WHOLE - settings.share) + b * settings.share;
    program[i] = pack4xU8((sum + WHOLE / 2u) / WHOLE);
}
