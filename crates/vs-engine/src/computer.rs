//! How the computer itself is. Asking can take long, so a thread of its own does it, and nobody waits for that.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use std::{fs, io, thread};

use nvml_wrapper::Nvml;
use serde::Deserialize;
use tracing::info;
use ureq::Agent;
use vs_api::Computer;

const EVERY: Duration = Duration::from_secs(1);
/// How long the program that keeps the clock may think.
const PATIENCE: Duration = Duration::from_secs(1);

/// The newest answers. The thread ends when this is dropped, or a little later: nobody waits for that either.
pub(crate) struct Watch(Arc<Mutex<Computer>>);

impl Watch {
    /// `clock` is the address where the program that keeps the clock of the box says how it goes.
    pub fn start(clock: String) -> io::Result<Self> {
        let newest = Arc::<Mutex<Computer>>::default();
        let shared = Arc::downgrade(&newest);
        thread::Builder::new()
            .name("computer".into())
            .spawn(move || {
                let mut asked = Asked::new(clock);
                while let Some(newest) = shared.upgrade() {
                    let now = asked.now();
                    *newest.lock().unwrap_or_else(PoisonError::into_inner) = now;
                    drop(newest);
                    thread::sleep(EVERY);
                }
            })?;
        Ok(Self(newest))
    }

    pub fn now(&self) -> Computer {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Asked {
    clock: String,
    agent: Agent,
    cores: Option<Cores>,
    card: Card,
}

impl Asked {
    fn new(clock: String) -> Self {
        let patient = Agent::config_builder().timeout_global(Some(PATIENCE));
        Self {
            clock,
            agent: patient.build().into(),
            cores: None,
            card: Card::default(),
        }
    }

    fn now(&mut self) -> Computer {
        let cores = fs::read_to_string("/proc/stat").ok();
        let cores = cores.as_deref().and_then(Cores::read);
        let before = std::mem::replace(&mut self.cores, cores);
        Computer {
            clock_locked: self.is_locked(),
            card_percent: self.card.percent(),
            processor_percent: cores
                .zip(before)
                .and_then(|(now, before)| now.since(before)),
        }
    }

    fn is_locked(&self) -> Option<bool> {
        #[derive(Deserialize)]
        struct Clock {
            is_locked: bool,
        }
        let mut answer = self.agent.get(&self.clock).call().ok()?;
        let text = answer.body_mut().read_to_string().ok()?;
        let clock: Clock = serde_json::from_str(&text).ok()?;
        Some(clock.is_locked)
    }
}

/// What the cores have done since the box started, together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cores {
    all: u64,
    idle: u64,
}

impl Cores {
    /// From the first line of `/proc/stat`: user, nice, system, idle, iowait, irq, softirq, steal, and twice what is in
    /// the first two already.
    fn read(text: &str) -> Option<Self> {
        let numbers = text.lines().next()?.strip_prefix("cpu ")?;
        let numbers = numbers.split_whitespace().take(8);
        let numbers: Vec<u64> = numbers.map(str::parse).collect::<Result<_, _>>().ok()?;
        let [_, _, _, idle, waits, ..] = numbers[..] else {
            return None;
        };
        Some(Self {
            all: numbers.iter().sum(),
            idle: idle + waits,
        })
    }

    /// How busy they were, in percent.
    fn since(self, before: Self) -> Option<u32> {
        let all = self.all.checked_sub(before.all).filter(|all| *all > 0)?;
        let idle = self.idle.saturating_sub(before.idle).min(all);
        u32::try_from((all - idle) * 100 / all).ok()
    }
}

/// The first card of NVIDIA. No other maker's card says how busy it is without more programs.
#[derive(Default)]
struct Card {
    open: Option<Nvml>,
    /// Whether the log says already that there is none.
    is_told: bool,
}

impl Card {
    fn percent(&mut self) -> Option<u32> {
        if self.open.is_none() {
            match Nvml::init() {
                Ok(open) => self.open = Some(open),
                Err(why) if !self.is_told => {
                    info!("nobody says how busy the graphics card is: {why}");
                    self.is_told = true;
                }
                Err(_) => {}
            }
        }
        let card = self.open.as_ref()?.device_by_index(0).ok()?;
        Some(card.utilization_rates().ok()?.gpu)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    use super::*;

    const START: &str = "cpu  100 20 30 800 50 4 6 0 90 10\ncpu0 1 2 3 4 5 6 7 8 9 10\n";

    #[test]
    fn the_cores_are_busy_when_they_are_not_idle() {
        let before = Cores::read(START).unwrap();
        assert_eq!(
            before,
            Cores {
                all: 1010,
                idle: 850
            }
        );
        let after = |busy, idle, waits| {
            let text = format!(
                "cpu  {} 20 30 {} {} 4 6 0 0 0",
                100 + busy,
                800 + idle,
                50 + waits
            );
            Cores::read(&text).unwrap().since(before)
        };
        assert_eq!(after(24, 70, 6), Some(24));
        assert_eq!(after(100, 0, 0), Some(100));
        assert_eq!(after(0, 0, 0), None, "no time passed");
        assert_eq!(before.since(Cores { all: 2000, idle: 0 }), None);
        for wrong in ["", "cpu0 1 2 3 4 5", "cpu  1 2 3 4", "cpu  1 2 x 4 5"] {
            assert_eq!(Cores::read(wrong), None, "{wrong}");
        }
    }

    /// Answers each question with the next of these.
    fn clock(answers: &'static [&'static str]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            for text in answers {
                let (mut asked, _) = listener.accept().unwrap();
                let _ = asked.read(&mut [0; 4096]).unwrap();
                let length = text.len();
                let head =
                    format!("HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: {length}");
                write!(asked, "{head}\r\n\r\n{text}").unwrap();
            }
        });
        format!("http://{address}/status")
    }

    #[test]
    fn who_keeps_the_clock_says_whether_it_goes_right() {
        let answers = &[
            r#"{"offset_ns": 5, "is_locked": true}"#,
            r#"{"is_locked": false}"#,
            r#"{"settled": true}"#,
        ];
        let asked = Asked::new(clock(answers));
        let said = [(); 4].map(|()| asked.is_locked());
        assert_eq!(said, [Some(true), Some(false), None, None]);
    }

    #[test]
    fn the_newest_answers_are_there_after_a_while() {
        const LOCKED: &str = r#"{"is_locked": true}"#;
        let watch = Watch::start(clock(&[LOCKED; 20])).unwrap();
        let end = Instant::now() + Duration::from_secs(15);
        while watch.now().clock_locked.is_none() || watch.now().processor_percent.is_none() {
            assert!(Instant::now() < end, "only {:?}", watch.now());
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(watch.now().clock_locked, Some(true));
        let shared = Arc::downgrade(&watch.0);
        drop(watch);
        while shared.upgrade().is_some() {
            assert!(Instant::now() < end, "it goes on");
            thread::sleep(Duration::from_millis(20));
        }
    }
}
