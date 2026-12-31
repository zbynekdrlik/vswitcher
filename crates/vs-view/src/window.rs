use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, bail};
use card_share::ShareName;
use jiff::ZonedDateTime;
use tracing::{info, warn};
use vs_api::{Command, State, ViewId};
use vs_feed::Ages;
use vs_hand::{Hand, Key};
use vs_look::{Face, Fill, Spot, faces, paint, spots};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::PhysicalKey;
use winit::monitor::MonitorHandle;
use winit::window::{Fullscreen, Window, WindowId};

use crate::feed::Feed;
use crate::frame::Frame;
use crate::glass::{Glass, Sheet};
use crate::keyboard::Keyboard;
use crate::panel::Panel;
use crate::{Bar, Shown};
use vs_client::{News, Remote};

/// How long the answer to a command stays on the bar.
const NOTICE: Duration = Duration::from_secs(4);

/// What is handled this soon after a drawing may have waited for its end.
const AT_ONCE: Duration = Duration::from_millis(20);

pub struct Setup {
    /// The host and port of vswitcher.
    pub server: String,
    /// A window of this size. Without it the window takes the whole screen.
    pub size: Option<(u32, u32)>,
    /// The name of the screen, as `xrandr` says it. Without it, it is the main one.
    pub screen: Option<String>,
    /// A part of the name of the graphics card. Without it, it is the strongest one. The multiview needs the
    /// card on which vswitcher draws.
    pub card: Option<String>,
    /// The directory in which vswitcher offers the multiview.
    pub share: PathBuf,
}

/// What wakes the window up.
enum Wake {
    News(News),
    /// The picture is another one, or there is none any more.
    Picture,
}

/// Shows the operator's screen until its window is closed.
pub fn run(setup: Setup) -> anyhow::Result<()> {
    let events = EventLoop::<Wake>::with_user_event().build()?;
    let proxy = events.create_proxy();
    let news = {
        let proxy = proxy.clone();
        move |news| proxy.send_event(Wake::News(news)).is_ok()
    };
    let remote = Remote::start("vswitcher-view", setup.server.clone(), news)?;
    let mut app = App {
        setup,
        proxy,
        remote,
        known: Known::default(),
        cursor: PhysicalPosition::default(),
        keyboard: Keyboard::default(),
        drawn: None,
        open: None,
        failure: None,
        began: Instant::now(),
    };
    events.run_app(&mut app)?;
    app.failure.map_or(Ok(()), Err)
}

struct App {
    setup: Setup,
    proxy: EventLoopProxy<Wake>,
    remote: Remote,
    known: Known,
    cursor: PhysicalPosition<f64>,
    keyboard: Keyboard,
    /// When the last drawing began and ended.
    drawn: Option<(Instant, Instant)>,
    open: Option<Open>,
    failure: Option<anyhow::Error>,
    /// The moment from which the hand counts its time.
    began: Instant,
}

/// What the connection to vswitcher and the operator have said. Nothing of it outlives the connection.
#[derive(Default)]
struct Known {
    /// `None` without a connection.
    state: Option<Arc<State>>,
    hand: Hand,
    /// What to tell the operator, and until when.
    notice: Option<(&'static str, Instant)>,
}

impl Known {
    fn hear(&mut self, news: News, now: Instant) {
        let words = match news {
            News::State(state) => {
                self.state = Some(state);
                return;
            }
            News::Away => {
                *self = Self::default();
                return;
            }
            News::Refused(code) => vs_words::refused(code),
            News::Warned(warning) => vs_words::warned(warning),
        };
        self.notice = Some((words, now + NOTICE));
    }

    fn notice(&self, now: Instant) -> Option<&'static str> {
        let (words, until) = self.notice?;
        (now < until).then_some(words)
    }
}

struct Open {
    window: Arc<Window>,
    /// The multiview from vswitcher. `None` when this card cannot get it.
    feed: Option<Feed>,
    ages: Ages,
    glass: Glass,
    /// What is shown instead while there is no picture: the fields with their names.
    view: Option<(Vec<Face>, Sheet)>,
    bar: Option<(Bar, Sheet)>,
}

impl App {
    fn open(&self, events: &ActiveEventLoop) -> anyhow::Result<Open> {
        let window = Window::default_attributes().with_title("vswitcher");
        // A smaller window can be moved to another screen.
        let mut panel = None;
        let window = match self.setup.size {
            Some((width, height)) => window.with_inner_size(PhysicalSize::new(width, height)),
            None => {
                let screen = screen(events, self.setup.screen.as_deref())?;
                panel = screen.name();
                // A window manager does the same, but there may be none.
                window
                    .with_position(screen.position())
                    .with_inner_size(screen.size())
                    .with_fullscreen(Some(Fullscreen::Borderless(Some(screen))))
            }
        };
        let window = Arc::new(events.create_window(window)?);
        let glass = Glass::new(Arc::clone(&window), self.setup.card.as_deref())?;
        let feed = if glass.card().can_share() {
            let name = ShareName::under(&self.setup.share, &vs_feed::view(ViewId::Multiview))?;
            let proxy = self.proxy.clone();
            let news = move || proxy.send_event(Wake::Picture).is_ok();
            let mut panel = panel.as_deref().and_then(Panel::behind);
            let wait = move |slot| {
                if let Some(panel) = &mut panel {
                    panel.wait(slot);
                }
            };
            Some(Feed::start(glass.card().clone(), name, wait, news)?)
        } else {
            warn!("this card cannot show the pictures of vswitcher");
            None
        };
        Ok(Open {
            window,
            feed,
            ages: Ages::new("the multiview"),
            glass,
            view: None,
            bar: None,
        })
    }

    fn redraw(&self) {
        if let Some(open) = &self.open {
            open.window.request_redraw();
        }
    }

    fn draw(&mut self) -> anyhow::Result<()> {
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        // Whoever looks at old pictures or an old state would believe that they are live.
        if self.remote.has_ended() {
            bail!("the connection to vswitcher is gone");
        }
        if open.feed.as_ref().is_some_and(Feed::has_ended) {
            bail!("nobody takes the multiview any more");
        }
        let state = self.known.state.as_deref();
        let frame = frame(open.glass.size(), state);
        if !frame.is_seen() {
            return Ok(());
        }

        let shot = open.feed.as_ref().and_then(Feed::newest);
        let shown = Shown {
            state,
            has_view: shot.is_some(),
            is_choosing: self.known.hand.is_choosing(),
            notice: self.known.notice(Instant::now()),
            now: &ZonedDateTime::now(),
        };
        let bar = Bar::new(frame.bar.width, frame.bar.height, &shown);
        if open.bar.as_ref().is_none_or(|(before, _)| *before != bar) {
            let sheet = open.glass.sheet(bar.width, bar.height, &bar.paint());
            open.bar = Some((bar, sheet));
        }

        let picture = shot.as_ref().map(|shot| open.glass.hang(&shot.texture));
        // The picture has everything in it. Only while there is none this window paints the fields itself.
        // Without a connection nobody knows what is in program, so then it shows nothing.
        let layout = state.and_then(|state| Some((state, state.views.get(&ViewId::Multiview)?)));
        match layout.filter(|_| picture.is_none()) {
            None => open.view = None,
            Some((state, layout)) => {
                let spots: Vec<Spot> = spots(layout);
                let faces = faces(&spots, state, |_| Fill::Unseen);
                if open
                    .view
                    .as_ref()
                    .is_none_or(|(before, _)| *before != faces)
                {
                    let (width, height) = (layout.width, layout.height);
                    let pixels = paint(ViewId::Multiview, width, height, &faces);
                    open.view = Some((faces, open.glass.sheet(width, height, &pixels)));
                }
            }
        }

        let own = open.view.as_ref().map(|(_, sheet)| sheet);
        let view = picture.as_ref().or(own).map(|sheet| (sheet, frame.view));
        let bar = open.bar.as_ref().map(|(_, sheet)| (sheet, frame.bar));
        let sheets: Vec<_> = view.into_iter().chain(bar).collect();
        open.window.pre_present_notify();
        if open.glass.draw(&sheets)? {
            if let Some(shot) = shot {
                open.ages.shown(shot.grid_ns, SystemTime::now());
            }
        } else {
            open.window.request_redraw();
        }
        Ok(())
    }

    fn press(&mut self) {
        let (Some(open), Some(state)) = (&self.open, self.known.state.clone()) else {
            return;
        };
        let now = Instant::now();
        let since = pressed_since(self.drawn, now);
        let PhysicalPosition { x, y } = self.cursor;
        let frame = frame(open.glass.size(), Some(&state));
        if !frame.is_seen() {
            return;
        }
        let command = if y >= f64::from(frame.bar.y) {
            let action = (open.bar.as_ref())
                .and_then(|(bar, _)| bar.action_at(x as u32, y as u32 - frame.bar.y));
            action.and_then(|action| self.known.hand.action(action, &state))
        } else {
            let layout = state.views.get(&ViewId::Multiview);
            let field = layout.and_then(|layout| frame.field_at(layout, x, y));
            field.and_then(|(number, source)| {
                let [since, now] = [since, now].map(|at| at.duration_since(self.began));
                let hand = &mut self.known.hand;
                hand.field(number, &source, &state, since, now)
            })
        };
        self.act(command);
    }

    fn key(&mut self, key: Key) {
        if let Some(state) = self.known.state.clone() {
            let command = self.known.hand.key(key, &state);
            self.act(command);
        }
    }

    fn act(&mut self, command: Option<Command>) {
        if let Some(command) = command {
            self.remote.send(command);
        }
        self.redraw();
    }

    /// Ends the program. Whoever started it starts it again, with everything new.
    fn fail(&mut self, events: &ActiveEventLoop, why: anyhow::Error) {
        self.failure = Some(why);
        events.exit();
    }
}

impl ApplicationHandler<Wake> for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.open.is_none() {
            match self.open(events) {
                Ok(open) => self.open = Some(open),
                Err(why) => self.fail(events, why),
            }
        }
    }

    fn new_events(&mut self, _: &ActiveEventLoop, cause: StartCause) {
        if let StartCause::ResumeTimeReached { .. } = cause {
            self.redraw();
        }
    }

    /// The clock goes on every second.
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let gone = ZonedDateTime::now().subsec_nanosecond().unsigned_abs();
        let rest = Duration::from_secs(1).saturating_sub(Duration::from_nanos(gone.into()));
        events.set_control_flow(ControlFlow::wait_duration(rest));
    }

    fn user_event(&mut self, _: &ActiveEventLoop, wake: Wake) {
        let Wake::News(news) = wake else {
            self.redraw();
            return;
        };
        self.known.hear(news, Instant::now());
        self.redraw();
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                info!("the window was closed");
                events.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(open) = &mut self.open {
                    open.glass.resize(size.width, size.height);
                }
                self.redraw();
            }
            WindowEvent::RedrawRequested => {
                let start = Instant::now();
                if let Err(why) = self.draw() {
                    self.fail(events, why);
                }
                self.drawn = Some((start, Instant::now()));
            }
            WindowEvent::CursorMoved { position, .. } => self.cursor = position,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.press(),
            // What is released from now on is told to somebody else.
            WindowEvent::Focused(false) => self.keyboard = Keyboard::default(),
            WindowEvent::ModifiersChanged(keys) => self.keyboard.hold(keys.state()),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                if let PhysicalKey::Code(code) = event.physical_key
                    && let Some(key) = self.keyboard.turn(code, event.state, is_synthetic)
                {
                    self.key(key);
                }
            }
            _ => {}
        }
    }
}

/// The screen of this name, or the main one.
fn screen(events: &ActiveEventLoop, name: Option<&str>) -> anyhow::Result<MonitorHandle> {
    let mut all = events.available_monitors();
    match name {
        None => (events.primary_monitor().or_else(|| all.next())).context("there is no screen"),
        Some(name) => (all.find(|s| s.name().as_deref() == Some(name)))
            .with_context(|| format!("there is no screen {name}")),
    }
}

fn frame(window: (u32, u32), state: Option<&State>) -> Frame {
    let view = state.and_then(|state| state.views.get(&ViewId::Multiview));
    Frame::new(window, view.map_or((16, 9), |v| (v.width, v.height)))
}

/// When something that is handled now can have been pressed at the earliest. While the window is drawn, all
/// that is pressed waits.
fn pressed_since(drawn: Option<(Instant, Instant)>, now: Instant) -> Instant {
    match drawn {
        Some((start, end)) if now.saturating_duration_since(end) < AT_ONCE => start,
        _ => now,
    }
}

#[cfg(test)]
mod tests {
    use vs_api::{ErrorCode, Warning};

    use super::*;

    #[test]
    fn a_notice_is_shown_for_a_while_and_not_after_the_connection() {
        let now = Instant::now();
        let mut known = Known::default();
        assert_eq!(known.notice(now), None);
        known.hear(News::Warned(Warning::NoSignal), now);
        known.hear(News::Refused(ErrorCode::TransitionActive), now);
        let words = Some(vs_words::refused(ErrorCode::TransitionActive));
        assert_eq!(known.notice(now), words);
        assert_eq!(known.notice(now + NOTICE - Duration::from_nanos(1)), words);
        assert_eq!(known.notice(now + NOTICE), None);
        known.hear(News::Away, now);
        assert_eq!(known.notice(now), None);
    }

    #[test]
    fn what_was_pressed_during_a_drawing_waited() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(pressed_since(None, at(5)), at(5));
        let drawn = Some((start, at(500)));
        assert_eq!(pressed_since(drawn, at(500)), start);
        assert_eq!(pressed_since(drawn, at(519)), start);
        assert_eq!(pressed_since(drawn, at(520)), at(520));
    }
}
