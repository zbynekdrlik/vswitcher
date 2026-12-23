// The picture of a camera made larger from its middle, as `fast_image_resize` does it on the processor: with
// the filter of Catmull and Rom, first down, then across, and whole numbers in between. So a picture looks the
// same whoever made it. Every invocation makes four pixels beside each other, so every row of a plane has to
// begin and end with a whole word.

struct Settings {
    width: u32,
    height: u32,
    // How large, at least 100.
    percent: u32,
}

var<immediate> settings: Settings;

@group(0) @binding(0) var<storage, read> came: array<u32>;
@group(0) @binding(1) var<storage, read_write> grown: array<u32>;

// Where on the picture that came the middle of a pixel is, counted from the middle of the first one.
fn source(at: u32, length: u32) -> f32 {
    let middle = f32(length) / 2.0;
    return (f32(at) + 0.5 - middle) * 100.0 / f32(settings.percent) + middle - 0.5;
}

// The first of the four neighbours that a pixel is made of. It may lie outside of the picture, and so may the
// last ones.
fn first(place: f32) -> i32 {
    return i32(floor(place)) - 1;
}

// How much the neighbours count, by how far the place is behind the second of them.
fn weights(behind: f32) -> vec4<f32> {
    let powers = vec4(1.0, behind, behind * behind, behind * behind * behind);
    return vec4(
        dot(powers, vec4(0.0, -0.5, 1.0, -0.5)),
        dot(powers, vec4(1.0, 0.0, -2.5, 1.5)),
        dot(powers, vec4(0.0, 0.5, 2.0, -1.5)),
        dot(powers, vec4(0.0, 0.0, -0.5, 0.5)),
    );
}

// The same without those outside of the picture. All together are one.
fn shares(place: f32, length: u32) -> vec4<f32> {
    let at = vec4(first(place)) + vec4(0, 1, 2, 3);
    let inside = (at >= vec4(0)) & (at < vec4(i32(length)));
    let some = select(vec4(0.0), weights(fract(place)), inside);
    return some / dot(some, vec4(1.0));
}

// What lies outside of the picture is read too, but it counts for nothing.
fn neighbour(place: i32, length: u32) -> u32 {
    return u32(clamp(place, 0, i32(length) - 1));
}

fn whole(values: vec4<f32>) -> vec4<f32> {
    return clamp(round(values), vec4(0.0), vec4(255.0));
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= arrayLength(&grown) {
        return;
    }
    // All in words: the brightness, then the two colours with half of its columns.
    let bright = settings.width * settings.height / 4u;
    let colour = bright / 2u;
    let is_colour = id.x >= bright;
    let start = select(0u, bright + (id.x - bright) / colour * colour, is_colour);
    let words = select(settings.width / 4u, settings.width / 8u, is_colour);
    let inside = id.x - start;
    let column = inside % words * 4u;

    // The four pixels are made of no more than three words of a row.
    let left = first(source(column, words * 4u));
    let word = left >> 2u;
    let y = source(inside / words, settings.height);
    let down = shares(y, settings.height);
    var sums: array<vec4<f32>, 3>;
    for (var j = 0; j < 4; j++) {
        let row = start + neighbour(first(y) + j, settings.height) * words;
        for (var i = 0; i < 3; i++) {
            sums[i] += down[j] * vec4<f32>(unpack4xU8(came[row + neighbour(word + i, words)]));
        }
    }
    var seen: array<f32, 12>;
    for (var i = 0; i < 3; i++) {
        let four = whole(sums[i]);
        for (var k = 0; k < 4; k++) {
            seen[i * 4 + k] = four[k];
        }
    }
    var made: vec4<f32>;
    for (var k = 0u; k < 4u; k++) {
        let x = source(column + k, words * 4u);
        let from_word = first(x) - word * 4;
        let four = vec4(seen[from_word], seen[from_word + 1], seen[from_word + 2], seen[from_word + 3]);
        made[k] = dot(shares(x, words * 4u), four);
    }
    grown[id.x] = pack4xU8(vec4<u32>(whole(made)));
}
