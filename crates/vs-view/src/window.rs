use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Context;
use card_share::ShareName;
use jiff::ZonedDateTime;
use tracing::{info, warn};
use vs_api::{CgLayer, Command, State, TransitionKind, ViewId};
use vs_look::{Face, Spot, faces, paint, spots};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, KeyEvent, MouseButton, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::monitor::MonitorHandle;
use winit::window::{Fullscreen, Window, WindowId};

use crate::ages::Ages;
use crate::feed::Feed;
use crate::frame::Frame;
use crate::glass::{Glass, Sheet};
use crate::{Action, Bar, Hand, Key, News, Remote, Shown, notice};

/// How long the answer to a command stays on the bar.
const NOTICE: Duration = Duration::from_secs(4);

/// The name of the multiview among the pictures that vswitcher offers.
const MULTIVIEW: &str = "vswitcher/multiview";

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
    let remote = Remote::start(setup.server.clone(), news)?;
    let mut app = App {
        setup,
        proxy,
        remote,
        state: None,
        hand: Hand::default(),
        notice: None,
        cursor: PhysicalPosition::default(),
        is_shift: false,
        open: None,
        failure: None,
    };
    events.run_app(&mut app)?;
    app.failure.map_or(Ok(()), Err)
}

struct App {
    setup: Setup,
    proxy: EventLoopProxy<Wake>,
    remote: Remote,
    /// `None` without a connection.
    state: Option<Arc<State>>,
    hand: Hand,
    /// What to tell the operator, and until when.
    notice: Option<(&'static str, Instant)>,
    cursor: PhysicalPosition<f64>,
    is_shift: bool,
    open: Option<Open>,
    failure: Option<anyhow::Error>,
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
        let window = match self.setup.size {
            Some((width, height)) => window.with_inner_size(PhysicalSize::new(width, height)),
            None => {
                let screen = screen(events, self.setup.screen.as_deref())?;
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
            let name = ShareName::under(&self.setup.share, MULTIVIEW)?;
            let proxy = self.proxy.clone();
            let news = move || proxy.send_event(Wake::Picture).is_ok();
            Some(Feed::start(glass.card().clone(), name, news)?)
        } else {
            warn!("this card cannot show the pictures of vswitcher");
            None
        };
        Ok(Open {
            window,
            feed,
            ages: Ages::default(),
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
        let state = self.state.as_deref();
        let frame = frame(open.glass.size(), state);

        let now = Instant::now();
        (self.notice).take_if(|(_, until)| until.checked_duration_since(now).is_none());
        let shown = Shown {
            state,
            is_choosing: self.hand.is_choosing(),
            notice: self.notice.map(|(words, _)| words),
            now: &ZonedDateTime::now(),
        };
        let bar = Bar::new(frame.bar.width, frame.bar.height, &shown);
        if open.bar.as_ref().is_none_or(|(before, _)| *before != bar) {
            let sheet = open.glass.sheet(bar.width, bar.height, &bar.paint());
            open.bar = Some((bar, sheet));
        }

        let shot = open.feed.as_ref().and_then(Feed::newest);
        let picture = shot.as_ref().map(|shot| open.glass.hang(&shot.texture));
        // The picture has everything in it. Only while there is none this window paints the fields itself.
        // Without a connection nobody knows what is in program, so then it shows nothing.
        let layout = state.and_then(|state| Some((state, state.views.get(&ViewId::Multiview)?)));
        match layout.filter(|_| picture.is_none()) {
            None => open.view = None,
            Some((state, layout)) => {
                let spots: Vec<Spot> = spots(layout);
                let faces = faces(&spots, state, |_| false);
                if open
                    .view
                    .as_ref()
                    .is_none_or(|(before, _)| *before != faces)
                {
                    let (width, height) = (layout.width, layout.height);
                    let pixels = paint(width, height, &faces);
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
        let (Some(open), Some(state)) = (&self.open, self.state.clone()) else {
            return;
        };
        let PhysicalPosition { x, y } = self.cursor;
        let frame = frame(open.glass.size(), Some(&state));
        let command = if y >= f64::from(frame.bar.y) {
            let action = (open.bar.as_ref())
                .and_then(|(bar, _)| bar.action_at(x as u32, y as u32 - frame.bar.y));
            action.and_then(|action| self.hand.action(action, &state))
        } else {
            let layout = state.views.get(&ViewId::Multiview);
            let field = layout.and_then(|layout| frame.field_at(layout, x, y));
            field.and_then(|(number, source)| {
                self.hand.field(number, &source, &state, Instant::now())
            })
        };
        self.act(command);
    }

    fn key(&mut self, event: &KeyEvent) {
        // A key that is held must not cut again and again.
        if event.state != ElementState::Pressed || event.repeat {
            return;
        }
        let PhysicalKey::Code(code) = event.physical_key else {
            return;
        };
        let (Some(key), Some(state)) = (key(code, self.is_shift), self.state.clone()) else {
            return;
        };
        let command = self.hand.key(key, &state);
        self.act(command);
    }

    fn act(&mut self, command: Option<Command>) {
        if let Some(command) = command {
            self.remote.send(command);
        }
        self.redraw();
    }

    /// Ends the program. It is started again from outside, with everything new.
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
        let words = match news {
            News::State(state) => {
                self.state = Some(state);
                None
            }
            News::Away => {
                self.state = None;
                self.hand = Hand::default();
                None
            }
            News::Refused(code) => Some(notice::refused(code)),
            News::Warned(warning) => Some(notice::warned(warning)),
        };
        if let Some(words) = words {
            self.notice = Some((words, Instant::now() + NOTICE));
        }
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
                if let Err(why) = self.draw() {
                    self.fail(events, why);
                }
            }
            WindowEvent::CursorMoved { position, .. } => self.cursor = position,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.press(),
            WindowEvent::ModifiersChanged(keys) => self.is_shift = keys.state().shift_key(),
            WindowEvent::KeyboardInput { event, .. } => self.key(&event),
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

/// The keys by their place, so that the row of digits works also on a Slovak keyboard.
fn key(code: KeyCode, is_shift: bool) -> Option<Key> {
    let camera = |number| Key::Camera {
        number,
        program: is_shift,
    };
    Some(match code {
        KeyCode::Digit1 | KeyCode::Numpad1 => camera(1),
        KeyCode::Digit2 | KeyCode::Numpad2 => camera(2),
        KeyCode::Digit3 | KeyCode::Numpad3 => camera(3),
        KeyCode::Digit4 | KeyCode::Numpad4 => camera(4),
        KeyCode::Digit5 | KeyCode::Numpad5 => camera(5),
        KeyCode::Digit6 | KeyCode::Numpad6 => camera(6),
        KeyCode::Digit7 | KeyCode::Numpad7 => camera(7),
        KeyCode::Digit8 | KeyCode::Numpad8 => camera(8),
        KeyCode::Digit9 | KeyCode::Numpad9 => camera(9),
        KeyCode::Space => Key::Action(Action::Take(TransitionKind::Cut)),
        KeyCode::Enter | KeyCode::NumpadEnter => Key::Action(Action::Take(TransitionKind::Fade)),
        KeyCode::KeyP => Key::Action(Action::Cg(CgLayer::Presenter)),
        KeyCode::KeyS => Key::Action(Action::Cg(CgLayer::SpProgram)),
        KeyCode::KeyM => Key::Action(Action::ChooseModeratori),
        KeyCode::Escape => Key::Cancel,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_its_meaning() {
        let digits = [
            (KeyCode::Digit1, KeyCode::Numpad1),
            (KeyCode::Digit2, KeyCode::Numpad2),
            (KeyCode::Digit3, KeyCode::Numpad3),
            (KeyCode::Digit4, KeyCode::Numpad4),
            (KeyCode::Digit5, KeyCode::Numpad5),
            (KeyCode::Digit6, KeyCode::Numpad6),
            (KeyCode::Digit7, KeyCode::Numpad7),
            (KeyCode::Digit8, KeyCode::Numpad8),
            (KeyCode::Digit9, KeyCode::Numpad9),
        ];
        for (n, (digit, numpad)) in digits.into_iter().enumerate() {
            for program in [false, true] {
                let number = n + 1;
                let wanted = Some(Key::Camera { number, program });
                assert_eq!([key(digit, program), key(numpad, program)], [wanted; 2]);
            }
        }
        for (code, wanted) in [
            (KeyCode::Space, Action::Take(TransitionKind::Cut)),
            (KeyCode::Enter, Action::Take(TransitionKind::Fade)),
            (KeyCode::NumpadEnter, Action::Take(TransitionKind::Fade)),
            (KeyCode::KeyP, Action::Cg(CgLayer::Presenter)),
            (KeyCode::KeyS, Action::Cg(CgLayer::SpProgram)),
            (KeyCode::KeyM, Action::ChooseModeratori),
        ] {
            assert_eq!(key(code, false), Some(Key::Action(wanted)));
        }
        assert_eq!(key(KeyCode::Escape, false), Some(Key::Cancel));
        assert_eq!(key(KeyCode::KeyX, false), None);
    }
}
