//! How the computer itself is. Asking can take long, so a thread of its own does it, and nobody waits for that.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use std::{io, thread};

use serde::Deserialize;
use tracing::{info, warn};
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
                let mut told = None;
                while let Some(newest) = shared.upgrade() {
                    let now = asked.now();
                    if is_new(&mut told, now.lacks_memory()) {
                        tell(now);
                    }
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

/// At the start and at every change.
fn is_new(told: &mut Option<bool>, now: bool) -> bool {
    told.replace(now) != Some(now)
}

/// What the box itself says, in the words of the API.
fn told(now: rig_computer::Now) -> Computer {
    let rig_computer::Now {
        processor,
        card,
        memory_percent,
    } = now;
    Computer {
        card_percent: card.percent,
        card_celsius: card.celsius,
        processor_percent: processor.percent,
        processor_celsius: processor.celsius,
        memory_percent,
        ..Computer::default()
    }
}

fn tell(now: Computer) {
    let percent = now.memory_percent.unwrap_or_default();
    if now.lacks_memory() {
        warn!("{percent} % of the memory of the computer is taken, too little is left");
    } else {
        info!("{percent} % of the memory of the computer is taken");
    }
}

struct Asked {
    clock: String,
    agent: Agent,
    computer: rig_computer::Computer,
}

impl Asked {
    fn new(clock: String) -> Self {
        let patient = Agent::config_builder().timeout_global(Some(PATIENCE));
        Self {
            clock,
            agent: patient.build().into(),
            computer: rig_computer::Computer::new(),
        }
    }

    fn now(&mut self) -> Computer {
        Computer {
            clock_locked: self.is_locked(),
            memory_locked: Some(rig_memory::is_kept()),
            ..told(self.computer.now())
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

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    use super::*;

    #[test]
    fn that_too_little_memory_is_left_is_told_once() {
        let mut told = None;
        let is_new = [false, false, true, true, false].map(|now| is_new(&mut told, now));
        assert_eq!(is_new, [true, false, true, false, true]);
    }

    #[test]
    fn how_busy_and_how_hot_each_part_is_goes_to_its_own_place() {
        let load = |percent, celsius| rig_computer::Load {
            percent: Some(percent),
            celsius: Some(celsius),
        };
        let now = rig_computer::Now {
            processor: load(27, 86),
            card: load(40, 50),
            memory_percent: Some(35),
        };
        let computer = Computer {
            card_percent: Some(40),
            card_celsius: Some(50),
            processor_percent: Some(27),
            processor_celsius: Some(86),
            memory_percent: Some(35),
            clock_locked: None,
            memory_locked: None,
        };
        assert_eq!(told(now), computer);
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
        let now = watch.now();
        assert_eq!(now.clock_locked, Some(true));
        assert!(matches!(now.memory_percent, Some(1..=100)), "{now:?}");
        assert_eq!(
            now.memory_locked,
            Some(false),
            "nobody has asked for it here"
        );
        let shared = Arc::downgrade(&watch.0);
        drop(watch);
        while shared.upgrade().is_some() {
            assert!(Instant::now() < end, "it goes on");
            thread::sleep(Duration::from_millis(20));
        }
    }
}
