//! What Chromium tells us and asks us.
//!
//! The pictures come as pointers and descriptors, so `unsafe` is allowed here.

use std::os::fd::BorrowedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use cef::rc::Rc;
use cef::*;
use tracing::debug;
use vs_gpu::{Described, Foreign};

use super::{Shared, held};
use crate::view::View;
use crate::{Shot, Tab};

wrap_app! {
    pub(super) struct Switches {
        switches: Vec<String>,
    }

    impl App {
        fn on_before_command_line_processing(
            &self,
            _process: Option<&CefStringUtf16>,
            line: Option<&mut CommandLine>,
        ) {
            let Some(line) = line else { return };
            for switch in &self.switches {
                match switch.split_once('=') {
                    Some((name, value)) => {
                        line.append_switch_with_value(Some(&name.into()), Some(&value.into()));
                    }
                    None => line.append_switch(Some(&switch.as_str().into())),
                }
            }
        }
    }
}

wrap_task! {
    pub(super) struct Step {
        shared: Arc<Shared>,
    }

    impl Task {
        fn execute(&self) {
            self.shared.step();
        }
    }
}

pub(super) fn client(shared: &Arc<Shared>, tab: Tab, zoom: u32) -> Client {
    let shared = || Arc::clone(shared);
    let view = View::new(shared().size, zoom);
    let loads = Arc::new(AtomicBool::new(true));
    TabClient::new(
        Drawn::new(shared(), tab, view),
        Loading::new(shared(), tab, Arc::clone(&loads)),
        Requests::new(shared(), tab, loads),
        Life::new(shared(), tab),
        Downloads::new(),
        Console::new(tab),
    )
}

wrap_client! {
    struct TabClient {
        drawn: RenderHandler,
        loading: LoadHandler,
        requests: RequestHandler,
        life: LifeSpanHandler,
        downloads: DownloadHandler,
        console: DisplayHandler,
    }

    impl Client {
        fn render_handler(&self) -> Option<RenderHandler> {
            Some(self.drawn.clone())
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(self.loading.clone())
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(self.requests.clone())
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(self.life.clone())
        }

        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(self.downloads.clone())
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(self.console.clone())
        }
    }
}

wrap_render_handler! {
    struct Drawn {
        shared: Arc<Shared>,
        tab: Tab,
        view: View,
    }

    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut Browser>, rect: Option<&mut Rect>) {
            if let Some(rect) = rect {
                (rect.width, rect.height) = (self.view.width, self.view.height);
            }
        }

        fn screen_info(&self, _browser: Option<&mut Browser>, info: Option<&mut ScreenInfo>) -> i32 {
            let Some(info) = info else { return 0 };
            info.device_scale_factor = self.view.scale;
            1
        }

        fn on_paint(
            &self,
            _browser: Option<&mut Browser>,
            kind: PaintElementType,
            _changed: Option<&[Rect]>,
            pixels: *const u8,
            width: i32,
            height: i32,
        ) {
            let (Some(size), PaintElementType::VIEW) = (size(width, height), kind) else {
                return;
            };
            if pixels.is_null() {
                return;
            }
            let bytes = size.width as usize * size.height as usize * 4;
            // SAFETY: Chromium says that so many pixels of four bytes are here until this function ends.
            let bgra = unsafe { std::slice::from_raw_parts(pixels, bytes) };
            self.shared.show(self.tab, &Shot::Memory { size, bgra });
        }

        fn on_accelerated_paint(
            &self,
            _browser: Option<&mut Browser>,
            kind: PaintElementType,
            _changed: Option<&[Rect]>,
            info: Option<&AcceleratedPaintInfo>,
        ) {
            let (Some(info), PaintElementType::VIEW) = (info, kind) else {
                return;
            };
            let Some(picture) = described(info) else {
                return self.shared.failed(self.tab, "its pictures are of an unknown kind");
            };
            // SAFETY: Chromium has finished the picture. It uses the memory again when this function has
            // ended, and the value does not live longer.
            let foreign = unsafe { Foreign::new(picture) };
            self.shared.show(self.tab, &Shot::Card(foreign));
        }
    }
}

fn size(width: i32, height: i32) -> Option<vs_gpu::Size> {
    let (width, height) = (width.try_into().ok()?, height.try_into().ok()?);
    Some(vs_gpu::Size { width, height })
}

fn described(info: &AcceleratedPaintInfo) -> Option<Described<'_>> {
    let (plane, seen) = (&info.planes[0], &info.extra.visible_rect);
    if info.plane_count != 1 || plane.fd < 0 {
        return None;
    }
    Some(Described {
        // SAFETY: it is open until the function ends that Chromium called with it.
        memory: unsafe { BorrowedFd::borrow_raw(plane.fd) },
        modifier: info.modifier,
        offset: plane.offset,
        stride: plane.stride,
        whole: size(info.extra.coded_size.width, info.extra.coded_size.height)?,
        at: (seen.x.try_into().ok()?, seen.y.try_into().ok()?),
        size: size(seen.width, seen.height)?,
        blue_first: match info.format {
            ColorType::BGRA_8888 => true,
            ColorType::RGBA_8888 => false,
            _ => return None,
        },
    })
}

wrap_load_handler! {
    struct Loading {
        shared: Arc<Shared>,
        tab: Tab,
        loads: Arc<AtomicBool>,
    }

    impl LoadHandler {
        fn on_load_start(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _kind: TransitionType,
        ) {
            if frame.is_none_or(|frame| frame.is_main() == 0) {
                return;
            }
            self.loads.store(true, Ordering::Relaxed);
            let host = browser.and_then(|browser| browser.host());
            let page = host.and_then(|host| host.visible_navigation_entry());
            let status = page.map_or(0, |page| page.http_status_code());
            held(&self.shared.pages).answered(self.tab, status, Instant::now());
        }

        fn on_load_end(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            status: i32,
        ) {
            if frame.is_some_and(|frame| frame.is_main() == 1) {
                self.loads.store(false, Ordering::Relaxed);
                let mut pages = held(&self.shared.pages);
                pages.answered(self.tab, status, Instant::now());
                pages.loaded(self.tab, Instant::now());
            }
        }

        fn on_load_error(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            code: Errorcode,
            text: Option<&CefString>,
            _address: Option<&CefString>,
        ) {
            // Aborted is a page that goes to another one before it is loaded.
            if code == Errorcode::ABORTED || frame.is_none_or(|frame| frame.is_main() == 0) {
                return;
            }
            let why = text.map(ToString::to_string).unwrap_or_default();
            self.shared.failed(self.tab, &format!("it cannot be loaded, {why}"));
        }
    }
}

wrap_request_handler! {
    struct Requests {
        shared: Arc<Shared>,
        tab: Tab,
        // Whether the page is still loaded. What it asks for later is up to the page.
        loads: Arc<AtomicBool>,
    }

    impl RequestHandler {
        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            is_navigation: i32,
            _is_download: i32,
            _from: Option<&CefString>,
            _no_default: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            let loads = is_navigation == 1 || self.loads.load(Ordering::Relaxed);
            loads.then(FromTheServer::new)
        }

        fn on_render_process_unresponsive(
            &self,
            _browser: Option<&mut Browser>,
            callback: Option<&mut UnresponsiveProcessCallback>,
        ) -> i32 {
            if let Some(callback) = callback {
                callback.terminate();
            }
            self.shared.failed(self.tab, "it hangs");
            1
        }

        fn on_render_process_terminated(
            &self,
            _browser: Option<&mut Browser>,
            _status: TerminationStatus,
            code: i32,
            text: Option<&CefString>,
        ) {
            let text = text.map(ToString::to_string).unwrap_or_default();
            self.shared.failed(self.tab, &format!("its process ended with {code} {text}"));
        }
    }
}

wrap_resource_request_handler! {
    // A page is loaded to be shown as it is now, and not as it was when its server was asked the last time.
    struct FromTheServer {}

    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            if let Some(request) = request {
                // As when somebody presses Ctrl+F5. The flag for the same makes the request invalid.
                let (name, value) = ("Cache-Control", "no-cache");
                request.set_header_by_name(Some(&name.into()), Some(&value.into()), 1);
            }
            ReturnValue::CONTINUE
        }
    }
}

wrap_life_span_handler! {
    struct Life {
        shared: Arc<Shared>,
        tab: Tab,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                held(&self.shared.browsers).insert(self.tab, browser.clone());
            }
        }

        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup: i32,
            _address: Option<&CefString>,
            _name: Option<&CefString>,
            _where: WindowOpenDisposition,
            _gesture: i32,
            _features: Option<&PopupFeatures>,
            _window: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra: Option<&mut Option<DictionaryValue>>,
            _no_javascript: Option<&mut i32>,
        ) -> i32 {
            // Nobody would see it.
            1
        }
    }
}

wrap_download_handler! {
    struct Downloads {}

    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _address: Option<&CefString>,
            _method: Option<&CefString>,
        ) -> i32 {
            0
        }
    }
}

wrap_display_handler! {
    struct Console {
        tab: Tab,
    }

    impl DisplayHandler {
        fn on_console_message(
            &self,
            _browser: Option<&mut Browser>,
            _level: LogSeverity,
            text: Option<&CefString>,
            _source: Option<&CefString>,
            line: i32,
        ) -> i32 {
            let text = text.map(ToString::to_string).unwrap_or_default();
            debug!("tab {} says in line {line}: {text}", self.tab.0);
            1
        }
    }
}
