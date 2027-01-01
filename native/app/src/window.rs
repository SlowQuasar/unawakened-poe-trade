//! The price window and the settings window: connects winit, egui and the CPU renderer.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use egui::{Color32, ViewportId};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::*;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Icon, Theme, Window, WindowAttributes, WindowId, WindowLevel};

use crate::raster::{Canvas, Raster};
use crate::settings::t;
use crate::settings_ui::{self, Outcome};
use crate::{font, platform, settings, ui, worker};

/// A mouse can report 1000 moves per second; drawing each would only cost the game CPU time.
const FRAME: Duration = Duration::from_millis(16);

enum Message {
    /// egui asks for this window to be drawn again at this time.
    Repaint(WindowId, Instant),
    OpenSettings {
        /// Whether closing them goes back to the game.
        from_game: bool,
        searches: bool,
    },
    RedrawSettings,
    RedrawOverlay,
}

static MESSAGES: OnceLock<EventLoopProxy<Message>> = OnceLock::new();

static SETTINGS_OPEN: AtomicBool = AtomicBool::new(false);

pub fn settings_open() -> bool {
    SETTINGS_OPEN.load(Ordering::Acquire)
}

/// The overlay shows something else now. Works from every thread.
pub fn redraw_overlay() {
    if let Some(messages) = MESSAGES.get() {
        let _ = messages.send_event(Message::RedrawOverlay);
    }
}

/// Opens the settings window, or brings it to the front. Works from every thread.
pub fn open_settings(from_game: bool, searches: bool) {
    if let Some(messages) = MESSAGES.get() {
        let _ = messages.send_event(Message::OpenSettings { from_game, searches });
    }
}

/// Shows a change that did not come from the user. Works from every thread.
pub fn redraw_settings() {
    if let Some(messages) = MESSAGES.get() {
        let _ = messages.send_event(Message::RedrawSettings);
    }
}

/// A window and everything needed to draw into it.
struct Surface {
    window: Window,
    hwnd: HWND,
    egui: egui::Context,
    input: egui_winit::State,
    raster: Raster,
    pixels: Vec<u32>,
    /// What `pixels` shows.
    drawn: u64,
    drawn_at: Option<Instant>,
}

struct Prices {
    surface: Surface,
    ui: ui::Overlay,
    jobs: Sender<worker::Job>,
}

struct Settings {
    surface: Surface,
    ui: settings_ui::Screen,
    from_game: bool,
}

struct App {
    prices: Option<Prices>,
    /// Exists only while it is open, so it costs nothing the rest of the time.
    settings: Option<Settings>,
}

pub fn run() {
    let event_loop = EventLoop::with_user_event().build().expect("cannot start the event loop");
    let _ = MESSAGES.set(event_loop.create_proxy());
    let mut app = App { prices: None, settings: None };
    event_loop.run_app(&mut app).expect("the event loop failed");
}

fn create_prices(event_loop: &ActiveEventLoop) -> Prices {
    let attributes = Window::default_attributes()
        .with_title("Unawakened PoE Trade (native)")
        .with_decorations(false)
        .with_window_level(WindowLevel::AlwaysOnTop)
        .with_skip_taskbar(true)
        .with_active(false)
        .with_visible(false)
        .with_inner_size(PhysicalSize::new(platform::OVERLAY_WIDTH as u32, 800));
    let surface = Surface::new(event_loop, attributes).expect("cannot create the overlay window");
    platform::set_overlay_window(surface.hwnd.0 as isize);

    let view = worker::Shared::default();
    let (jobs, queue) = mpsc::channel();
    worker::spawn(queue, view.clone(), surface.egui.clone());
    let (events, received) = mpsc::channel();
    let forward = jobs.clone();
    std::thread::spawn(move || {
        for event in received {
            let _ = forward.send(worker::Job::Platform(event));
        }
    });
    platform::spawn(events);
    Prices { surface, ui: ui::Overlay::new(view, jobs.clone()), jobs }
}

/// In the middle of the screen the price window is on, which is the one with the game.
fn create_settings(event_loop: &ActiveEventLoop, prices: &Window, from_game: bool, searches: bool) -> Result<Settings, winit::error::OsError> {
    let monitor = prices.current_monitor().or_else(|| event_loop.primary_monitor());
    let zoom = settings::current().zoom as f32 / 100.0;
    let scale = monitor.as_ref().map_or(1.0, |monitor| monitor.scale_factor() as f32) * zoom;
    // The program's own icon, which build.rs embeds as resource 1.
    let icon = |side: f64| {
        let side = (side * monitor.as_ref().map_or(1.0, |monitor| monitor.scale_factor())).round() as u32;
        Icon::from_resource(1, Some(PhysicalSize::new(side, side))).ok()
    };
    let (title_icon, taskbar_icon) = (icon(16.0), icon(32.0));
    let mut size = settings_ui::SIZE.map(|side| (side * scale) as u32);
    let mut attributes = Window::default_attributes()
        .with_title(t("설정 - Unawakened PoE Trade", "Settings - Unawakened PoE Trade"))
        .with_window_icon(title_icon)
        .with_taskbar_icon(taskbar_icon)
        .with_theme(Some(Theme::Dark));
    if let Some(monitor) = monitor {
        let (screen, corner) = (monitor.size(), monitor.position());
        // Leaves room for the title and the taskbar.
        size = [size[0].min(screen.width * 9 / 10), size[1].min(screen.height * 8 / 10)];
        let at = |start: i32, screen: u32, size: u32| start + (screen.saturating_sub(size) / 2) as i32;
        attributes = attributes.with_position(PhysicalPosition::new(
            at(corner.x, screen.width, size[0]),
            at(corner.y, screen.height, size[1]),
        ));
    }
    let surface = Surface::new(event_loop, attributes.with_inner_size(PhysicalSize::new(size[0], size[1])))?;
    ui::style::install_style(&surface.egui);
    // Kept while the window is open, so the size buttons stay under the pointer.
    surface.egui.set_zoom_factor(zoom);
    surface.window.focus_window();
    Ok(Settings { surface, ui: settings_ui::Screen::new(searches), from_game })
}

impl App {
    fn surfaces(&self) -> impl Iterator<Item = &Surface> {
        self.prices.iter().map(|prices| &prices.surface).chain(self.settings.iter().map(|settings| &settings.surface))
    }

    fn close_settings(&mut self, outcome: Outcome) {
        let Some(Settings { surface, ui, from_game }) = self.settings.take() else { return };
        SETTINGS_OPEN.store(false, Ordering::Release);
        if outcome == Outcome::Save {
            ui.save();
            if let Some(prices) = &self.prices {
                let _ = prices.jobs.send(worker::Job::Reload);
            }
        }
        // Before the window is gone, while we may still choose what comes to the front.
        if from_game && surface.window.has_focus() {
            // The buttons lead back to the menu they were opened from.
            if outcome == Outcome::Leave {
                platform::focus_game();
            } else {
                platform::open_board();
            }
        }
        drop(surface);
    }
}

impl ApplicationHandler<Message> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.prices.is_none() {
            self.prices = Some(create_prices(event_loop));
            if std::env::args().any(|argument| argument == "--settings") {
                open_settings(false, false);
            }
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        if let StartCause::ResumeTimeReached { .. } = cause {
            event_loop.set_control_flow(ControlFlow::Wait);
            for surface in self.surfaces() {
                surface.window.request_redraw();
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, message: Message) {
        let (id, at) = match message {
            Message::Repaint(id, at) => (id, at),
            Message::RedrawSettings => {
                if let Some(settings) = &self.settings {
                    settings.surface.window.request_redraw();
                }
                return;
            }
            Message::RedrawOverlay => {
                if let Some(prices) = &self.prices {
                    prices.surface.window.request_redraw();
                }
                return;
            }
            Message::OpenSettings { from_game, searches } => {
                match (&mut self.settings, &self.prices) {
                    (Some(open), _) => {
                        open.from_game = from_game;
                        open.surface.window.set_minimized(false);
                        open.surface.window.focus_window();
                    }
                    (None, Some(prices)) => match create_settings(event_loop, &prices.surface.window, from_game, searches) {
                        Ok(settings) => {
                            let _ = prices.jobs.send(worker::Job::Leagues);
                            self.settings = Some(settings);
                            SETTINGS_OPEN.store(true, Ordering::Release);
                        }
                        Err(error) => eprintln!("cannot open the settings: {error}"),
                    },
                    (None, None) => {}
                }
                return;
            }
        };
        if let Some(prices) = self.prices.as_mut().filter(|prices| prices.surface.window.id() == id) {
            if !platform::overlay_visible() {
                // Showing the window redraws it, so nothing needs to be kept while it is hidden.
                prices.surface.pixels = Vec::new();
                return;
            }
        }
        if let Some(surface) = self.surfaces().find(|surface| surface.window.id() == id) {
            surface.redraw_at(event_loop, at);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(settings) = self.settings.as_mut().filter(|settings| settings.surface.window.id() == id) {
            let outcome = match event {
                WindowEvent::CloseRequested => Some(Outcome::Cancel),
                WindowEvent::RedrawRequested => {
                    let mut outcome = None;
                    settings.surface.draw(|ui| outcome = settings.ui.ui(ui).or(outcome));
                    outcome
                }
                event => {
                    settings.surface.handle(event_loop, &event);
                    None
                }
            };
            if let Some(outcome) = outcome {
                self.close_settings(outcome);
            }
            return;
        }
        let Some(prices) = self.prices.as_mut().filter(|prices| prices.surface.window.id() == id) else { return };
        match event {
            WindowEvent::RedrawRequested => {
                prices.surface.draw(|ui| prices.ui.ui(ui));
                if platform::showing_board() {
                    let scale = prices.surface.egui.pixels_per_point();
                    let pixels = |rect: &egui::Rect| {
                        let (min, max) = (rect.min * scale, rect.max * scale);
                        [min.x.round() as i32, min.y.round() as i32, max.x.round() as i32, max.y.round() as i32]
                    };
                    platform::shape_board(prices.ui.board_shape().iter().map(pixels).collect());
                }
            }
            // Closing is done from the tray; Alt+F4 only hides the overlay.
            WindowEvent::CloseRequested => platform::hide_overlay(),
            event => prices.surface.handle(event_loop, &event),
        }
    }
}

impl Surface {
    fn new(event_loop: &ActiveEventLoop, attributes: WindowAttributes) -> Result<Self, winit::error::OsError> {
        let window = event_loop.create_window(attributes)?;
        let RawWindowHandle::Win32(handle) = window.window_handle().expect("no window handle").as_raw() else {
            unreachable!("Windows only")
        };
        let egui = egui::Context::default();
        font::install(&egui);
        egui.set_visuals(egui::Visuals::dark());
        let id = window.id();
        egui.set_request_repaint_callback(move |request| {
            if let Some(messages) = MESSAGES.get() {
                let _ = messages.send_event(Message::Repaint(id, Instant::now() + request.delay));
            }
        });
        let scale = Some(window.scale_factor() as f32);
        let input = egui_winit::State::new(egui.clone(), ViewportId::ROOT, &window, scale, None, Some(2048));
        Ok(Self {
            window,
            hwnd: HWND(handle.hwnd.get() as *mut _),
            egui,
            input,
            raster: Raster::default(),
            pixels: Vec::new(),
            drawn: 0,
            drawn_at: None,
        })
    }

    fn handle(&mut self, event_loop: &ActiveEventLoop, event: &WindowEvent) {
        // egui-winit only knows what was copied in this window.
        if let WindowEvent::KeyboardInput { event: key, .. } = event
            && key.state.is_pressed()
            && key.physical_key == PhysicalKey::Code(KeyCode::KeyV)
            && let Some(text) = crate::clipboard::read_text()
        {
            self.input.set_clipboard_text(text);
        }
        if self.input.on_window_event(&self.window, event).repaint {
            self.redraw_at(event_loop, Instant::now());
        }
    }

    /// Draws at the given time, or later if the last frame was only just drawn.
    fn redraw_at(&self, event_loop: &ActiveEventLoop, at: Instant) {
        let at = self.drawn_at.map_or(at, |last| at.max(last + FRAME));
        if at <= Instant::now() {
            self.window.request_redraw();
            return;
        }
        let next = match event_loop.control_flow() {
            ControlFlow::WaitUntil(planned) => planned.min(at),
            _ => at,
        };
        event_loop.set_control_flow(ControlFlow::WaitUntil(next));
    }

    fn draw(&mut self, run: impl FnMut(&mut egui::Ui)) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.drawn_at = Some(Instant::now());
        let input = self.input.take_egui_input(&self.window);
        let mut output = self.egui.run_ui(input, run);
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                crate::chat::write_text(self.hwnd, text);
            }
        }
        self.input.handle_platform_output(&self.window, output.platform_output);

        let (width, height) = (size.width as usize, size.height as usize);
        let shapes = self.egui.tessellate(output.shapes, output.pixels_per_point);
        let fingerprint = Raster::fingerprint(&shapes, output.pixels_per_point);
        let same = output.textures_delta.set.is_empty()
            && fingerprint == self.drawn
            && self.pixels.len() == width * height;
        self.raster.update_textures(&mut output.textures_delta);
        if !same {
            self.pixels.resize(width * height, 0);
            let mut canvas = Canvas { pixels: &mut self.pixels, width, height };
            self.raster.paint(&mut canvas, &shapes, output.pixels_per_point, Color32::BLACK);
            self.drawn = fingerprint;
        }
        self.raster.free_textures(&mut output.textures_delta);
        self.present(size);
    }

    fn present(&self, size: PhysicalSize<u32>) {
        unsafe {
            let dc = GetDC(Some(self.hwnd));
            put_pixels(dc, &self.pixels, size.width as i32, size.height as i32);
            ReleaseDC(Some(self.hwnd), dc);
        }
    }
}

/// Describes 0x00RRGGBB pixels, the top row first.
pub fn picture_info(width: i32, height: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // Negative: the first row is the top one.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Draws them at the corner of `dc`.
pub fn put_pixels(dc: HDC, pixels: &[u32], width: i32, height: i32) {
    assert_eq!(pixels.len(), (width * height) as usize);
    let (info, across, down) = (picture_info(width, height), width as u32, height as u32);
    unsafe {
        SetDIBitsToDevice(dc, 0, 0, across, down, 0, 0, 0, down, pixels.as_ptr().cast(), &info, DIB_RGB_COLORS);
    }
}
