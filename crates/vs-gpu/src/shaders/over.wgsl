// What lies over the fields of a view: names, frames, the look of an empty field. Its colours are already
// multiplied by how much they cover.

struct Settings {
    width: u32,
    height: u32,
}

var<immediate> settings: Settings;

@group(0) @binding(0) var<storage, read> over: array<u32>;
@group(0) @binding(1) var<storage, read_write> view: array<u32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= settings.width || id.y >= settings.height {
        return;
    }
    let at = id.y * settings.width + id.x;
    let top = unpack4xU8(over[at]);
    if top.a == 0u {
        return;
    }
    let under = unpack4xU8(view[at]);
    let seen = (under.rgb * (255u - top.a) + 127u) / 255u;
    view[at] = pack4xU8(vec4<u32>(min(top.rgb + seen, vec3<u32>(255u)), 255u));
}
