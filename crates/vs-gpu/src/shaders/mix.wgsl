// The program from one picture or from two. The planes of a picture follow each other in one run of
// bytes and all are mixed the same way, so the shader does not need to know where a plane starts.

struct Settings {
    // How much of the second picture is in the program, in parts of WHOLE. 0 is a cut.
    share: u32,
}

const WHOLE = 65536u;

var<immediate> settings: Settings;

@group(0) @binding(0) var<storage, read> first: array<u32>;
@group(0) @binding(1) var<storage, read> second: array<u32>;
@group(0) @binding(2) var<storage, read_write> program: array<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i >= arrayLength(&program) {
        return;
    }
    // The second picture was not copied to the card.
    if settings.share == 0u {
        program[i] = first[i];
        return;
    }
    // The same whole numbers as `Share::mix`, so both give the same bytes.
    let a = unpack4xU8(first[i]) * (WHOLE - settings.share);
    let b = unpack4xU8(second[i]) * settings.share;
    program[i] = pack4xU8((a + b + WHOLE / 2u) / WHOLE);
}
