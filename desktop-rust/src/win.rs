//! The window: hands input to egui and draws only when something changed.
use crate::base::*;
use crate::raster::Raster;
use crate::ui::App;
use egui_winit::State;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Fullscreen, Window, WindowId};

struct Shown { w: Rc<Window>, _c: softbuffer::Context<Rc<Window>>, s: softbuffer::Surface<Rc<Window>, Rc<Window>>, state: State }
struct Main { ctx: egui::Context, app: App, r: Raster, win: Option<Shown>, due: Option<Instant>, last: Instant, normal: (f64, f64), hidden: bool, fulls: bool }

pub fn run() -> Result<(), String> {
    let el = EventLoop::<Duration>::with_user_event().build().map_err(|e| e.to_string())?;
    let ctx = egui::Context::default();
    let proxy = el.create_proxy();
    ctx.set_request_repaint_callback(move |i| { let _ = proxy.send_event(i.delay); });
    let _ = CTX.set(ctx.clone());
    crate::ui::style(&ctx);
    let mut m = Main { app: App::new(), ctx, r: Raster::default(), win: None, due: None, last: Instant::now() - Duration::from_secs(1), normal: (1360.0, 820.0), hidden: false, fulls: false };
    el.run_app(&mut m).map_err(|e| e.to_string())
}

impl Main {
    fn ask(&mut self, after: Duration) { if let Some(t) = Instant::now().checked_add(after) { if self.due.is_none_or(|d| t < d) { self.due = Some(t) } } }

    fn draw(&mut self) {
        let Some(s) = &mut self.win else { return };
        let size = s.w.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        self.due = None; self.last = Instant::now();
        crate::tex::BUDGET.store((w.get() as usize * h.get() as usize * 4 * 5 / 2).clamp(12 << 20, 64 << 20), SeqCst);
        let input = s.state.take_egui_input(&s.w);
        let app = &mut self.app;
        let out = self.ctx.run(input, |ctx| app.frame(ctx));
        s.state.handle_platform_output(&s.w, out.platform_output);
        self.r.textures(&out.textures_delta);
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        if s.s.resize(w, h).is_ok() && let Ok(mut b) = s.s.buffer_mut() {
            self.r.paint(&prims, out.pixels_per_point, &mut b, w.get() as usize, h.get() as usize, crate::ui::BG_ARGB);
            let _ = b.present();
        }
        crate::tex::next_frame();
        if self.fulls != self.app.full {
            self.fulls = self.app.full;
            s.w.set_fullscreen(self.fulls.then_some(Fullscreen::Borderless(None)));
        }
    }
    fn save(&self) {
        let Some(s) = &self.win else { return };
        prefs("window").edit(|m| { m.insert("max".into(), s.w.is_maximized().into()); m.insert("w".into(), (self.normal.0 as i64).into()); m.insert("h".into(), (self.normal.1 as i64).into()); });
    }
}

impl ApplicationHandler<Duration> for Main {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_some() { return }
        let p = prefs("window");
        let screen = el.primary_monitor().or_else(|| el.available_monitors().next()).map(|m| m.size().to_logical::<f64>(m.scale_factor())).unwrap_or(LogicalSize::new(1360.0, 860.0));
        self.normal = ((p.int("w", 1360) as f64).clamp(700.0, screen.width.max(700.0)), (p.int("h", 820) as f64).clamp(480.0, (screen.height - 40.0).max(480.0)));
        #[allow(unused_mut)]
        let mut a = Window::default_attributes().with_title("NestGallery").with_inner_size(LogicalSize::new(self.normal.0, self.normal.1)).with_min_inner_size(LogicalSize::new(700.0, 480.0)).with_maximized(p.bool("max", false)).with_visible(false);
        #[cfg(windows)] {
            use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
            let i = winit::window::Icon::from_resource(1, Some(winit::dpi::PhysicalSize::new(32, 32))).ok();
            a = a.with_window_icon(i.clone()).with_taskbar_icon(i);
        }
        let w = Rc::new(el.create_window(a).expect("window"));
        let c = softbuffer::Context::new(w.clone()).expect("display");
        let s = softbuffer::Surface::new(&c, w.clone()).expect("surface");
        let state = State::new(self.ctx.clone(), egui::ViewportId::ROOT, &w, Some(w.scale_factor() as f32), Some(winit::window::Theme::Dark), Some(8192));
        self.win = Some(Shown { w, _c: c, s, state });
        self.draw();                                                          // drawn before it is shown: no white flash
        if let Some(s) = &self.win { s.w.set_visible(true); s.w.request_redraw(); }
    }
    fn user_event(&mut self, _: &ActiveEventLoop, after: Duration) { self.ask(after) }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, e: WindowEvent) {
        let Some(s) = &mut self.win else { return };
        if let WindowEvent::RedrawRequested = e { return self.draw() }
        let r = s.state.on_window_event(&s.w, &e);
        match e {
            WindowEvent::CloseRequested => { self.save(); self.app.closing(); return el.exit() }
            WindowEvent::Resized(z) => {
                let (min, max) = (s.w.is_minimized().unwrap_or(false) || z.width == 0, s.w.is_maximized());
                if min && !self.hidden { crate::tex::clear() }
                self.hidden = min;
                if !min && !max && !self.fulls { let l = z.to_logical::<f64>(s.w.scale_factor()); self.normal = (l.width, l.height) }
                self.ask(Duration::ZERO);
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Back, .. } => { self.app.back_wanted = true; self.ask(Duration::ZERO) }
            _ => {}
        }
        if r.repaint { self.ask(Duration::ZERO) }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.app.quit { self.save(); self.app.closing(); return el.exit() }
        let Some(d) = self.due.filter(|_| !self.hidden) else { return el.set_control_flow(ControlFlow::Wait) };
        let d = d.max(self.last + Duration::from_millis(8));                   // at most ~120 pictures a second
        if d <= Instant::now() { if let Some(s) = &self.win { s.w.request_redraw() } self.due = None; el.set_control_flow(ControlFlow::Wait) } else { el.set_control_flow(ControlFlow::WaitUntil(d)) }
    }
}

/// First start of a version: the parts packed into the .exe are unpacked behind a small window with a progress bar.
pub fn unpack() -> std::io::Result<()> {
    use std::sync::{Arc, Mutex};
    let state: Arc<Mutex<(f32, Option<std::io::Result<()>>)>> = Default::default();
    let s = state.clone();
    let t = std::thread::spawn(move || { let p = s.clone(); let r = crate::payload::unpack(&move |v| lock(&p).0 = v); lock(&s).1 = Some(r); });
    // usually there is nothing to do and this takes a few milliseconds
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_millis(400) && !t.is_finished() { std::thread::sleep(Duration::from_millis(5)) }
    #[cfg(windows)] if !t.is_finished() { progress_window(&state) }
    let _ = t.join();
    lock(&state).1.take().unwrap_or(Err(std::io::Error::other("stopped")))
}
/// A plain Win32 window: winit allows only one event loop per program.
#[cfg(windows)]
fn progress_window(state: &std::sync::Mutex<(f32, Option<std::io::Result<()>>)>) {
    use windows::{core::*, Win32::{Foundation::*, UI::{Controls::*, WindowsAndMessaging::*}, System::LibraryLoader::GetModuleHandleW}};
    unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT { unsafe { if m == WM_CLOSE { return LRESULT(0) } DefWindowProcW(h, m, w, l) } }
    unsafe {
        let i: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        InitCommonControls();
        let c = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: i, lpszClassName: w!("NestGalleryUnpack"), hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(16 as _), ..Default::default() };
        RegisterClassW(&c);
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let Ok(win) = CreateWindowExW(Default::default(), c.lpszClassName, w!("NestGallery"), WS_CAPTION | WS_VISIBLE, (sw - 460) / 2, (sh - 150) / 2, 460, 150, None, None, Some(i), None) else { return };
        let _ = CreateWindowExW(Default::default(), w!("STATIC"), w!("Preparing NestGallery. This is only needed once."), WS_CHILD | WS_VISIBLE, 20, 20, 410, 24, Some(win), None, Some(i), None);
        let bar = CreateWindowExW(Default::default(), w!("msctls_progress32"), None, WS_CHILD | WS_VISIBLE, 20, 56, 405, 20, Some(win), None, Some(i), None).unwrap_or_default();
        loop {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { let _ = TranslateMessage(&m); DispatchMessageW(&m); }
            let s = lock(state);
            if s.1.is_some() { break }
            SendMessageW(bar, PBM_SETPOS, Some(WPARAM((s.0 * 100.0) as usize)), None);
            drop(s);
            std::thread::sleep(Duration::from_millis(30));
        }
        let _ = DestroyWindow(win);
    }
}
