//! The settings window: winit + egui + the D3D11 painter, on its own `ui` thread (05 §1.5-1.7).
//! The thread is started at the first open and builds the one winit event loop a process may
//! have (`with_any_thread`); each open runs it with `run_app_on_demand` until the window closes,
//! then the thread parks on its channel again. So the window costs nothing while closed (no
//! window, no timer, a parked thread) and, open, draws 0 frames when nothing changes: frames
//! come from input, from egui's `repaint_delay` (animations, toasts, the live health page at
//! 2 Hz), from a worker's `wake()`, and from nothing else. Moves draw nothing (Windows drags
//! the picture), a covered or minimized window draws nothing. Dark title bar, early dark paint
//! before the GPU is up, the first frame before the window shows (no white flash), the pixel
//! size kept across monitors (`keep_rect_on_dpi_change`). `--settings-only` runs the same loop
//! on the main thread with no hook, tray or hotkey (visual checks).

pub mod gfx;
pub mod pages;
pub mod settings;
pub mod theme;
pub mod toasts;

use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

use crate::core::Shared;
use crate::log;
use crate::sys::window as win32;
use settings::{Page, View};

/// Wakes the event loop; what to do is on the channel.
#[derive(Debug, Clone, Copy)]
pub enum UiEv {
    Wake,
}

enum Req {
    /// Open the window (or bring it forward), on a page.
    Open(Option<Page>),
    /// Close the window and end the thread.
    Quit,
}

struct Handle {
    tx: Mutex<Sender<Req>>,
    proxy: Mutex<Option<EventLoopProxy<UiEv>>>,
}

static HANDLE: OnceLock<Handle> = OnceLock::new();

fn handle(shared: &Arc<Shared>) -> &'static Handle {
    HANDLE.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Req>();
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("ui".into())
            .spawn(move || thread_main(shared, rx))
            .expect("ui thread");
        Handle { tx: Mutex::new(tx), proxy: Mutex::new(None) }
    })
}

/// Open the settings window (from the tray thread, a hotkey, a second instance).
pub fn open(shared: &Arc<Shared>, page: Option<Page>) {
    let h = handle(shared);
    if let Ok(tx) = h.tx.lock() {
        let _ = tx.send(Req::Open(page));
    }
    wake();
}

/// Close the window and let the thread go (quit).
pub fn quit() {
    if let Some(h) = HANDLE.get() {
        if let Ok(tx) = h.tx.lock() {
            let _ = tx.send(Req::Quit);
        }
        wake();
    }
}

/// A worker finished something the window shows: one frame, please.
pub fn wake() {
    if let Some(h) = HANDLE.get()
        && let Ok(p) = h.proxy.lock()
        && let Some(p) = p.as_ref()
    {
        let _ = p.send_event(UiEv::Wake);
    }
}

/// A fresh egui context, for one window (or one Direct3D device). egui hands its font texture
/// (letters and every plain shape are drawn from it) to the painter once, then only what changes:
/// a context kept for a second window leaves that window's new device without it, and empty.
fn new_ctx() -> egui::Context {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    theme::apply_style(&ctx);
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx
}

fn thread_main(shared: Arc<Shared>, rx: Receiver<Req>) {
    use winit::platform::run_on_demand::EventLoopExtRunOnDemand;
    use winit::platform::windows::EventLoopBuilderExtWindows;
    let mut el = match EventLoop::<UiEv>::with_user_event().with_any_thread(true).build() {
        Ok(e) => e,
        Err(e) => {
            log!("settings window: event loop: {e}");
            return;
        }
    };
    if let Some(h) = HANDLE.get()
        && let Ok(mut p) = h.proxy.lock()
    {
        *p = Some(el.create_proxy());
    }
    let mut rx = Some(rx);
    loop {
        let r = rx.as_ref().and_then(|rx| rx.recv().ok());
        let page = match r {
            Some(Req::Open(p)) => p,
            Some(Req::Quit) | None => return,
        };
        let mut app = App { shared: shared.clone(), ctx: new_ctx(), win: None, next_repaint: None, open_page: page, rx: rx.take(), quit: false, standalone: false, pending_close: false };
        if let Err(e) = el.run_app_on_demand(&mut app) {
            log!("settings window: {e}");
            return;
        }
        rx = app.rx.take();
        if app.quit {
            return;
        }
    }
}

/// `--settings-only`: the window alone on this thread; returns when it closes.
pub fn run_standalone(shared: Arc<Shared>, page: Option<Page>) -> i32 {
    let el = match EventLoop::<UiEv>::with_user_event().build() {
        Ok(e) => e,
        Err(e) => {
            log!("settings window: event loop: {e}");
            return 1;
        }
    };
    let (tx, rx) = std::sync::mpsc::channel::<Req>();
    let _ = HANDLE.set(Handle { tx: Mutex::new(tx), proxy: Mutex::new(Some(el.create_proxy())) });
    let mut app = App { shared, ctx: new_ctx(), win: None, next_repaint: None, open_page: page, rx: Some(rx), quit: false, standalone: true, pending_close: false };
    match el.run_app(&mut app) {
        Ok(()) => 0,
        Err(e) => {
            log!("settings window: {e}");
            1
        }
    }
}

struct Win {
    window: Arc<Window>,
    gfx: gfx::Gfx,
    state: egui_winit::State,
    view: View,
    /// Covered: nothing to paint.
    occluded: bool,
    /// The first frame was drawn: the window may show.
    shown: bool,
}

struct App {
    shared: Arc<Shared>,
    ctx: egui::Context,
    win: Option<Win>,
    next_repaint: Option<Instant>,
    open_page: Option<Page>,
    rx: Option<Receiver<Req>>,
    quit: bool,
    standalone: bool,
    /// A close asked from inside a frame, done at the next loop turn.
    pending_close: bool,
}

const MIN_SIZE: (f64, f64) = (720.0, 460.0);

impl App {
    fn open(&mut self, el: &ActiveEventLoop, page: Option<Page>) {
        if let Some(w) = &mut self.win {
            if let Some(p) = page {
                w.view.page = p;
                w.view.search.clear();
            }
            w.window.set_minimized(false);
            w.window.focus_window();
            w.window.request_redraw();
            return;
        }
        let size = self.shared.settings.lock().ok().and_then(|s| s.settings_size).map(|[w, h]| (w.max(MIN_SIZE.0 as f32) as f64, h.max(MIN_SIZE.1 as f32) as f64)).unwrap_or((1000.0, 680.0));
        let px = crate::icon::render_rgba(64, crate::icon::Look::On);
        let attrs = Window::default_attributes()
            .with_title("WinAutocorrect")
            .with_inner_size(winit::dpi::LogicalSize::new(size.0, size.1))
            .with_min_inner_size(winit::dpi::LogicalSize::new(MIN_SIZE.0, MIN_SIZE.1))
            .with_window_icon(winit::window::Icon::from_rgba(px, 64, 64).ok())
            .with_visible(false);
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                log!("settings window: {e}");
                return;
            }
        };
        let hwnd = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => windows::Win32::Foundation::HWND(h.hwnd.get() as _),
            _ => return,
        };
        win32::dark_title_bar(hwnd);
        win32::early_paint(hwnd);
        win32::keep_rect_on_dpi_change(hwnd);
        win32::watch_moves(hwnd);
        let sz = window.inner_size();
        let gfx = match gfx::Gfx::new(hwnd, sz.width, sz.height) {
            Ok(g) => g,
            Err(e) => {
                log!("settings window: Direct3D: {e}");
                return;
            }
        };
        let state = egui_winit::State::new(self.ctx.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(8192));
        let view = View::new(self.shared.clone(), page);
        self.win = Some(Win { window: window.clone(), gfx, state, view, occluded: false, shown: false });
        // the first frame before the window shows: no white flash
        self.frame();
        if let Some(w) = &mut self.win {
            w.window.set_visible(true);
            w.shown = true;
            w.window.focus_window();
        }
        log!("settings window opened");
    }

    /// The GPU device is gone (driver update or reset, sleep): everything it held is too. A new
    /// device and a new context under the same window; the view (page, edits) stays.
    fn new_device(&mut self) {
        let Some(w) = &mut self.win else { return };
        let Ok(RawWindowHandle::Win32(h)) = w.window.window_handle().map(|h| h.as_raw()) else { return };
        let hwnd = windows::Win32::Foundation::HWND(h.hwnd.get() as _);
        let sz = w.window.inner_size();
        // (a window has one swap chain at a time: the old one goes first)
        w.gfx.release_swap();
        match gfx::Gfx::new(hwnd, sz.width, sz.height) {
            Ok(g) => {
                log!("settings window: the graphics device was lost, made a new one");
                self.ctx = new_ctx();
                w.gfx = g;
                w.state = egui_winit::State::new(self.ctx.clone(), egui::ViewportId::ROOT, &w.window, Some(w.window.scale_factor() as f32), None, Some(8192));
                w.window.request_redraw();
            }
            Err(e) => {
                // (the driver may still be coming back: again in a second)
                log!("settings window: Direct3D: {e}");
                self.next_repaint = Some(Instant::now() + Duration::from_secs(1));
            }
        }
    }

    /// winit destroys a dropped window through a message it posts to this thread: the loop must
    /// turn once more to handle it (`about_to_wait` exits), or the window stays on screen with
    /// no one answering it (Windows: "not responding", then an AppHang kill). It is hidden first,
    /// so it is gone from the screen at once whatever happens next.
    fn close(&mut self, el: &ActiveEventLoop) {
        if let Some(w) = self.win.take() {
            w.window.set_visible(false);
            let size = w.window.inner_size().to_logical::<f32>(w.window.scale_factor());
            settings::remember_size(&self.shared, egui::vec2(size.width, size.height));
            if w.view.pages.words.dirty() {
                // (an edit younger than the save delay: saved now, not lost)
                let mut words = w.view.pages.words;
                words.save_now(&self.shared);
            }
            log!("settings window closed");
        }
        self.next_repaint = None;
        if self.standalone {
            el.exit();
        } else {
            // (about_to_wait sees no window and exits, after the destroy message)
            el.set_control_flow(ControlFlow::Poll);
        }
    }

    /// Drain the requests that arrived while the loop runs.
    fn drain(&mut self, el: &ActiveEventLoop) {
        let mut reqs = vec![];
        if let Some(rx) = &self.rx {
            while let Ok(r) = rx.try_recv() {
                reqs.push(r);
            }
        }
        for r in reqs {
            match r {
                Req::Open(p) => self.open(el, p),
                Req::Quit => {
                    self.quit = true;
                    self.close(el);
                }
            }
        }
    }

    fn frame(&mut self) {
        let Some(w) = &mut self.win else { return };
        if w.occluded || w.window.is_minimized() == Some(true) {
            return;
        }
        let raw = w.state.take_egui_input(&w.window);
        let view = &mut w.view;
        let mut close = false;
        let out = self.ctx.run_ui(raw, |ui| {
            close = settings::ui(view, ui);
        });
        w.state.handle_platform_output(&w.window, out.platform_output);
        let ppp = out.pixels_per_point;
        let mut td = out.textures_delta;
        w.gfx.update_textures(&td);
        let prims = self.ctx.tessellate(out.shapes, ppp);
        let drawn = w.gfx.paint(&prims, ppp, [0.086, 0.086, 0.086, 1.0], !win32::MOVING.load(std::sync::atomic::Ordering::Relaxed));
        w.gfx.free_textures(&td);
        // (applied: egui panics in a debug build on a delta dropped full)
        td.clear();
        if !drawn {
            self.new_device();
            return;
        }
        // repaint scheduling from egui: now, later, or never
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        self.next_repaint = if delay.is_zero() && win32::MOVING.load(std::sync::atomic::Ordering::Relaxed) {
            // (during a move: no back-to-back paints; the move's end paints the latest)
            Some(Instant::now() + Duration::from_millis(16))
        } else if delay.is_zero() {
            w.window.request_redraw();
            None
        } else if delay < Duration::from_secs(3600) {
            Some(Instant::now() + delay)
        } else {
            None
        };
        if close {
            // (closed by Esc or the × row: the window goes at the next loop turn)
            w.window.request_redraw();
            self.pending_close = true;
        }
    }
}

impl App {
    // a close asked from inside a frame is done outside the frame, with the event loop at hand
    fn take_pending_close(&mut self) -> bool {
        std::mem::take(&mut self.pending_close)
    }
}

impl ApplicationHandler<UiEv> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_none() {
            let page = self.open_page.take();
            self.open(el, page);
            if self.win.is_none() {
                // (no window could be made: nothing to run)
                el.exit();
            }
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, _e: UiEv) {
        self.drain(el);
        if let Some(w) = &self.win {
            w.window.request_redraw();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if self.take_pending_close() {
            self.close(el);
            return;
        }
        let Some(w) = &mut self.win else { return };
        match &event {
            WindowEvent::CloseRequested => {
                self.close(el);
                return;
            }
            WindowEvent::Focused(true) => w.view.focus_gained = true,
            WindowEvent::Occluded(o) => w.occluded = *o,
            WindowEvent::Resized(s) => {
                w.gfx.resize(s.width, s.height);
                if w.shown {
                    self.frame();
                    if self.take_pending_close() {
                        self.close(el);
                    }
                    return;
                }
            }
            WindowEvent::ScaleFactorChanged { inner_size_writer, .. } => {
                // another monitor, another scale: the window keeps its pixel size (winit would
                // scale it, and while it straddles two monitors that ping-pongs)
                let _ = inner_size_writer.clone().request_inner_size(w.window.inner_size());
            }
            WindowEvent::RedrawRequested => {
                self.frame();
                if self.take_pending_close() {
                    self.close(el);
                }
                return;
            }
            _ => {}
        }
        let Some(w) = &mut self.win else { return };
        let r = w.state.on_window_event(&w.window, &event);
        // a move changes nothing inside: no paint (Windows moves the picture itself)
        if r.repaint && !matches!(event, WindowEvent::Moved(_)) {
            w.window.request_redraw();
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.take_pending_close() {
            self.close(el);
            return;
        }
        let Some(w) = self.win.as_ref() else {
            if !self.standalone {
                el.exit();
            }
            return;
        };
        // (nothing polls: workers wake the window, timers are in next_repaint)
        match self.next_repaint {
            Some(t) if t <= Instant::now() => {
                self.next_repaint = None;
                w.window.request_redraw();
                el.set_control_flow(ControlFlow::Wait);
            }
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The textures one frame hands to the painter as whole images.
    fn whole_textures(ctx: &egui::Context) -> usize {
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            ui.label("Settings");
        });
        let n = out.textures_delta.set.values().flat_map(|ds| ds.iter()).filter(|d| d.pos.is_none()).count();
        // (egui panics on a delta nobody applied)
        out.textures_delta.clear();
        n
    }

    #[test]
    fn every_window_gets_the_font_texture() {
        // (a context hands it over once: a second window on the same one opened empty, 0.1-0.3.3)
        let ctx = new_ctx();
        assert!(whole_textures(&ctx) >= 1, "the first window");
        assert_eq!(whole_textures(&ctx), 0, "the same context again: nothing to draw with");
        assert!(whole_textures(&new_ctx()) >= 1, "a new window, a new context");
    }
}
