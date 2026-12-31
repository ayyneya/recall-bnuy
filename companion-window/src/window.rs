//! The window and its frames. Nothing is drawn while it isn't the one in use: hidden, minimised, or another in front.
//! In use, a frame is drawn when something moves, and otherwise once a second for the timer.

use crate::measure::{self, Scenario};
use crate::theme::Theme;
use crate::view::{View, SIZE};
use crate::{fonts, shot, Options};
use eframe::{egui, UserEvent};
use ow_presence::now_millis;
use ow_presence::settings::PresenceLevel;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

/// Until the next frame while something moves: under a 60 Hz screen's 16.7 ms, so the swap waits for the screen, and
/// 60 at most on a faster one.
const FRAME: Duration = Duration::from_millis(12);

pub fn run(options: Options) -> Result<(), Box<dyn std::error::Error>> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Discord")
        .with_inner_size(SIZE)
        .with_resizable(false)
        .with_maximize_button(false);
    if cfg!(target_os = "macos") {
        // The sheet runs to the window's top, with the Mac's three buttons on it.
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false)
            .with_movable_by_background(true);
    }
    let native = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        persist_window: false,
        system_font_fallback: false,
        centered: true,
        ..eframe::NativeOptions::default()
    };
    let main: Main = Rc::default();
    let measured = options.measure;
    let events = EventLoop::<UserEvent>::with_user_event().build()?;
    let inner = eframe::create_native(
        "ow-presence-window",
        native,
        Box::new({
            let main = Rc::clone(&main);
            move |cc| {
                let dark = options
                    .dark
                    .or_else(|| {
                        cc.egui_ctx
                            .system_theme()
                            .map(|theme| theme == egui::Theme::Dark)
                    })
                    .unwrap_or(false);
                let mut view = View::new(now_millis(), Theme { dark });
                view.stage_follows = options.stage_follows;
                view.whole_points = options.whole_points;
                view.card_light = options.card_light;
                view.shadow_up = options.shadow_up;
                view.model.page = options.page;
                view.model.level = options.level;
                view.level_from = options.level;
                view.motion
                    .still
                    .set(options.reduce_motion || reduce_motion());
                if options.phone {
                    view.model.device = crate::model::Device::Phone;
                }
                if options.off {
                    view.set_power(false, now_millis());
                }
                if options.shot.is_some() {
                    let gl = cc.gl.as_ref().ok_or("no OpenGL")?;
                    shot::take(gl, &options, &mut view)?;
                    std::process::exit(0);
                }
                fonts::install(&cc.egui_ctx, options.inter);
                cc.egui_ctx
                    .options_mut(|egui| egui.zoom_with_keyboard = false);
                *main.borrow_mut() = cc.winit_window().cloned();
                if options.measure {
                    measure::start(cc.egui_ctx.clone());
                }
                Ok(Box::new(App {
                    view,
                    dark: options.dark,
                    still: options.reduce_motion,
                    was_live: false,
                }))
            }
        }),
        &events,
    );
    let mut gate = Gate {
        inner,
        main,
        focused: false,
        held: None,
        measured,
        other: None,
    };
    events.run_app(&mut gate)?;
    Ok(())
}

/// The Mac's own Reduce Motion.
#[cfg(target_os = "macos")]
fn reduce_motion() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(not(target_os = "macos"))]
fn reduce_motion() -> bool {
    false
}

struct App {
    view: View,
    dark: Option<bool>,
    /// Asked for by `--reduce-motion`.
    still: bool,
    was_live: bool,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        measure::count_frame();
        let ctx = ui.ctx().clone();
        let (time, live) = ctx.input(|input| {
            (
                input.time,
                input.focused && input.viewport().visible().unwrap_or(true),
            )
        });
        if live && !self.was_live {
            // It may have been changed in System Settings meanwhile.
            self.view.motion.still.set(self.still || reduce_motion());
        }
        self.was_live = live;
        self.follow(measure::scenario());
        if let Some(dark) = self
            .dark
            .or_else(|| ctx.system_theme().map(|theme| theme == egui::Theme::Dark))
        {
            self.view.theme = Theme { dark };
        }

        fonts::follow(&ctx, self.view.theme.dark);

        let now = now_millis();
        self.view.motion.begin(time, live);
        self.view.show(ui, now);

        if !live {
            return;
        }
        if self.view.motion.busy() {
            ctx.request_repaint_after(FRAME);
        } else if self.view.model.power {
            // The timer turns over on the whole second.
            let left = 1_001 - now.rem_euclid(1_000);
            ctx.request_repaint_after(Duration::from_millis(left as u64));
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.view.theme.ground().to_normalized_gamma_f32()
    }
}

impl App {
    /// What `--measure` wants on the screen.
    fn follow(&mut self, scenario: Scenario) {
        let (still, level) = match scenario {
            Scenario::None => return,
            Scenario::Still => (true, PresenceLevel::Live),
            Scenario::Word => (false, PresenceLevel::Live),
            Scenario::Moving | Scenario::Away => (false, PresenceLevel::Custom),
        };
        self.view.motion.still.set(still);
        if self.view.model.level != level {
            self.view.choose(level, now_millis());
        }
    }
}

type Main = Rc<RefCell<Option<Arc<Window>>>>;

/// Between the system's events and eframe, which draws a frame for each: while the window isn't in use, a pointer
/// passing over it draws nothing.
struct Gate<'a> {
    inner: eframe::EframeWinitApplication<'a>,
    main: Main,
    focused: bool,
    /// Where the pointer was last seen meanwhile, given on when the window is in use again.
    held: Option<WindowEvent>,
    measured: bool,
    /// `--measure`'s second window, which takes the keyboard away from the first.
    other: Option<Window>,
}

impl Gate<'_> {
    fn id(&self) -> Option<WindowId> {
        self.main.borrow().as_ref().map(|window| window.id())
    }

    /// Moves the keyboard's focus as `--measure` asks.
    fn focus(&mut self, events: &ActiveEventLoop) {
        if !self.measured {
            return;
        }
        let Some(id) = self.id() else {
            return;
        };
        match measure::focus_wanted() {
            Some(measure::Focus::Here) => {
                if let Some(window) = self.main.borrow().as_ref() {
                    window.focus_window();
                }
            }
            Some(measure::Focus::Elsewhere) => {
                let attributes = Window::default_attributes()
                    .with_title("Elsewhere")
                    .with_inner_size(winit::dpi::LogicalSize::new(200.0, 80.0));
                if let Ok(window) = events.create_window(attributes) {
                    window.focus_window();
                    self.other = Some(window);
                }
            }
            // The system wouldn't (a screen with no window manager): eframe is told as if it had.
            Some(measure::Focus::Pretend(focused)) => {
                self.window_event(events, id, WindowEvent::Focused(focused));
            }
            None => {}
        }
    }
}

impl ApplicationHandler<UserEvent> for Gate<'_> {
    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.id() != Some(id) {
            return;
        }
        match &event {
            WindowEvent::Focused(focused) => {
                self.focused = *focused;
                measure::focused(*focused);
                if *focused {
                    if let Some(held) = self.held.take() {
                        self.inner.window_event(events, id, held);
                    }
                }
            }
            WindowEvent::CursorMoved { .. } | WindowEvent::CursorLeft { .. } if !self.focused => {
                self.held = Some(event);
                return;
            }
            WindowEvent::CursorEntered { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::ModifiersChanged(_)
            | WindowEvent::PinchGesture { .. }
                if !self.focused =>
            {
                return;
            }
            _ => {}
        }
        self.inner.window_event(events, id, event);
    }

    fn device_event(&mut self, events: &ActiveEventLoop, device: DeviceId, event: DeviceEvent) {
        if self.focused {
            self.inner.device_event(events, device, event);
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, event: UserEvent) {
        self.focus(events);
        self.inner.user_event(events, event);
    }

    fn resumed(&mut self, events: &ActiveEventLoop) {
        self.inner.resumed(events);
    }

    fn suspended(&mut self, events: &ActiveEventLoop) {
        self.inner.suspended(events);
    }

    fn new_events(&mut self, events: &ActiveEventLoop, cause: StartCause) {
        self.inner.new_events(events, cause);
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        self.inner.about_to_wait(events);
    }

    fn exiting(&mut self, events: &ActiveEventLoop) {
        self.inner.exiting(events);
    }

    fn memory_warning(&mut self, events: &ActiveEventLoop) {
        self.inner.memory_warning(events);
    }
}
