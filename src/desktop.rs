//! Window management model: windows, per-monitor workspaces and their mapping onto the smithay `Space`.
use smithay::{
    backend::renderer::element::{
        solid::{SolidColorBuffer, SolidColorRenderElement},
        utils::CropRenderElement,
    },
    backend::renderer::{element::Kind, gles::element::PixelShaderElement, utils::with_renderer_surface_state},
    desktop::Window,
    output::Output,
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_protocols::{wp::content_type::v1::server::wp_content_type_v1, xdg::shell::server::xdg_toplevel},
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Physical, Point, Rectangle},
    wayland::{
        compositor::{TraversalAction, get_parent, with_states, with_surface_tree_downward},
        content_type::ContentTypeSurfaceCachedState,
        fractional_scale::with_fractional_scale,
        shell::xdg::XdgToplevelSurfaceData,
    },
    xwayland::{X11Surface, xwm::WmWindowType},
};
use std::time::{Duration, Instant};

use splice_layout::{Appearance, Desk, DragKind, Edges, GAMING, Placement, Rect, WindowInfo, Workspace, arrange, place_floating};

use crate::{
    State,
    leaving::{Leaving, Picture},
    pages::{Page, Shown, page_area},
};
use smithay::wayland::seat::WaylandFocus;

pub type WindowId = u64;

/// What a shadow was drawn for: its area, spread, radius, strength and tint, and corners.
pub type ShadowKey = (Rectangle<i32, Logical>, i32, i32, [f32; 4], crate::effects::Corners);
/// What a ring was drawn for: its area, border, radius, color, corners and whether it has the brackets.
pub type RingKey = (Rectangle<i32, Logical>, i32, i32, [f32; 4], crate::effects::Corners, bool);

pub struct Managed {
    pub id: WindowId,
    pub window: Window,
    pub floating: bool,
    pub fullscreen: bool,
    pub tiled_width: Option<i32>,
    pub floating_rect: Option<Rect>,
    pub parent: Option<WindowId>,
    pub app_id: Option<String>,
    /// Kept current for title rules (see `update_title`).
    pub title: Option<String>,
    /// Placed as a dialog: it has a parent, or it is an X11 transient, popup or fixed-size window.
    pub dialog: bool,
    /// Floats on every workspace of its monitor: `refresh` brings it onto the shown one.
    pub sticky: bool,
    /// Covers its monitor in front of the other windows (`overlay` rule).
    pub overlay: bool,
    /// The black area standing in for the window in captures, if a rule keeps it out of them.
    pub capture_blank: smithay::backend::renderer::element::Id,
    /// The window in `ext-foreign-toplevel-list`, which capture sources refer to.
    pub foreign: Option<smithay::wayland::foreign_toplevel_list::ForeignToplevelHandle>,
    /// Commits of the main surface, to tell capture sessions when the window changed.
    pub commits: u64,
    /// The layout currently shows the window fullscreen (above the `Top` layer, below `Overlay`).
    pub shown_fullscreen: bool,
    /// Asked for attention without having the focus (`xdg-activation`).
    pub urgent: bool,
    /// An X11 client (Wine's exclusive fullscreen on losing the focus) minimized itself and was told so; the window
    /// stays where it is, and gets restored when it takes the focus again.
    pub minimized: bool,
    /// Border color for the current focus state.
    pub border_color: [f32; 4],
    /// On its way to a new place.
    pub slide: Option<Slide>,
    /// How it came onto the screen last.
    pub appearing: Option<Appearing>,
    /// The monitor it was last placed on (`None`: never placed yet).
    pub last_monitor: Option<usize>,
    /// What was last drawn of it, while it is on the screen and closing it is animated.
    pub picture: Option<Picture>,
    /// It is closed, and only kept until it is off the screen (see `Desktop::closing`).
    pub leaving: Option<Leaving>,
    /// How it moves when its monitor shows another workspace, and how far that is from its place now.
    pub page: Page,
    pub page_offset: i32,
    pub shadow: Option<(smithay::backend::renderer::gles::element::PixelShaderElement, ShadowKey)>,
    /// The rounded border ring and what it was built for (frame, radius, width, color).
    pub ring: Option<(smithay::backend::renderer::gles::element::PixelShaderElement, RingKey)>,
    /// Floating state to restore when leaving the scratchpad.
    pub scratchpad_floating: Option<bool>,
    /// Rules and workspace are applied at the first commit, once the app id is known.
    pub placed: bool,
    /// A floating window placed before its first buffer: it stays out of the layout until the client has picked
    /// its size (see `place_pending`).
    pub awaiting_size: bool,
    /// Frame (content plus border) in global coordinates, while placed.
    pub frame: Option<(Rect, i32)>,
    /// Top, bottom, left, right border strips. Buffers persist so damage tracking stays exact.
    borders: [SolidColorBuffer; 4],
}

/// `rect` at `size` (up to 1) of its width and height around its middle, on whole pixels.
fn shrunk(rect: Rect, size: f64) -> Rect {
    let inset = |length: i32| (f64::from(length) * (1.0 - size) / 2.0).round() as i32;
    let (dx, dy) = (inset(rect.width), inset(rect.height));
    Rect { x: rect.x + dx, y: rect.y + dy, width: rect.width - 2 * dx, height: rect.height - 2 * dy }
}

impl Managed {
    /// What window rules select it by.
    pub fn subject(&self) -> splice_config::Subject<'_> {
        splice_config::Subject { app_id: self.app_id.as_deref(), title: self.title.as_deref(), dialog: self.parent.is_some() }
    }
}

pub(crate) fn ease_out(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// How long the windows' animations take, in milliseconds; 0 for none.
#[derive(Clone, Copy)]
pub struct Timings {
    /// Fading in when shown again (its workspace, the scratchpad).
    show: u32,
    /// Growing and fading in when new.
    open: u32,
    /// Shrinking and fading out when closed.
    pub close: u32,
    /// Springing to a new place.
    slide: u32,
    /// Workspaces sliding out and in.
    pub workspace: u32,
}

impl Timings {
    pub fn of(effects: &splice_config::EffectsConfig) -> Self {
        match effects.animation_ms {
            0 => Self { show: 0, open: 0, close: 0, slide: 0, workspace: 0 },
            show => Self {
                show,
                open: effects.animation_open_ms,
                close: effects.animation_close_ms,
                slide: effects.animation_move_ms,
                workspace: effects.animation_workspace_ms,
            },
        }
    }
}

/// How far an animation of `ms` that began at `since` is, from 0 to 1.
pub(crate) fn progress(since: Instant, ms: u32) -> f64 {
    if ms == 0 { 1.0 } else { (since.elapsed().as_secs_f64() * 1000.0 / f64::from(ms)).min(1.0) }
}

/// The spring that pulls a window to its place, over a time from 0 to 1: how fast it comes to rest and how fast it
/// swings. It runs about 4 % past the place and at the end is within a pixel of it, however wide the monitor.
const SPRING_DECAY: f64 = 8.5;
const SPRING_SWING: f64 = 8.3;

/// Where a spring let go at `offset` from its rest with `velocity` is at `t`, and how fast it moves then.
fn spring(offset: f64, velocity: f64, t: f64) -> (f64, f64) {
    if t >= 1.0 {
        return (0.0, 0.0);
    }
    let (a, w) = (SPRING_DECAY, SPRING_SWING);
    let swing = (velocity + a * offset) / w;
    let (sin, cos) = (w * t).sin_cos();
    let decay = (-a * t).exp();
    (decay * (offset * cos + swing * sin), decay * (velocity * cos - (a * swing + w * offset) * sin))
}

/// A window on its way to a new place.
#[derive(Clone, Copy)]
pub struct Slide {
    /// Where it was let go, relative to its place (logical pixels), and how fast it moved (per slide length).
    offset: (f64, f64),
    velocity: (f64, f64),
    since: Instant,
}

impl Slide {
    /// Offset and velocity now.
    fn now(&self, ms: u32) -> ((f64, f64), (f64, f64)) {
        let t = progress(self.since, ms);
        let (x, vx) = spring(self.offset.0, self.velocity.0, t);
        let (y, vy) = spring(self.offset.1, self.velocity.1, t);
        ((x, y), (vx, vy))
    }
}

/// How a window comes onto the screen.
#[derive(Clone, Copy)]
pub enum Appearing {
    /// New, and its client has not drawn anything yet: nothing shows, or the animation would be over (around an
    /// empty frame) before a slow client's first picture.
    Waiting,
    /// New: it grows and fades in.
    Opening(Instant),
    /// Shown again: it fades in.
    Returning(Instant),
}

/// The size a new window starts growing from, and a closed one shrinks to.
const OPEN_FROM: f64 = 0.9;

impl Managed {
    /// How far the window is still from its place (logical pixels).
    fn slide_offset(&self, timings: Timings) -> Point<i32, Logical> {
        let ((x, y), _) = self.slide.map_or_else(Default::default, |slide| slide.now(timings.slide));
        (x.round() as i32, y.round() as i32).into()
    }

    /// Opacity factor while fading in (1.0 when done) or, closed, out.
    pub fn fade(&self, timings: Timings) -> f32 {
        if let Some(leaving) = &self.leaving {
            return leaving.fade * (1.0 - ease_out(progress(leaving.since, timings.close))) as f32;
        }
        match self.appearing {
            Some(Appearing::Waiting) if timings.open > 0 => 0.0,
            Some(Appearing::Opening(since)) => ease_out(progress(since, timings.open)) as f32,
            Some(Appearing::Returning(since)) => ease_out(progress(since, timings.show)) as f32,
            _ => 1.0,
        }
    }

    /// The part of its width and height it is drawn at while it grows in or, closed, shrinks.
    fn drawn_size(&self, timings: Timings) -> f64 {
        if let Some(leaving) = &self.leaving {
            return leaving.size * (1.0 - (1.0 - OPEN_FROM) * ease_out(progress(leaving.since, timings.close)));
        }
        match self.appearing {
            // An overlay covers its monitor.
            Some(Appearing::Opening(since)) if !self.overlay => OPEN_FROM + (1.0 - OPEN_FROM) * ease_out(progress(since, timings.open)),
            _ => 1.0,
        }
    }

    /// Its frame on the screen, or the one it had while it moves out with its workspace.
    fn place(&self) -> Option<(Rect, i32)> {
        match self.page {
            Page::Departing { frame, .. } => self.frame.or(Some(frame)),
            _ => self.frame,
        }
    }

    /// Whether it is drawn as the window with the focus: it has it, or had it when it went (its marks go with it).
    pub fn looks_focused(&self, focused: Option<WindowId>) -> bool {
        focused == Some(self.id)
            || self.leaving.as_ref().is_some_and(|leaving| leaving.focused)
            || matches!(self.page, Page::Departing { focused: true, .. })
    }

    /// The part of its output's `area` it is drawn in.
    pub fn visible_area(&self, area: Rectangle<i32, Physical>, scale: f64) -> Rectangle<i32, Physical> {
        page_area(area, self.page_offset, scale)
    }

    /// The frame (content plus border) where animations show it now: on its way to its place and, while a new
    /// window grows or a closed one shrinks, smaller around its middle. Everything drawn for a window goes by this.
    pub fn drawn_frame(&self, timings: Timings) -> Option<(Rect, i32)> {
        let (frame, border) = self.place()?;
        let slide = self.slide_offset(timings);
        let place = Rect { x: frame.x + slide.x + self.page_offset, y: frame.y + slide.y, ..frame };
        Some((shrunk(place, self.drawn_size(timings)), border))
    }

    /// The content's size as drawn now, as a part of its full width and height.
    pub fn content_size(&self, timings: Timings) -> (f64, f64) {
        let (Some((place, _)), Some((drawn, b))) = (self.place(), self.drawn_frame(timings)) else { return (1.0, 1.0) };
        let part = |drawn: i32, full: i32| f64::from((drawn - 2 * b).max(1)) / f64::from((full - 2 * b).max(1));
        (part(drawn.width, place.width), part(drawn.height, place.height))
    }

    /// An animation is running (or finished less than a frame ago and needs one last redraw).
    pub fn animating(&self, timings: Timings) -> bool {
        let running = |since: Instant, ms: u32| ms > 0 && since.elapsed().as_millis() <= u128::from(ms) + 40;
        self.slide.is_some_and(|slide| running(slide.since, timings.slide))
            || self.leaving.as_ref().is_some_and(|leaving| running(leaving.since, timings.close))
            || match self.appearing {
                Some(Appearing::Opening(since)) => running(since, timings.open),
                Some(Appearing::Returning(since)) => running(since, timings.show),
                Some(Appearing::Waiting) | None => false,
            }
    }

    /// The client has given the window a picture.
    pub fn has_picture(&self) -> bool {
        self.surface().is_some_and(|surface| with_renderer_surface_state(&surface, |state| state.buffer().is_some()).unwrap_or(false))
    }

    /// The window's main surface (an X11 window has none until Xwayland associates one).
    pub fn surface(&self) -> Option<WlSurface> {
        self.window.wl_surface().map(|s| s.into_owned())
    }

    pub fn has_surface(&self, surface: &WlSurface) -> bool {
        self.window.wl_surface().is_some_and(|s| &*s == surface)
    }

    /// Ask the client to close the window.
    pub fn close(&self) {
        if let Some(toplevel) = self.window.toplevel() {
            toplevel.send_close();
        } else if let Some(x11) = self.window.x11_surface() {
            let _ = x11.close();
        }
    }

    pub(crate) fn info(&self) -> WindowInfo<WindowId> {
        WindowInfo {
            id: self.id,
            floating: self.floating,
            fullscreen: self.fullscreen,
            tiled_width: self.tiled_width,
            floating_rect: self.floating_rect,
            parent: self.parent,
            overlay: self.overlay,
        }
    }
}

/// An interactive pointer drag started with modifier + button.
pub struct Drag {
    pub id: WindowId,
    /// The button that holds it; no other one ends it.
    pub button: u32,
    pub kind: DragKind,
    pub start: Point<f64, Logical>,
    pub start_rect: Rect,
    pub start_width: i32,
}

pub struct Desktop {
    pub windows: Vec<Managed>,
    /// Closed windows that still shrink and fade out. Only drawing knows them.
    pub closing: Vec<Managed>,
    /// The workspace each output shows, and its way there.
    pub shown: Vec<Shown>,
    pub desk: Desk<WindowId>,
    /// The monitor keyboard commands act on; follows the pointer.
    pub focused_monitor: usize,
    pub appearance: Appearance,
    pub drag: Option<Drag>,
    /// Global floating stack shown above all workspaces, on the monitor under the pointer.
    pub scratchpad: Workspace<WindowId>,
    pub scratchpad_visible: bool,
    /// Whether keyboard focus is on the scratchpad rather than the workspace.
    pub focus_scratch: bool,
    next_id: WindowId,
}

impl Desktop {
    pub fn new(workspace_outputs: Vec<String>, gaming_output: Option<String>, appearance: Appearance) -> Self {
        Self {
            windows: Vec::new(),
            closing: Vec::new(),
            shown: Vec::new(),
            desk: Desk::new(workspace_outputs, gaming_output),
            focused_monitor: 0,
            appearance,
            drag: None,
            scratchpad: Workspace::default(),
            scratchpad_visible: false,
            focus_scratch: false,
            next_id: 1,
        }
    }

    /// The windows, and the closed ones still to be seen.
    pub fn drawn(&self) -> impl DoubleEndedIterator<Item = &Managed> {
        self.windows.iter().chain(&self.closing)
    }

    pub fn by_x11(&self, window_id: u32) -> Option<&Managed> {
        self.windows.iter().find(|w| w.window.x11_surface().is_some_and(|x| x.window_id() == window_id))
    }

    pub fn get(&self, id: WindowId) -> Option<&Managed> {
        self.windows.iter().find(|w| w.id == id)
    }

    pub fn get_mut(&mut self, id: WindowId) -> Option<&mut Managed> {
        self.windows.iter_mut().find(|w| w.id == id)
    }

    pub fn by_surface(&self, surface: &WlSurface) -> Option<&Managed> {
        self.windows.iter().find(|w| w.has_surface(surface))
    }

    /// The workspace shown on the focused monitor.
    pub fn current(&self) -> Option<&Workspace<WindowId>> {
        self.desk.monitors.get(self.focused_monitor).map(|m| m.workspaces.current())
    }

    pub fn focused(&self) -> Option<WindowId> {
        if self.scratchpad_visible && self.focus_scratch && self.scratchpad.focused.is_some() {
            self.scratchpad.focused
        } else {
            self.current().and_then(|w| w.focused)
        }
    }

    pub fn in_scratchpad(&self, id: WindowId) -> bool {
        self.scratchpad.windows.contains(&id)
    }

    /// Area windows may use on the monitor a window lives on (below bars and panels).
    pub fn monitor_area_of(&self, id: WindowId) -> Option<Rect> {
        let monitor = self.desk.locate(&id).map(|(m, _)| m).unwrap_or(self.focused_monitor);
        self.desk.monitors.get(monitor).map(|m| m.usable)
    }
}

impl State {
    /// Register a new toplevel. It joins a workspace at its first commit (see `place_pending`).
    pub fn add_window(&mut self, window: Window) {
        let toplevel = window.toplevel().expect("wayland window").clone();
        self.push_window(window);
        // The client waits for a configure before it may attach a buffer.
        toplevel.send_configure();
    }

    /// Register a mapped X11 window. Its class is known already, so it is placed right away.
    pub fn add_x11_window(&mut self, x11: X11Surface) {
        // A client that wants to open fullscreen says so before it maps the window. Laid out as a tile first, a
        // game that sizes its picture once would keep the tile's size in the fullscreen window.
        let fullscreen = x11.is_fullscreen();
        let id = self.push_window(Window::new_x11_window(x11));
        if let Some(m) = self.desktop.get_mut(id) {
            m.fullscreen = fullscreen;
        }
        self.place(id);
        self.size_floating_to_client(id);
        self.refresh();
    }

    fn push_window(&mut self, window: Window) -> WindowId {
        let d = &mut self.desktop;
        let id = d.next_id;
        d.next_id += 1;
        d.windows.push(Managed {
            id,
            window,
            floating: false,
            fullscreen: false,
            tiled_width: None,
            floating_rect: None,
            parent: None,
            app_id: None,
            title: None,
            dialog: false,
            sticky: false,
            overlay: false,
            capture_blank: smithay::backend::renderer::element::Id::new(),
            foreign: None,
            commits: 0,
            urgent: false,
            minimized: false,
            shown_fullscreen: false,
            border_color: [0.0; 4],
            ring: None,
            slide: None,
            appearing: None,
            last_monitor: None,
            picture: None,
            leaving: None,
            page: Page::Still,
            page_offset: 0,
            shadow: None,
            scratchpad_floating: None,
            placed: false,
            awaiting_size: false,
            frame: None,
            borders: Default::default(),
        });
        self.announce_foreign_toplevel(id);
        id
    }

    /// Apply window rules and pick the workspace once the app id is known.
    ///
    /// A floating window's first commit carries no buffer, so its size is unknown yet. Laid out right away it would
    /// get the layout's default and be configured to it; a fixed-size dialog ignores that and draws its small content
    /// in a corner of a huge frame. It waits instead, configured only with the initial size-less configure that lets
    /// the client choose, and takes the size of its first buffer.
    pub fn place_pending(&mut self, surface: &WlSurface) {
        let Some(m) = self.desktop.by_surface(surface).filter(|m| !m.placed || m.awaiting_size) else {
            return;
        };
        let id = m.id;
        if m.placed {
            // Not in the space yet, so the commit handler does not update its size.
            m.window.on_commit();
            let size = m.window.geometry().size;
            if size.w <= 0 || size.h <= 0 {
                return;
            }
            if let Some(m) = self.desktop.get_mut(id) {
                m.awaiting_size = false;
            }
        } else {
            self.place(id);
            if let Some(m) = self.desktop.get_mut(id)
                && m.placed
                && m.floating
                && m.floating_rect.is_none()
            {
                let size = m.window.geometry().size;
                m.awaiting_size = size.w <= 0 || size.h <= 0;
            }
        }
        self.size_floating_to_client(id);
        self.refresh();
    }

    /// A floating window without a place of its own starts at the size its client wants, centered on its monitor.
    /// The layout's default, two thirds of the work area, is far more than a fixed-size dialog can fill: it drew its
    /// small content in a corner of a huge frame.
    fn size_floating_to_client(&mut self, id: WindowId) {
        let Some(m) = self.desktop.get(id) else { return };
        if !m.floating || m.floating_rect.is_some() {
            return;
        }
        let size = m.window.geometry().size;
        let Some(area) = self.desktop.monitor_area_of(id) else { return };
        if size.w <= 0 || size.h <= 0 {
            return;
        }
        // The rect is the frame: the content is smaller by the border on every side.
        let border = self.desktop.appearance.border_width;
        let (width, height) = (size.w + 2 * border, size.h + 2 * border);
        let rect = Rect { x: (area.width - width) / 2, y: (area.height - height) / 2, width, height };
        if let Some(m) = self.desktop.get_mut(id) {
            m.floating_rect = Some(rect);
        }
    }

    /// Windows that arrived while no monitor existed get placed once one appears.
    pub fn place_all_pending(&mut self) {
        let pending: Vec<_> = self.desktop.windows.iter().filter(|m| !m.placed).map(|m| m.id).collect();
        for id in pending {
            self.place(id);
        }
    }

    fn place(&mut self, id: WindowId) {
        self.place_after_parents(id, &mut Vec::new());
    }

    /// `children` are the windows waiting for `id` to be placed first, as their parent.
    fn place_after_parents(&mut self, id: WindowId, children: &mut Vec<WindowId>) {
        let Some(m) = self.desktop.get(id) else { return };
        if m.placed || self.desktop.desk.monitors.is_empty() {
            return;
        }
        let title = current_title(&m.window);
        let (app_id, parent, x11_float) = match m.window.x11_surface() {
            Some(x11) => {
                // Steam and friends: dialogs and popups float above their owner, fixed-size windows too.
                let parent = x11.is_transient_for().and_then(|w| self.desktop.by_x11(w).map(|p| p.id));
                let class = x11.class();
                let floats = x11.is_modal()
                    || x11.is_transient_for().is_some()
                    || matches!(
                        x11.window_type(),
                        Some(
                            WmWindowType::Dialog
                                | WmWindowType::Utility
                                | WmWindowType::Splash
                                | WmWindowType::Toolbar
                                | WmWindowType::Notification
                        )
                    )
                    || x11.min_size().is_some_and(|min| x11.max_size() == Some(min));
                ((!class.is_empty()).then_some(class), parent, floats)
            }
            None => {
                let app_id = m.surface().and_then(|surface| {
                    with_states(&surface, |states| {
                        states.data_map.get::<XdgToplevelSurfaceData>().and_then(|data| data.lock().unwrap().app_id.clone())
                    })
                });
                let parent =
                    m.window.toplevel().and_then(|t| t.parent()).and_then(|surface| self.desktop.by_surface(&surface).map(|p| p.id));
                (app_id, parent, false)
            }
        };
        // X11 takes WM_TRANSIENT_FOR as the client sets it: a window may name itself, or a window transient
        // for it. Such a parent cannot be placed first, so the window has none.
        let parent = parent.filter(|p| *p != id && !children.contains(p));
        // A child may be announced before its parent; place the parent first.
        if let Some(parent) = parent {
            children.push(id);
            self.place_after_parents(parent, children);
            children.pop();
        }
        let dialog = parent.is_some() || x11_float;
        // No title: it may say more about the user than the log should.
        tracing::info!("new window: app_id={app_id:?} dialog={dialog}");

        let subject = splice_config::Subject { app_id: app_id.as_deref(), title: title.as_deref(), dialog };
        let placement = splice_config::resolve(&self.config.rules, subject, self.config.float_dialogs);
        let remembered = (!dialog).then(|| self.recall_floating(app_id.as_deref())).flatten();
        let surface = self.desktop.get(id).and_then(|m| m.surface());
        let game = self.is_game(app_id.as_deref(), surface.as_ref(), parent);
        let d = &mut self.desktop;
        // Dialogs join their parent's workspace, everything else the focused monitor's shown one.
        let focused = d.focused_monitor.min(d.desk.monitors.len() - 1);
        let (mut monitor, mut active) =
            parent.and_then(|p| d.desk.locate(&p)).unwrap_or((focused, d.desk.monitors[focused].workspaces.active));
        // Rules only apply while their workspace or monitor exists; a workspace belongs to its monitor.
        let rule_workspace = placement.workspace.filter(|n| d.desk.owner(*n).is_some());
        if rule_workspace.is_none()
            && let Some(index) =
                placement.output.as_deref().and_then(|name| d.desk.monitors.iter().position(|m| m.name.as_deref() == Some(name)))
        {
            monitor = index;
            active = d.desk.monitors[index].workspaces.active;
        }
        let mut number = rule_workspace.unwrap_or(active);
        if let Some(owner) = d.desk.owner(number) {
            monitor = owner;
        }
        if game && let Some(gaming) = d.desk.ensure_gaming() {
            monitor = gaming;
            number = GAMING;
            d.desk.monitors[monitor].workspaces.select(GAMING);
        } else if number == GAMING {
            // Only games start on the gaming workspace; show the monitor's own instead.
            number = d.desk.monitors[monitor].workspaces.home;
            d.desk.monitors[monitor].workspaces.select(number);
        }
        let workspaces = &mut d.desk.monitors[monitor].workspaces;
        if number == workspaces.active {
            workspaces.add(id);
        } else {
            workspaces.add_to(number, id);
        }
        d.focus_scratch = false;
        if number == d.desk.monitors[monitor].workspaces.active {
            d.focused_monitor = monitor;
        }
        if let Some(m) = d.get_mut(id) {
            m.placed = true;
            // Sticky windows float: a column cannot be on every workspace. Overlays are on every one.
            m.floating = placement.floating || x11_float || placement.sticky || placement.overlay;
            m.sticky = placement.sticky || placement.overlay;
            m.overlay = placement.overlay;
            m.parent = parent;
            m.app_id = app_id;
            m.title = title;
            m.dialog = dialog;
            if m.floating && m.floating_rect.is_none() {
                m.floating_rect = remembered;
            }
            // Overrides what the client asked for before it was placed.
            if let Some(fullscreen) = placement.fullscreen {
                m.fullscreen = fullscreen;
            }
            m.fullscreen &= !m.overlay;
        }
    }

    /// Whether a rule keeps `m` out of screenshots, recordings and streams.
    pub fn blocks_capture(&self, m: &Managed) -> bool {
        splice_config::any_blocks_capture(&self.config.rules) && splice_config::blocks_capture(&self.config.rules, m.subject())
    }

    /// A toplevel got a parent after it was placed (`xdg-foreign` sets it once the dialog exists): it is a
    /// dialog now, floating if the rules let dialogs float. A window that is not placed yet reads its parent
    /// when it is.
    pub fn parent_changed(&mut self, surface: &WlSurface) {
        let Some(m) = self.desktop.by_surface(surface).filter(|m| m.placed) else { return };
        let id = m.id;
        let parent = m.window.toplevel().and_then(|t| t.parent()).and_then(|parent| self.desktop.by_surface(&parent).map(|p| p.id));
        if parent.is_none() || parent == m.parent {
            return;
        }
        let subject = splice_config::Subject { dialog: true, ..m.subject() };
        let floating = splice_config::resolve(&self.config.rules, subject, self.config.float_dialogs).floating;
        if let Some(m) = self.desktop.get_mut(id) {
            m.parent = parent;
            if floating && !m.floating {
                m.floating = true;
                m.floating_rect = None;
                m.fullscreen = false;
            }
        }
        self.size_floating_to_client(id);
        self.refresh();
    }

    /// The window's title changed: rules that select by title see the new one.
    pub fn update_title(&mut self, id: WindowId) {
        if let Some(m) = self.desktop.get_mut(id) {
            m.title = current_title(&m.window);
        }
    }

    /// The focused window of `monitor`'s shown workspace if it is a fullscreen game.
    pub fn fullscreen_game_on(&self, monitor: usize) -> Option<&Managed> {
        let focused = self.desktop.desk.monitors.get(monitor)?.workspaces.current().focused?;
        let m = self.desktop.get(focused)?;
        (m.fullscreen && m.placed && self.is_game(m.app_id.as_deref(), m.surface().as_ref(), m.parent)).then_some(m)
    }

    /// A game is shown fullscreen on some monitor: no idle lock or blanking, and the bar holds back.
    pub fn game_shown(&self) -> bool {
        (0..self.desktop.desk.monitors.len()).any(|monitor| self.fullscreen_game_on(monitor).is_some())
    }

    /// A window that shows video must stay opaque (and unblurred, undimmed): a `video` rule decides, otherwise
    /// the client says so with the `video` content type or by holding an idle inhibitor on the window
    /// (players do while playing). Browsers inhibit through the portal, which names no window: they need a rule.
    pub(crate) fn is_video(&self, m: &Managed) -> bool {
        if let Some(rule) = splice_config::video(&self.config.rules, m.subject()) {
            return rule;
        }
        let Some(surface) = m.surface() else { return false };
        shows_video(&surface) || self.idle_inhibitors.keys().any(|inhibitor| root_surface(inhibitor) == surface)
    }

    /// Games (and their dialogs) are recognized by app id prefix, as Windows programs (under Wine's
    /// Wayland driver the app id is the executable's name, `worldofwarships64.exe`, not `steam_app_*`),
    /// or by the `game` content type they give their surface (`wp-content-type-v1`, e.g. SDL3).
    pub(crate) fn is_game(&self, app_id: Option<&str>, surface: Option<&WlSurface>, parent: Option<WindowId>) -> bool {
        let prefixes = &self.config.game_app_id_prefixes;
        let matches = |id: Option<&str>, surface: Option<&WlSurface>| {
            id.is_some_and(|id| prefixes.iter().any(|p| id.starts_with(p)) || is_windows_program(id)) || surface.is_some_and(shows_game)
        };
        if matches(app_id, surface) {
            return true;
        }
        let mut current = parent;
        for _ in 0..=self.desktop.windows.len() {
            let Some(m) = current.and_then(|id| self.desktop.get(id)) else { return false };
            if matches(m.app_id.as_deref(), m.surface().as_ref()) {
                return true;
            }
            current = m.parent;
        }
        false
    }

    pub fn remove_window(&mut self, surface: &WlSurface) {
        let Some(id) = self.desktop.by_surface(surface).map(|w| w.id) else { return };
        self.remove_managed(id);
    }

    pub fn remove_x11_window(&mut self, window_id: u32) {
        let Some(id) = self.desktop.by_x11(window_id).map(|w| w.id) else { return };
        self.remove_managed(id);
    }

    /// How `m`, about to be removed, leaves the screen; `None`: at once.
    fn leaving(&self, m: &Managed) -> Option<Leaving> {
        let timings = Timings::of(&self.config.effects);
        m.picture.as_ref()?;
        // Captures leave a window out by its surfaces, not by its picture: one they must not show leaves none.
        if timings.close == 0
            || m.frame.is_none()
            || m.fullscreen
            || m.overlay
            || self.overview.is_some()
            || self.blocks_capture(m)
            || m.page_offset != 0
        {
            return None;
        }
        let monitor = self.monitor_of_window(m)?;
        let above = self.space.elements().rev().take_while(|window| **window != m.window);
        Some(Leaving {
            since: Instant::now(),
            output: self.outputs.get(monitor)?.output.clone(),
            workspace: self.desktop.desk.monitors.get(monitor)?.workspaces.current().number,
            focused: self.desktop.focused() == Some(m.id),
            above: above.filter_map(|window| self.desktop.windows.iter().find(|w| w.window == *window).map(|w| w.id)).collect(),
            fade: m.fade(timings),
            size: m.drawn_size(timings),
        })
    }

    /// Keep the closed window `m` until it has faded out.
    fn show_leaving(&mut self, mut m: Managed, leaving: Leaving) {
        let (id, output) = (m.id, leaving.output.clone());
        // A timer and not the next frame takes it away: a frame on another monitor could do so before this one has
        // drawn itself without the window.
        let over = Duration::from_millis(u64::from(Timings::of(&self.config.effects).close));
        let timer = self.loop_handle.insert_source(Timer::from_duration(over), move |_, _, state: &mut State| {
            state.desktop.closing.retain(|m| m.id != id);
            state.queue_redraw_output(&output);
            TimeoutAction::Drop
        });
        match timer {
            Ok(_) => {
                m.leaving = Some(leaving);
                self.desktop.closing.push(m);
            }
            Err(error) => tracing::warn!("cannot animate a closed window: {}", error.error),
        }
    }

    fn remove_managed(&mut self, id: WindowId) {
        self.remember_floating(id);
        // A dynamic cast of this window shows nothing from now on.
        let shown = self.desktop.get(id).and_then(|m| m.foreign.as_ref()).map(|h| h.identifier());
        if shown.is_some_and(|id| self.cast_target == splice_ipc::CastTarget::Window(id)) {
            self.set_cast_target(splice_ipc::CastTarget::Nothing);
        }
        let leaving = self.desktop.get(id).and_then(|m| self.leaving(m));
        if let Some(managed) = self.desktop.get(id) {
            self.space.unmap_elem(&managed.window);
        }
        self.desktop.desk.remove_window(&id);
        self.desktop.scratchpad.remove(&id);
        if self.desktop.scratchpad.windows.is_empty() {
            self.desktop.scratchpad_visible = false;
        }
        if let Some(handle) = self.desktop.get(id).and_then(|m| m.foreign.clone()) {
            self.image_capture_window_closed(&handle);
            handle.send_closed();
            self.foreign_toplevels.remove_toplevel(&handle);
        }
        if let Some(index) = self.desktop.windows.iter().position(|w| w.id == id) {
            let closed = self.desktop.windows.remove(index);
            if let Some(leaving) = leaving {
                self.show_leaving(closed, leaving);
            }
        }
        // Dialogs of a closed window lose their parent but stay where they are.
        for w in &mut self.desktop.windows {
            if w.parent == Some(id) {
                w.parent = None;
            }
        }
        if self.desktop.drag.as_ref().is_some_and(|d| d.id == id) {
            self.desktop.drag = None;
        }
        self.desktop.desk.prune();
        self.refresh();
    }

    /// Recompute the layout and push it to the clients, then sync keyboard focus.
    pub fn refresh(&mut self) {
        self.carry_sticky();
        self.sync_monitor_areas();
        self.apply_layout();
        // An edge marker that comes or goes narrows or widens the usable area: lay out once more, and only once,
        // so a layout that would flip a marker back cannot loop (it settles with the next refresh).
        if self.update_edges() {
            self.apply_layout();
        }
        self.sync_focus();
        self.refresh_pointer_focus();
        self.update_fractional_scales();
        self.update_idle_inhibition();
        self.ipc_dirty = true;
        self.queue_redraw_all();
    }

    fn apply_layout(&mut self) {
        let scratch_monitor = self.scratchpad_monitor();
        let timings = Timings::of(&self.config.effects);
        let urgent_color = self.config.appearance.urgent_border.0.0;
        let capture_color = self.config.appearance.capture_border.0.0;
        let captured: Vec<WindowId> = self.desktop.windows.iter().filter(|m| self.window_captured(&m.window)).map(|m| m.id).collect();
        let monitors: Vec<(WindowId, Option<usize>)> = self.desktop.windows.iter().map(|m| (m.id, self.monitor_of_window(m))).collect();
        let d = &mut self.desktop;
        if d.desk.monitors.is_empty() {
            return;
        }
        let infos: Vec<_> = d.windows.iter().filter(|m| m.placed && !m.awaiting_size).map(Managed::info).collect();
        let mut placements: Vec<Placement<WindowId>> = Vec::new();
        // Windows on hidden workspaces get their size as well: they are ready when their workspace is
        // shown (no resize on the switch) and look right in the overview.
        let mut hidden: Vec<Placement<WindowId>> = Vec::new();
        for monitor in &mut d.desk.monitors {
            let (usable, area) = (monitor.usable, monitor.area);
            placements.extend(arrange(monitor.workspaces.current_mut(), &infos, usable, area, &d.appearance));
            let current = monitor.workspaces.current().number;
            let others: Vec<usize> = monitor.workspaces.numbers().filter(|n| *n != current).collect();
            for number in others {
                if let Some(workspace) = monitor.workspaces.get_mut(number) {
                    hidden.extend(arrange(workspace, &infos, usable, area, &d.appearance));
                }
            }
        }
        if d.scratchpad_visible
            && let Some(monitor) = d.desk.monitors.get(scratch_monitor)
        {
            placements.extend(
                d.scratchpad
                    .windows
                    .iter()
                    .filter_map(|id| infos.iter().find(|i| i.id == *id))
                    .map(|info| place_floating(info, monitor.usable, &d.appearance)),
            );
        }

        let visible: Vec<_> = placements.iter().map(|p| p.id).collect();
        // The overview zooms into the workspace picked in it.
        let slide = timings.workspace > 0 && self.overview.is_none();
        let outputs: Vec<Output> = self.outputs.iter().map(|e| e.output.clone()).collect();
        d.turn_pages(&self.space, &outputs, &visible, slide, timings);
        for m in &mut d.windows {
            if !visible.contains(&m.id) {
                self.space.unmap_elem(&m.window);
                m.frame = None;
                m.picture = None;
            }
        }
        let active = d.appearance.active_border.0;
        let inactive = d.appearance.inactive_border.0;
        let focused = d.focused();
        // While the pointer drags or resizes a window, windows follow it at once: a spring would lag behind it.
        let dragging = d.drag.is_some();
        // X11 windows are configured with their place on the screen, so only shown ones are.
        for p in &hidden {
            if let Some(toplevel) = d.windows.iter().find(|w| w.id == p.id).and_then(|m| m.window.toplevel()) {
                configure_toplevel(toplevel, p);
            }
        }
        for p in placements {
            let Some(m) = d.windows.iter_mut().find(|w| w.id == p.id) else { continue };
            if let Some(rect) = p.floating_rect {
                m.floating_rect = Some(rect);
            }
            if let Some(toplevel) = m.window.toplevel() {
                configure_toplevel(toplevel, &p);
            } else if let Some(x11) = m.window.x11_surface() {
                // X11 windows know their position on the (global) screen.
                let target = Rectangle::new((p.content.x, p.content.y).into(), (p.content.width, p.content.height).into());
                if x11.last_configure() != target {
                    let _ = x11.configure(target);
                }
                if x11.is_fullscreen() != p.fullscreen {
                    let _ = x11.set_fullscreen(p.fullscreen);
                }
            }
            // Mapping in paint order keeps floating windows above tiled ones.
            self.space.map_element(m.window.clone(), (p.content.x, p.content.y), false);
            m.shown_fullscreen = p.fullscreen;
            let old_place = m.frame.map(|(f, _)| (f.x, f.y));
            let monitor = monitors.iter().find(|(id, _)| *id == m.id).and_then(|(_, monitor)| *monitor);
            m.frame = Some((
                Rect {
                    x: p.content.x - p.border,
                    y: p.content.y - p.border,
                    width: p.content.width + 2 * p.border,
                    height: p.content.height + 2 * p.border,
                },
                p.border,
            ));
            // Animations: spring to the new place on the same monitor, grow in when new, fade in when shown again (or
            // move in with the workspace).
            if matches!(m.page, Page::Departing { .. }) {
                m.page = Page::Still;
            }
            let new_place = (p.content.x - p.border, p.content.y - p.border);
            if self.config.effects.animation_ms == 0 || p.fullscreen {
                m.slide = None;
                m.appearing = None;
                m.picture = None;
            } else {
                match old_place {
                    Some(old) if old != new_place && m.last_monitor == monitor && !dragging => {
                        // From where it is now and as fast as it moves now, so a new place on the way does not jerk it.
                        let (offset, velocity) = m.slide.map_or_else(Default::default, |slide| slide.now(timings.slide));
                        m.slide = Some(Slide {
                            offset: (f64::from(old.0 - new_place.0) + offset.0, f64::from(old.1 - new_place.1) + offset.1),
                            velocity,
                            since: Instant::now(),
                        });
                    }
                    Some(_) => {}
                    None if matches!(m.page, Page::Arriving) => {
                        m.slide = None;
                        m.appearing = None;
                    }
                    None if m.last_monitor.is_none() || matches!(m.appearing, Some(Appearing::Waiting)) => {
                        m.appearing = Some(Appearing::Waiting);
                    }
                    None => m.appearing = Some(Appearing::Returning(Instant::now())),
                }
            }
            m.last_monitor = monitor;
            if focused == Some(m.id) {
                m.urgent = false;
            }
            // A shared window says so whether it has the focus or not.
            let color = if captured.contains(&m.id) {
                capture_color
            } else if focused == Some(m.id) {
                active
            } else if m.urgent {
                urgent_color
            } else {
                inactive
            };
            m.border_color = color;
        }
    }

    /// Tell each window the scale of the output it is on (`wp_fractional_scale_v1`).
    fn update_fractional_scales(&self) {
        for m in self.desktop.windows.iter().filter(|m| m.placed) {
            let monitor = self.desktop.desk.locate(&m.id).map_or_else(|| self.scratchpad_monitor(), |(i, _)| i);
            let scale = self.outputs.get(monitor).map_or(1.0, |e| e.output.current_scale().fractional_scale());
            m.window.with_surfaces(|_, states| {
                with_fractional_scale(states, |fs| fs.set_preferred_scale(scale));
            });
        }
    }

    pub(crate) fn sync_focus(&mut self) {
        if self.session_lock.is_active() {
            let surface = self.active_lock_surface().map(|l| l.wl_surface().clone());
            self.set_keyboard_focus(surface);
            return;
        }
        // A launcher, lock prompt or the shell's power menu holds the keyboard; windows look unfocused meanwhile.
        let layer = self.keyboard_layer();
        let shell = self.shell_takes_keyboard();
        let focused = self.desktop.focused().filter(|_| layer.is_none() && !shell);
        // A window that minimized itself while it had no focus is restored as soon as it gets the focus back.
        if let Some(id) = focused {
            self.restore_minimized(id);
        }
        for m in &self.desktop.windows {
            let changed = m.window.set_activated(Some(m.id) == focused);
            if changed && let Some(toplevel) = m.window.toplevel() {
                toplevel.send_pending_configure();
            }
        }
        let surface = layer.clone().filter(|_| !shell).or_else(|| focused.and_then(|id| self.desktop.get(id)).and_then(|m| m.surface()));
        // X11 clients also need the X11 input focus; a wl_surface focus alone leaves Wine and
        // Proton games without keyboard input.
        let x11 = focused.and_then(|id| self.desktop.get(id)).and_then(|m| m.window.x11_surface().cloned());
        if x11 != self.x11_focus {
            if let Some(old) = self.x11_focus.take()
                && x11.is_none()
            {
                old.set_x11_input_focus(false);
            }
            if let Some(new) = &x11 {
                new.set_x11_input_focus(true);
            }
            self.x11_focus = x11;
        }
        self.set_keyboard_focus(surface);
    }

    /// Tell an X11 window that minimized itself that it is restored. Returns whether it was minimized.
    pub fn restore_minimized(&mut self, id: WindowId) -> bool {
        let Some(m) = self.desktop.get_mut(id).filter(|m| m.minimized) else { return false };
        m.minimized = false;
        if let Some(x11) = m.window.x11_surface() {
            let _ = x11.set_hidden(false);
        }
        true
    }

    /// The monitor a window is shown on: the scratchpad's follows the pointer, others their workspace's. A closed
    /// one stays where it was while the same workspace is shown there.
    pub fn monitor_of_window(&self, m: &Managed) -> Option<usize> {
        if let Some(leaving) = &m.leaving {
            let monitor = self.outputs.iter().position(|e| e.output == leaving.output)?;
            let shown = self.desktop.desk.monitors.get(monitor)?.workspaces.current().number;
            return (shown == leaving.workspace).then_some(monitor);
        }
        if self.desktop.in_scratchpad(m.id) {
            self.desktop.scratchpad_visible.then(|| self.scratchpad_monitor())
        } else {
            self.desktop.desk.locate(&m.id).map(|(monitor, _)| monitor)
        }
    }

    /// Compile the effect shaders on first use; `false` if they are unavailable.
    pub fn ensure_effect_shaders(&mut self, renderer: &mut smithay::backend::renderer::gles::GlesRenderer) -> bool {
        if self.effect_shaders.is_none() && !self.effect_shaders_failed {
            match crate::effects::compile(renderer) {
                Ok(shaders) => self.effect_shaders = Some(shaders),
                Err(error) => {
                    tracing::warn!("effect shaders failed to compile, corners stay square: {error}");
                    self.effect_shaders_failed = true;
                }
            }
        }
        self.effect_shaders.is_some()
    }

    /// Borders of the windows on `output`, each with its window: four strips, or one rounded ring
    /// when `[effects] corner_radius` is set.
    pub fn border_elements(
        &mut self,
        renderer: &mut smithay::backend::renderer::gles::GlesRenderer,
        output: &Output,
    ) -> Vec<(WindowId, crate::render::OutputElement)> {
        use crate::render::OutputElement;
        let Some(geo) = self.space.output_geometry(output) else { return Vec::new() };
        let scale = output.current_scale().fractional_scale();
        let Some(this_monitor) = self.outputs.iter().position(|e| &e.output == output) else { return Vec::new() };
        let radius = self.config.effects.corner_radius;
        let timings = Timings::of(&self.config.effects);
        let corners = crate::effects::Corners::of(self.config.appearance.style);
        let rounded = radius > 0 && self.ensure_effect_shaders(renderer);
        let ring_shader = self.effect_shaders.as_ref().map(|s| s.ring.clone());
        let focused = self.desktop.focused();
        let monitors: Vec<Option<usize>> = self.desktop.drawn().rev().map(|m| self.monitor_of_window(m)).collect();
        // Nothing may show beyond the edge of the output it belongs to.
        let visible_area = Rectangle::<i32, Physical>::from_size(geo.size.to_physical_precise_round(scale));
        let mut elements = Vec::new();
        for (m, monitor) in self.desktop.windows.iter_mut().chain(&mut self.desktop.closing).rev().zip(monitors) {
            if monitor != Some(this_monitor) {
                continue;
            }
            let Some((frame, b)) = m.drawn_frame(timings).filter(|(_, b)| *b > 0) else { continue };
            let fade = m.fade(timings);
            let visible = frame.x < geo.loc.x + geo.size.w
                && frame.x + frame.width > geo.loc.x
                && frame.y < geo.loc.y + geo.size.h
                && frame.y + frame.height > geo.loc.y;
            if !visible {
                continue;
            }
            if let (true, false, Some(shader)) = (rounded, m.fullscreen, &ring_shader) {
                // The cyberdeck's brackets lie outside the frame, in room the element reaches into.
                let pad = corners.frame_pad(b);
                let area = Rectangle::<i32, Logical>::new(
                    (frame.x - geo.loc.x - pad, frame.y - geo.loc.y - pad).into(),
                    (frame.width + 2 * pad, frame.height + 2 * pad).into(),
                );
                let (border, radius) = ((f64::from(b) * scale) as f32, (f64::from(radius) * scale) as f32);
                let [r, g, bl, a] = m.border_color;
                let color = [r, g, bl, a * fade];
                // The brackets mark the focused window alone.
                let brackets = m.looks_focused(focused);
                let key = (area, (border * 64.0) as i32, (radius * 64.0) as i32, color, corners, brackets);
                let uniforms = || crate::effects::ring_uniforms(color, border, radius, corners, brackets, scale as f32);
                match &mut m.ring {
                    Some((_, old)) if *old == key => {}
                    Some((element, old)) => {
                        element.resize(area, None);
                        element.update_uniforms(uniforms());
                        *old = key;
                    }
                    None => {
                        let element = PixelShaderElement::new(shader.clone(), area, None, 1.0, uniforms(), Kind::Unspecified);
                        m.ring = Some((element, key));
                    }
                }
                if let Some((element, _)) = &m.ring
                    && let Some(cropped) = CropRenderElement::from_element(element.clone(), scale, m.visible_area(visible_area, scale))
                {
                    elements.push((m.id, OutputElement::from(cropped)));
                }
                continue;
            }
            let origins = [
                (frame.x, frame.y),
                (frame.x, frame.y + frame.height - b),
                (frame.x, frame.y + b),
                (frame.x + frame.width - b, frame.y + b),
            ];
            let sizes = [(frame.width, b), (frame.width, b), (b, frame.height - 2 * b), (b, frame.height - 2 * b)];
            let visible_area = m.visible_area(visible_area, scale);
            for ((buffer, size), (x, y)) in m.borders.iter_mut().zip(sizes).zip(origins) {
                buffer.update(size, m.border_color);
                let local = (((x - geo.loc.x) as f64 * scale).round() as i32, ((y - geo.loc.y) as f64 * scale).round() as i32);
                let element = SolidColorRenderElement::from_buffer(buffer, local, scale, fade, Kind::Unspecified);
                if let Some(cropped) = CropRenderElement::from_element(element, scale, visible_area) {
                    elements.push((m.id, OutputElement::from(cropped)));
                }
            }
        }
        elements
    }

    /// Soft shadows around the windows on `output` (behind all windows), when `[effects] shadow` is set.
    pub fn shadow_elements(
        &mut self,
        renderer: &mut smithay::backend::renderer::gles::GlesRenderer,
        output: &Output,
    ) -> Vec<crate::render::OutputElement> {
        use crate::render::OutputElement;
        let spread_logical = self.config.effects.shadow;
        if spread_logical <= 0 || !self.ensure_effect_shaders(renderer) {
            return Vec::new();
        }
        let Some(shader) = self.effect_shaders.as_ref().map(|s| s.shadow.clone()) else { return Vec::new() };
        let Some(geo) = self.space.output_geometry(output) else { return Vec::new() };
        let Some(this_monitor) = self.outputs.iter().position(|e| &e.output == output) else { return Vec::new() };
        let scale = output.current_scale().fractional_scale();
        let (radius_logical, timings) = (self.config.effects.corner_radius, Timings::of(&self.config.effects));
        let corners = crate::effects::Corners::of(self.config.appearance.style);
        let focused = self.desktop.focused();
        let monitors: Vec<Option<usize>> = self.desktop.drawn().rev().map(|m| self.monitor_of_window(m)).collect();
        let visible_area = Rectangle::<i32, Physical>::from_size(geo.size.to_physical_precise_round(scale));
        let mut elements = Vec::new();
        for (m, monitor) in self.desktop.windows.iter_mut().chain(&mut self.desktop.closing).rev().zip(monitors) {
            if monitor != Some(this_monitor) || m.fullscreen || m.overlay {
                continue;
            }
            let Some((frame, b)) = m.drawn_frame(timings) else { continue };
            let area = Rectangle::<i32, Logical>::new(
                (frame.x - geo.loc.x - spread_logical, frame.y - geo.loc.y - spread_logical).into(),
                (frame.width + 2 * spread_logical, frame.height + 2 * spread_logical).into(),
            );
            let spread = (f64::from(spread_logical) * scale) as f32;
            let radius = if radius_logical > 0 {
                corners.outer((f64::from(radius_logical) * scale) as f32, (f64::from(b) * scale) as f32)
            } else {
                0.0
            };
            // The cyberdeck's glow takes the window's border color, around the focused window alone.
            let (tint, level) = match corners {
                crate::effects::Corners::Round => ([0.0; 3], 0.5),
                crate::effects::Corners::Chamfer if m.looks_focused(focused) => {
                    let [r, g, bl, _] = m.border_color;
                    ([r, g, bl], 0.6)
                }
                crate::effects::Corners::Chamfer => continue,
            };
            let strength = level * m.fade(timings);
            let key = (area, (spread * 64.0) as i32, (radius * 64.0) as i32, [strength, tint[0], tint[1], tint[2]], corners);
            match &mut m.shadow {
                Some((_, old)) if *old == key => {}
                Some((element, old)) => {
                    element.resize(area, None);
                    element.update_uniforms(crate::effects::shadow_uniforms(spread, radius, strength, tint, corners));
                    *old = key;
                }
                None => {
                    let element = PixelShaderElement::new(
                        shader.clone(),
                        area,
                        None,
                        1.0,
                        crate::effects::shadow_uniforms(spread, radius, strength, tint, corners),
                        Kind::Unspecified,
                    );
                    m.shadow = Some((element, key));
                }
            }
            if let Some((element, _)) = &m.shadow
                && let Some(cropped) = CropRenderElement::from_element(element.clone(), scale, m.visible_area(visible_area, scale))
            {
                elements.push(OutputElement::from(cropped));
            }
        }
        elements
    }

    /// New windows whose client has drawn by now start to grow in. Asked for with every frame: a first picture
    /// redraws the output however it came about (an X11 window's may be there before the window knows its surface).
    pub fn open_windows(&mut self) {
        for m in self.desktop.windows.iter_mut().filter(|m| m.frame.is_some()) {
            if matches!(m.appearing, Some(Appearing::Waiting)) && m.has_picture() {
                m.appearing = Some(Appearing::Opening(Instant::now()));
            }
        }
    }

    /// Something on `output` is still animating: keep redrawing it. Only it: a redraw for nothing would hold back
    /// a game on another monitor.
    pub fn animations_active(&self, output: &Output) -> bool {
        let ms = self.config.effects.animation_ms;
        let timings = Timings::of(&self.config.effects);
        let monitor = self.outputs.iter().position(|e| &e.output == output);
        ms > 0
            && (self.desktop.drawn().any(|m| m.animating(timings) && monitor.is_some() && self.monitor_of_window(m) == monitor)
                || self.desktop.turning(output)
                || self.overview.as_ref().is_some_and(|o| o.animating(ms))
                || self.wallpaper_fading())
    }

    pub fn focus_window(&mut self, id: WindowId) {
        let d = &mut self.desktop;
        if d.focused() == Some(id) {
            return;
        }
        if d.scratchpad_visible && d.in_scratchpad(id) {
            d.scratchpad.focused = Some(id);
            d.focus_scratch = true;
        } else if let Some((monitor, _)) = d.desk.locate(&id)
            && d.desk.monitors[monitor].workspaces.focus(&id)
        {
            d.focused_monitor = monitor;
            d.focus_scratch = false;
        } else {
            return;
        }
        self.refresh();
    }

    /// Bring `id` to the front wherever it is: its workspace is shown (the pointer moves along to its monitor,
    /// as with the workspace keys), a window kept in the scratchpad shows it, and it takes the focus.
    pub fn show_window(&mut self, id: WindowId) {
        if self.desktop.in_scratchpad(id) {
            let d = &mut self.desktop;
            d.scratchpad_visible = true;
            d.scratchpad.focused = Some(id);
            d.focus_scratch = true;
            self.refresh();
            return;
        }
        let Some((monitor, number)) = self.desktop.desk.locate(&id) else { return };
        if self.desktop.desk.monitors[monitor].workspaces.active != number {
            self.select_workspace_on(monitor, number);
        } else if self.pointer_monitor() != Some(monitor) {
            self.warp_to_monitor(monitor);
        }
        self.focus_window(id);
    }

    /// The next of the placed windows `matches` picks, after the focused one if that is one of them: pressed
    /// again, a key goes through all of them.
    pub fn next_window_where(&self, matches: impl Fn(&Managed) -> bool) -> Option<WindowId> {
        let candidates: Vec<WindowId> = self.desktop.windows.iter().filter(|m| m.placed && matches(m)).map(|m| m.id).collect();
        let after = self.desktop.focused().and_then(|focused| candidates.iter().position(|id| *id == focused));
        after.map_or(candidates.first(), |index| candidates.get((index + 1) % candidates.len())).copied()
    }

    pub fn toggle_floating(&mut self) {
        let Some(id) = self.desktop.focused() else { return };
        let area = self.desktop.monitor_area_of(id);
        if let Some(m) = self.desktop.get_mut(id) {
            if !m.floating
                && let (Some((frame, _)), Some(area)) = (m.frame, area)
            {
                // Start floating where the window currently is (relative to its monitor).
                m.floating_rect = Some(Rect { x: frame.x - area.x, y: frame.y - area.y, ..frame });
            }
            m.floating = !m.floating;
            m.fullscreen = false;
            // Tiled again, it belongs to one workspace.
            m.sticky &= m.floating;
        }
        self.refresh();
    }

    /// Keep the focused window on every workspace of its monitor, or stop; a tiled window floats first.
    pub fn toggle_sticky(&mut self) {
        let Some(id) = self.desktop.focused().filter(|id| !self.desktop.in_scratchpad(*id)) else { return };
        if self.desktop.get(id).is_some_and(|m| !m.floating) {
            self.toggle_floating();
        }
        if let Some(m) = self.desktop.get_mut(id) {
            m.sticky = !m.sticky;
        }
        self.refresh();
    }

    /// Bring sticky windows onto the workspace their monitor shows now, however it came to show it.
    fn carry_sticky(&mut self) {
        let d = &mut self.desktop;
        let mut moved = false;
        for id in d.windows.iter().filter(|m| m.sticky && m.placed).map(|m| m.id) {
            if let Some((monitor, _)) = d.desk.locate(&id) {
                moved |= d.desk.monitors[monitor].workspaces.carry_to_active(&id);
            }
        }
        // The workspace it left may be an extra that is empty now.
        if moved {
            d.desk.prune();
        }
    }

    pub fn set_fullscreen(&mut self, id: WindowId, fullscreen: bool) {
        // An overlay covers its monitor already; as fullscreen it would vanish whenever it lost the focus.
        if self.desktop.get(id).is_some_and(|m| m.overlay) {
            return;
        }
        if let Some(m) = self.desktop.get_mut(id) {
            m.fullscreen = fullscreen;
        }
        if fullscreen && let Some((monitor, _)) = self.desktop.desk.locate(&id) {
            self.desktop.desk.monitors[monitor].workspaces.focus(&id);
        }
        self.refresh();
    }

    pub fn toggle_fullscreen(&mut self) {
        if let Some(id) = self.desktop.focused() {
            let now = self.desktop.get(id).is_some_and(|m| m.fullscreen);
            self.set_fullscreen(id, !now);
        }
    }

    /// Grow or shrink the focused column by a fraction of the viewport width.
    pub fn resize_column(&mut self, permille: i32) {
        let Some(id) = self.desktop.focused() else { return };
        let Some(area) = self.desktop.monitor_area_of(id) else { return };
        let viewport = self.desktop.appearance.viewport(area);
        let Some(m) = self.desktop.get_mut(id) else { return };
        if m.floating {
            return;
        }
        let current = m.frame.map(|(f, _)| f.width).unwrap_or(viewport.width / 2);
        m.tiled_width = Some((current + viewport.width * permille / 1000).clamp(100, viewport.width.max(100)));
        self.refresh();
    }

    pub fn begin_drag(&mut self, kind: DragKind, button: u32) {
        let under = self.window_at(self.pointer_location).map(|(w, _)| w);
        let Some(m) = self.desktop.windows.iter().find(|m| under.as_ref() == Some(&m.window)) else {
            return;
        };
        let (id, floating) = (m.id, m.floating);
        let Some((frame, _)) = m.frame else { return };
        // Dragging moves floating windows; resizing also works on tiled columns.
        if !floating && matches!(kind, DragKind::Move) {
            return;
        }
        let area = self.desktop.monitor_area_of(id).unwrap_or(frame);
        // Floating rects are relative to the monitor's work area.
        let relative = Rect { x: frame.x - area.x, y: frame.y - area.y, ..frame };
        let start_rect = m.floating_rect.unwrap_or(relative);
        self.desktop.drag = Some(Drag { id, button, kind, start: self.pointer_location, start_rect, start_width: frame.width });
        self.focus_window(id);
    }

    pub fn update_drag(&mut self) {
        let Some(drag) = &self.desktop.drag else { return };
        let dx = (self.pointer_location.x - drag.start.x) as i32;
        let dy = (self.pointer_location.y - drag.start.y) as i32;
        let (id, kind, start_rect, start_width) = (drag.id, drag.kind, drag.start_rect, drag.start_width);
        let Some(area) = self.desktop.monitor_area_of(id) else { return };
        let viewport_width = self.desktop.appearance.viewport(area).width;
        let Some(m) = self.desktop.get_mut(id) else { return };
        if m.floating {
            m.floating_rect = Some(start_rect.dragged(kind, dx, dy, area.width, area.height));
        } else if let DragKind::Resize(Edges { right: true, .. }) = kind {
            m.tiled_width = Some((start_width + dx).clamp(100, viewport_width.max(100)));
        }
        self.refresh();
    }

    pub fn end_drag(&mut self) {
        if let Some(drag) = self.desktop.drag.take() {
            self.remember_floating(drag.id);
        }
    }

    pub fn focus_step(&mut self, direction: isize) {
        if let Some(monitor) = self.desktop.desk.monitors.get_mut(self.desktop.focused_monitor) {
            monitor.workspaces.navigate(direction, false);
        }
        self.desktop.focus_scratch = false;
        self.refresh();
    }

    pub fn move_column(&mut self, direction: isize) {
        let floating: Vec<_> = self.desktop.windows.iter().filter(|w| w.floating).map(|w| w.id).collect();
        if let Some(monitor) = self.desktop.desk.monitors.get_mut(self.desktop.focused_monitor) {
            monitor.workspaces.navigate_matching(direction, true, |id| !floating.contains(id));
        }
        self.refresh();
    }

    pub fn toggle_scratchpad(&mut self) {
        let d = &mut self.desktop;
        if d.scratchpad.windows.is_empty() {
            return;
        }
        d.scratchpad_visible = !d.scratchpad_visible;
        d.focus_scratch = d.scratchpad_visible;
        self.refresh();
    }

    pub fn move_to_scratchpad(&mut self) {
        let Some(id) = self.desktop.focused() else { return };
        if self.desktop.in_scratchpad(id) {
            self.take_from_scratchpad(id);
            let d = &mut self.desktop;
            if let Some(monitor) = d.desk.monitors.get_mut(d.focused_monitor) {
                monitor.workspaces.add(id);
            }
        } else {
            self.put_in_scratchpad(id, true);
        }
        self.refresh();
    }

    /// Take `id` out of the scratchpad, floating or not as before it went in; the caller gives it a workspace.
    pub fn take_from_scratchpad(&mut self, id: WindowId) {
        let d = &mut self.desktop;
        d.scratchpad.remove(&id);
        if d.scratchpad.windows.is_empty() {
            d.scratchpad_visible = false;
        }
        d.focus_scratch &= d.scratchpad_visible;
        if let Some(m) = d.get_mut(id) {
            m.floating = m.scratchpad_floating.take().unwrap_or(true);
            m.floating_rect = None;
        }
    }

    /// Move `id` from its workspace into the scratchpad, shown (and focused) or kept out of sight.
    pub fn put_in_scratchpad(&mut self, id: WindowId, show: bool) {
        let d = &mut self.desktop;
        d.desk.remove_window(&id);
        d.desk.prune();
        d.scratchpad.windows.push(id);
        d.scratchpad.focused = Some(id);
        if show {
            d.scratchpad_visible = true;
            d.focus_scratch = true;
        }
        if let Some(m) = d.get_mut(id) {
            m.scratchpad_floating = Some(m.floating);
            m.floating = true;
            m.fullscreen = false;
        }
    }
}

/// Send a toplevel its size, fullscreen and tiled state from the layout (nothing when they are unchanged).
fn configure_toplevel(toplevel: &smithay::wayland::shell::xdg::ToplevelSurface, p: &Placement<WindowId>) {
    // Tiled columns have no floating rect. Without the tiled states clients such as foot shrink to whole
    // character cells and leave a gap at the right and bottom edge.
    let tiled = !p.fullscreen && p.floating_rect.is_none();
    toplevel.with_pending_state(|s| {
        s.size = Some((p.content.width, p.content.height).into());
        if p.fullscreen {
            s.states.set(xdg_toplevel::State::Fullscreen);
        } else {
            s.states.unset(xdg_toplevel::State::Fullscreen);
        }
        for state in [
            xdg_toplevel::State::TiledLeft,
            xdg_toplevel::State::TiledRight,
            xdg_toplevel::State::TiledTop,
            xdg_toplevel::State::TiledBottom,
        ] {
            if tiled {
                s.states.set(state);
            } else {
                s.states.unset(state);
            }
        }
    });
    toplevel.send_pending_configure();
}

/// The title the client last set (`None` while it has none).
fn current_title(window: &Window) -> Option<String> {
    let title = match window.x11_surface() {
        Some(x11) => x11.title(),
        None => window.toplevel().and_then(|toplevel| {
            with_states(toplevel.wl_surface(), |states| {
                states.data_map.get::<XdgToplevelSurfaceData>().and_then(|data| data.lock().ok()?.title.clone())
            })
        })?,
    };
    (!title.is_empty()).then_some(title)
}

/// The client marks what `surface` shows as a game (`wp-content-type-v1`).
fn shows_game(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        *states.cached_state.get::<ContentTypeSurfaceCachedState>().current().content_type() == wp_content_type_v1::Type::Game
    })
}

/// The client marks `surface` or one of its subsurfaces as video (`wp-content-type-v1`); players draw
/// the picture on a subsurface, so the whole tree counts.
fn shows_video(surface: &WlSurface) -> bool {
    let mut video = false;
    with_surface_tree_downward(
        surface,
        (),
        |_, _, ()| TraversalAction::DoChildren(()),
        |_, states, ()| {
            video |=
                *states.cached_state.get::<ContentTypeSurfaceCachedState>().current().content_type() == wp_content_type_v1::Type::Video;
        },
        |_, _, ()| true,
    );
    video
}

/// The toplevel surface `surface` is a (sub)surface of.
fn root_surface(surface: &WlSurface) -> WlSurface {
    let mut root = surface.clone();
    while let Some(parent) = get_parent(&root) {
        root = parent;
    }
    root
}

/// Wine's Wayland driver names its windows after the executable (`Game.exe`).
fn is_windows_program(app_id: &str) -> bool {
    app_id.len() > 4 && app_id.get(app_id.len() - 4..).is_some_and(|ext| ext.eq_ignore_ascii_case(".exe"))
}

#[cfg(test)]
mod tests {
    use super::{Rect, Slide, is_windows_program, shrunk, spring};
    use std::time::{Duration, Instant};

    #[test]
    fn the_spring_runs_a_little_past_its_place_and_rests_there() {
        assert_eq!(spring(100.0, 0.0, 0.0), (100.0, 0.0));
        assert_eq!(spring(100.0, 0.0, 1.0), (0.0, 0.0));
        let way: Vec<f64> = (0..=1000).map(|i| spring(100.0, 0.0, f64::from(i) / 1000.0).0).collect();
        let furthest = way.iter().copied().fold(f64::MAX, f64::min);
        assert!((-5.0..-3.0).contains(&furthest), "{furthest}");
        // No jump at the end, not even across a wide monitor, and nowhere on the way.
        assert!(way[999].abs() < 0.02, "{}", way[999]);
        assert!(way.windows(2).all(|w| (w[0] - w[1]).abs() < 1.0));
        // The velocity is the way's slope.
        let (before, after) = (spring(100.0, 30.0, 0.3).0, spring(100.0, 30.0, 0.3001).0);
        assert!((spring(100.0, 30.0, 0.3).1 - (after - before) / 0.0001).abs() < 1.0);
    }

    #[test]
    fn a_new_place_on_the_way_does_not_jerk_the_window() {
        let since = Instant::now() - Duration::from_millis(80);
        let first = Slide { offset: (400.0, 0.0), velocity: (0.0, 0.0), since };
        let (offset, velocity) = first.now(1000);
        assert!(offset.0 < 400.0 && velocity.0 < 0.0);
        let second = Slide { offset, velocity, since: Instant::now() };
        let (next_offset, next_velocity) = second.now(1000);
        assert!((next_offset.0 - offset.0).abs() < 5.0 && (next_velocity.0 - velocity.0).abs() < 50.0);
        // Without a duration it is there at once.
        assert_eq!(first.now(0), ((0.0, 0.0), (0.0, 0.0)));
    }

    #[test]
    fn a_growing_window_keeps_its_middle() {
        let place = Rect { x: 10, y: 20, width: 1001, height: 600 };
        assert_eq!(shrunk(place, 1.0), place);
        assert_eq!(shrunk(place, 0.9), Rect { x: 60, y: 50, width: 901, height: 540 });
    }

    #[test]
    fn windows_programs_by_executable_name() {
        assert!(is_windows_program("worldofwarships64.exe"));
        assert!(is_windows_program("Game.EXE"));
        assert!(!is_windows_program(".exe"));
        assert!(!is_windows_program("firefox"));
        assert!(!is_windows_program("org.example.exe-viewer"));
        assert!(!is_windows_program("spiel.exé"));
    }
}
