//! Pictures for a file, and a look into it. The unit tests use this, too.

use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;

pub const WIDTH: u32 = 320;
pub const HEIGHT: u32 = 180;
/// The stream has a key picture so often, and that many pictures twice.
const KEY: usize = 30;

/// Real H.265, one access unit after another. Each begins with a unit of the kind 35, which marks that.
static STREAM: LazyLock<Vec<Vec<u8>>> = LazyLock::new(|| {
    let made = Command::new("ffmpeg")
        .args("-v error -f lavfi -i testsrc2=size=320x180:rate=30 -frames:v 60".split(' '))
        .args("-pix_fmt yuv420p -c:v libx265 -preset ultrafast".split(' '))
        .args([
            "-x265-params",
            "keyint=30:min-keyint=30:scenecut=0:bframes=0:aud=1:repeat-headers=1:log-level=none",
        ])
        .args(["-f", "hevc", "-"])
        .output()
        .expect("ffmpeg is needed");
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let mark = [0, 0, 0, 1, 35 << 1, 1];
    let starts = made.stdout.windows(mark.len()).enumerate();
    let starts: Vec<usize> = starts
        .filter(|(_, w)| *w == mark)
        .map(|(at, _)| at)
        .collect();
    let ends = starts.iter().skip(1).copied().chain([made.stdout.len()]);
    let units: Vec<_> = starts
        .iter()
        .zip(ends)
        .map(|(&s, e)| made.stdout[s..e].to_vec())
        .collect();
    assert_eq!(units.len(), 2 * KEY);
    units
});

/// The access unit of the picture `n` of a stream, and whether a player can begin there.
pub fn unit(n: usize) -> (Vec<u8>, bool) {
    (STREAM[n % STREAM.len()].clone(), n.is_multiple_of(KEY))
}

/// What a file is, as `ffprobe` says it without a complaint.
pub fn probe(file: &Path) -> serde_json::Value {
    let mut ffprobe = Command::new("ffprobe");
    let ffprobe = ffprobe.args(["-v", "error", "-of", "json"]);
    let ffprobe = ffprobe.args(["-show_format", "-show_streams", "-show_packets"]);
    let said = ffprobe.arg(file).output().unwrap();
    assert_eq!(String::from_utf8(said.stderr).unwrap(), "");
    assert!(said.status.success());
    serde_json::from_slice(&said.stdout).unwrap()
}
