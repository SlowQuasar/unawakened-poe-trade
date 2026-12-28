//! The overlay window: connects winit, egui and the CPU renderer.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use egui::{Color32, ViewportId};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::*;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId, WindowLevel};

use crate::raster::{Canvas, Raster};
use crate::{font, platform, ui, worker};

/// A mouse can report 1000 moves per second; drawing each would only cost the game CPU time.
const FRAME: Duration = Duration::from_millis(16);

/// egui asks to be drawn again at this time.
struct Repaint(Instant);

struct Overlay {
    window: Window,
    hwnd: HWND,
    egui: egui::Context,
    input: egui_winit::State,
    ui: ui::Overlay,
    raster: Raster,
    pixels: Vec<u32>,
    /// What `pixels` shows.
    drawn: u64,
    drawn_at: Option<Instant>,
}

struct App {
    proxy: EventLoopProxy<Repaint>,
    overlay: Option<Overlay>,
}

pub fn run() {
    let event_loop = EventLoop::with_user_event().build().expect("cannot start the event loop");
    let mut app = App { proxy: event_loop.create_proxy(), overlay: None };
    event_loop.run_app(&mut app).expect("the event loop failed");
}

impl App {
    fn create(&self, event_loop: &ActiveEventLoop) -> Overlay {
        let attributes = Window::default_attributes()
            .with_title("Unawakened PoE Trade (native)")
            .with_decorations(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_skip_taskbar(true)
            .with_active(false)
            .with_visible(false)
            .with_inner_size(PhysicalSize::new(platform::OVERLAY_WIDTH as u32, 800));
        let window = event_loop.create_window(attributes).expect("cannot create the overlay window");
        let RawWindowHandle::Win32(handle) = window.window_handle().expect("no window handle").as_raw() else {
            unreachable!("Windows only")
        };
        platform::set_overlay_window(handle.hwnd.get());

        let egui = egui::Context::default();
        font::install(&egui);
        egui.set_visuals(egui::Visuals::dark());
        let proxy = self.proxy.clone();
        egui.set_request_repaint_callback(move |request| {
            let _ = proxy.send_event(Repaint(Instant::now() + request.delay));
        });
        let input = egui_winit::State::new(
            egui.clone(),
            ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(2048),
        );

        let view = worker::Shared::default();
        let (jobs, queue) = mpsc::channel();
        worker::spawn(queue, view.clone(), egui.clone());
        let (events, received) = mpsc::channel();
        let forward = jobs.clone();
        std::thread::spawn(move || {
            for event in received {
                let _ = forward.send(worker::Job::Platform(event));
            }
        });
        platform::spawn(events);

        Overlay {
            window,
            hwnd: HWND(handle.hwnd.get() as *mut _),
            egui,
            input,
            ui: ui::Overlay::new(view, jobs),
            raster: Raster::default(),
            pixels: Vec::new(),
            drawn: 0,
            drawn_at: None,
        }
    }
}

impl ApplicationHandler<Repaint> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.overlay.is_none() {
            self.overlay = Some(self.create(event_loop));
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        if let StartCause::ResumeTimeReached { .. } = cause {
            event_loop.set_control_flow(ControlFlow::Wait);
            if let Some(overlay) = &self.overlay {
                overlay.window.request_redraw();
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, Repaint(at): Repaint) {
        let Some(overlay) = &mut self.overlay else { return };
        if !platform::overlay_visible() {
            // Showing the window redraws it, so nothing needs to be kept while it is hidden.
            overlay.pixels = Vec::new();
        } else {
            overlay.redraw_at(event_loop, at);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(overlay) = &mut self.overlay else { return };
        match event {
            WindowEvent::RedrawRequested => overlay.draw(),
            // Closing is done from the tray; Alt+F4 only hides the overlay.
            WindowEvent::CloseRequested => platform::hide_overlay(),
            event => {
                if overlay.input.on_window_event(&overlay.window, &event).repaint {
                    overlay.redraw_at(event_loop, Instant::now());
                }
            }
        }
    }
}

impl Overlay {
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

    fn draw(&mut self) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.drawn_at = Some(Instant::now());
        let input = self.input.take_egui_input(&self.window);
        let mut output = self.egui.run_ui(input, |ui| self.ui.ui(ui));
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
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.width as i32,
                // Negative: the first row is the top one.
                biHeight: -(size.height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = GetDC(Some(self.hwnd));
            SetDIBitsToDevice(
                dc,
                0,
                0,
                size.width,
                size.height,
                0,
                0,
                0,
                size.height,
                self.pixels.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
            ReleaseDC(Some(self.hwnd), dc);
        }
    }
}
