use std::f64::consts::TAU;
use std::io::Result;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;
use tokio::time::{Instant, MissedTickBehavior, interval};

const RATE: u64 = 48_000;
/// In Hz.
const PITCH: f64 = 440.0;
/// How loud it is on the left, about -20 dB, and on the right.
const PEAKS: [f64; 2] = [0.1, 0.05];
const EVERY: Duration = Duration::from_millis(10);

/// What the simulator has as the sound of the program, from now on: a tone, on the right quieter than on the left. Has to
/// be called inside of tokio.
pub fn tone() -> Result<UnixStream> {
    let (ours, theirs) = UnixStream::pair()?;
    tokio::spawn(hum(ours));
    Ok(theirs)
}

/// Until nobody takes it any more.
async fn hum(mut listener: UnixStream) {
    let start = Instant::now();
    let mut clock = interval(EVERY);
    clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut at = 0;
    loop {
        clock.tick().await;
        let to = start.elapsed().as_millis() as u64 * RATE / 1000;
        let bytes: Vec<_> = (at..to).flat_map(sample).collect();
        if listener.write_all(&bytes).await.is_err() {
            return;
        }
        at = to;
    }
}

/// Left and right of a sample.
fn sample(at: u64) -> impl Iterator<Item = u8> {
    // In each second it is the same.
    let wave = (TAU * PITCH * (at % RATE) as f64 / RATE as f64).sin();
    PEAKS
        .into_iter()
        .flat_map(move |peak| ((peak * wave) as f32).to_le_bytes())
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncReadExt;
    use tokio::time::timeout;

    use super::*;

    #[tokio::test]
    async fn it_is_a_tone_of_440_hz_that_comes_as_time_goes_on() {
        let mut heard = tone().unwrap();
        let start = Instant::now();
        // Half a second.
        let mut bytes = vec![0; RATE as usize / 2 * 8];
        let came = timeout(Duration::from_secs(20), heard.read_exact(&mut bytes)).await;
        came.expect("it does not come").unwrap();
        assert!(start.elapsed() >= Duration::from_millis(480), "it is early");

        let samples: Vec<_> = (bytes.as_chunks().0.iter())
            .map(|x| f32::from_le_bytes(*x))
            .collect();
        for (side, wanted) in [0.1, 0.05].into_iter().enumerate() {
            let side: Vec<_> = samples.iter().skip(side).step_by(2).collect();
            let peak = side.iter().fold(0.0f32, |peak, x| peak.max(x.abs()));
            assert!((peak - wanted).abs() < 0.001, "{peak}");
            let ups = side.windows(2).filter(|x| *x[0] < 0.0 && *x[1] >= 0.0);
            let ups = ups.count();
            assert!((219..=221).contains(&ups), "{ups} waves in half a second");
        }
    }
}
