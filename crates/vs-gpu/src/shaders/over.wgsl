// What lies over the fields of a view: names, frames, the look of an empty field, and a small picture somewhere
// in it. Its colours are already multiplied by how much they cover.

struct Settings {
    // Its place in the view, and its size.
    x: u32,
    y: u32,
    columns: u32,
    rows: u32,
    // The width of the view.
    view: u32,
}

var<immediate> settings: Settings;

@group(0) @binding(0) var<storage, read> over: array<u32>;
@group(0) @binding(1) var<storage, read_write> view: array<u32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= settings.columns || id.y >= settings.rows {
        return;
    }
    let top = unpack4xU8(over[id.y * settings.columns + id.x]);
    if top.a == 0u {
        return;
    }
    let at = (settings.y + id.y) * settings.view + settings.x + id.x;
    let under = unpack4xU8(view[at]);
    let seen = (under.rgb * (255u - top.a) + 127u) / 255u;
    view[at] = pack4xU8(vec4<u32>(min(top.rgb + seen, vec3<u32>(255u)), 255u));
}
