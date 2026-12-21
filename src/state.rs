use std::{any::Any, collections::HashMap, ffi::OsString, sync::Arc, time::Instant};

use crate::{cursor::CursorAssets, desktop::Desktop, monitors::OutputEntry, screencopy::PendingCopy, session::SessionLock, udev::UdevData};
use smithay::{
    backend::session::libseat::LibSeatSession,
    desktop::{PopupManager, Space, Window},
    input::{Seat, SeatState, keyboard::XkbConfig, pointer::CursorImageStatus},
    output::Output,
    reexports::{
        calloop::{
            EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction,
            generic::Generic,
            timer::{TimeoutAction, Timer},
        },
        wayland_protocols_wlr::output_power_management::v1::server::zwlr_output_power_v1::ZwlrOutputPowerV1,
        wayland_server::{
            Display, DisplayHandle,
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::wl_surface::WlSurface,
        },
    },
    utils::{Logical, Point},
    wayland::{
        commit_timing::CommitTimingManagerState,
        compositor::{CompositorClientState, CompositorState},
        content_type::ContentTypeState,
        cursor_shape::CursorShapeManagerState,
        dmabuf::{DmabufGlobal, DmabufState},
        drm_syncobj::DrmSyncobjState,
        fifo::FifoManagerState,
        fractional_scale::FractionalScaleManagerState,
        idle_inhibit::IdleInhibitManagerState,
        idle_notify::IdleNotifierState,
        output::OutputManagerState,
        pointer_constraints::PointerConstraintsState,
        presentation::PresentationState,
        relative_pointer::RelativePointerManagerState,
        selection::data_device::DataDeviceState,
        selection::{primary_selection::PrimarySelectionState, wlr_data_control::DataControlState},
        session_lock::SessionLockManagerState,
        shell::xdg::decoration::XdgDecorationState,
        shell::{wlr_layer::WlrLayerShellState, xdg::XdgShellState},
        shm::ShmState,
        socket::ListeningSocketSource,
        viewporter::ViewporterState,
        xwayland_shell::XWaylandShellState,
    },
    xwayland::{X11Surface, X11Wm},
};
use splice_config::{Binding, Config, Modifiers};

pub struct State {
    pub start_time: Instant,
    pub socket_name: OsString,
    pub display_handle: DisplayHandle,
    pub loop_signal: LoopSignal,

    pub space: Space<Window>,
    pub popups: PopupManager,

    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub shm_state: ShmState,
    pub output_manager_state: OutputManagerState,
    pub seat_state: SeatState<State>,
    pub data_device_state: DataDeviceState,

    pub seat: Seat<State>,
    pub pointer_location: Point<f64, Logical>,
    pub gamma: crate::gamma::GammaOwners,
    pub gamma_global: Option<smithay::reexports::wayland_server::backend::GlobalId>,
    pub shortcuts_inhibit: smithay::wayland::keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitState,
    pub activation_state: smithay::wayland::xdg_activation::XdgActivationState,
    /// `xdg-foreign`: a portal dialog (the file chooser) becomes the dialog of the app that opened it.
    pub xdg_foreign_state: smithay::wayland::xdg_foreign::XdgForeignState,
    pub selecting: Option<crate::screenshot::Selecting>,
    pub picking: Option<crate::color_picker::Picking>,
    pub overview: Option<crate::overview::Overview>,
    pub pending_shots: Vec<crate::screenshot::PendingShot>,
    /// Shaders for rounded corners, compiled when first needed.
    pub effect_shaders: Option<crate::effects::Shaders>,
    pub effect_shaders_failed: bool,
    pub blur: std::collections::HashMap<String, crate::blur::BlurCache>,
    pub blur_programs: Option<crate::blur::Programs>,
    pub blur_failed: bool,
    pub wallpaper: crate::wallpaper::Wallpaper,
    pub wallpaper_effects: crate::wallpaper_effects::WallpaperEffects,
    pub foreign_toplevels: smithay::wayland::foreign_toplevel_list::ForeignToplevelListState,
    pub image_capture: crate::image_capture::ImageCaptureState,
    pub output_management: crate::output_management::OutputManagement,
    /// The output the cursor was last drawn on, so it is erased there when it moves away.
    pub cursor_output: Option<Output>,

    pub desktop: Desktop,
    pub outputs: Vec<OutputEntry>,
    pub next_output_id: u32,

    pub config: Config,
    pub cursor_status: CursorImageStatus,
    pub cursor_assets: CursorAssets,
    /// Present with the hardware backend.
    pub udev: Option<UdevData>,
    pub session: Option<LibSeatSession>,
    pub dmabuf_state: DmabufState,
    pub data_control_state: DataControlState,
    pub layer_shell_state: WlrLayerShellState,
    /// Screen capture requests waiting for their output's next frame.
    pub pending_copies: Vec<PendingCopy>,
    pub xwayland_shell_state: XWaylandShellState,
    pub xwm: Option<X11Wm>,
    /// The X11 window that currently has the X11 input focus.
    pub x11_focus: Option<X11Surface>,
    /// Display number of Xwayland, once started.
    pub xdisplay: Option<u32>,
    /// The running Xwayland's event source; removing it frees its display for the next one.
    pub xwayland: Option<smithay::reexports::calloop::RegistrationToken>,
    /// Menus, tooltips and other X11 windows that position themselves.
    pub override_redirect: Vec<Window>,
    pub lock_manager_state: SessionLockManagerState,
    pub session_lock: SessionLock,
    pub idle_notifier_state: IdleNotifierState<State>,
    /// Input arrived in this event loop iteration; idle clients hear of it once at its end
    /// (`notify_input_activity`), not once per event (a mouse sends up to thousands per second).
    pub input_activity: bool,
    /// Surfaces that ask the desktop not to go idle (video players), with the number of live
    /// inhibitor objects on each: a client may replace an inhibitor by creating the new one first.
    pub idle_inhibitors: HashMap<WlSurface, usize>,
    pub output_power_objects: Vec<(Output, ZwlrOutputPowerV1)>,
    /// Layer surface the user clicked and that accepts keyboard input.
    pub layer_focus: Option<WlSurface>,
    pub primary_selection_state: PrimarySelectionState,
    pub syncobj_state: Option<DrmSyncobjState>,
    pub presentation_state: Option<PresentationState>,
    pub loop_handle: LoopHandle<'static, State>,
    /// Protocol globals that only need to stay alive.
    _protocols: Vec<Box<dyn Any>>,
    /// Surface under the pointer, for pointer constraints.
    pub pointer_focus_surface: Option<WlSurface>,
    pub dmabuf_global: Option<DmabufGlobal>,
    pub ipc: Option<crate::ipc::Ipc>,
    /// The desktop changed since the last broadcast to bar clients.
    pub ipc_dirty: bool,
    /// What dynamic screen casts show, and the bar-socket clients (the portal's streams) that follow it.
    pub cast_target: splice_ipc::CastTarget,
    pub cast_followers: std::collections::HashSet<u64>,
    /// Followers that have not been told the current target yet (sent by `ipc_flush`).
    pub cast_unsent: Vec<u64>,
    /// When wlr-screencopy last copied a frame (see `State::capturing`).
    pub last_screencopy: Option<Instant>,
    /// Where each app's floating window was last (see `floating_memory`).
    pub floating_memory: HashMap<String, splice_layout::Rect>,
    /// Why the configuration file could not be loaded (the running configuration stays), for the bar.
    pub config_error: Option<String>,
    /// Bar-socket clients keeping the session from going idle (`inhibit-idle`) until they disconnect.
    pub ipc_idle_inhibitors: std::collections::HashSet<u64>,
    /// Key bindings after the nested-modifier remapping.
    pub bindings: Vec<Binding>,
    pub pointer_modifiers: Modifiers,
    /// Keys whose press the compositor kept for itself; their release is not the client's either.
    pub suppressed_keys: Vec<smithay::input::keyboard::Keycode>,
    /// Buttons whose press went to a client; only their releases do too.
    pub client_buttons: Vec<u32>,
    /// While nested, Super belongs to the host, so bindings use Alt instead.
    pub remap_super: bool,
    /// The built-in shell (bar, power menu, notices) when `builtin_shell` is on.
    pub shell: crate::shell::Shell,
}

#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
    /// Program name of the client (from `/proc/<pid>/comm`), for the log.
    pub name: std::sync::OnceLock<String>,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}

    fn disconnected(&self, _client_id: ClientId, reason: DisconnectReason) {
        let name = self.name.get().map_or("?", String::as_str);
        match reason {
            DisconnectReason::ConnectionClosed => tracing::debug!("client {name} disconnected"),
            // A protocol error means the compositor kicked the client out: that is worth a warning.
            DisconnectReason::ProtocolError(error) => tracing::warn!(
                "client {name} was disconnected for a protocol error: {} (object {}@{}, code {})",
                error.message,
                error.object_interface,
                error.object_id,
                error.code
            ),
        }
    }
}

impl State {
    pub fn new(event_loop: &mut EventLoop<'static, State>, display: Display<State>, config: Config, remap_super: bool) -> Self {
        let dh = display.handle();
        let loop_handle = event_loop.handle();

        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&dh, "seat0");
        let xkb = XkbConfig {
            layout: &config.keyboard.layout,
            variant: &config.keyboard.variant,
            options: (!config.keyboard.options.is_empty()).then(|| config.keyboard.options.clone()),
            ..Default::default()
        };
        // The config file does not check names against xkb: a typo in them must not stop the session.
        let keyboard_error = match seat.add_keyboard(xkb, config.input.repeat_delay, config.input.repeat_rate) {
            Ok(_) => None,
            Err(error) => {
                let default = splice_config::KeyboardConfig::default();
                let error = format!("{}; using layout {:?}", keymap_error(&config.keyboard, &error), default.layout);
                tracing::error!("{error}");
                let xkb = XkbConfig { layout: &default.layout, ..Default::default() };
                seat.add_keyboard(xkb, config.input.repeat_delay, config.input.repeat_rate).expect("keyboard with the default keymap");
                Some(error)
            }
        };
        seat.add_pointer();

        let socket = ListeningSocketSource::new_auto().expect("wayland socket");
        let socket_name = socket.socket_name().to_os_string();
        loop_handle
            .insert_source(socket, |stream, _, state: &mut State| {
                let data = Arc::new(ClientState::default());
                // Fails when the connection cannot be registered (e.g. out of file descriptors):
                // refuse this client instead of taking the session down.
                let client = match state.display_handle.insert_client(stream, data.clone()) {
                    Ok(client) => client,
                    Err(error) => {
                        tracing::warn!("cannot accept a Wayland client: {error}");
                        return;
                    }
                };
                let name = client
                    .get_credentials(&state.display_handle)
                    .ok()
                    .map(|c| {
                        let comm = std::fs::read_to_string(format!("/proc/{}/comm", c.pid)).unwrap_or_default();
                        format!("{} (pid {})", comm.trim(), c.pid)
                    })
                    .unwrap_or_else(|| "unknown".into());
                tracing::debug!("client {name} connected");
                let _ = data.name.set(name);
            })
            .expect("socket source");

        loop_handle
            .insert_source(Generic::new(display, Interest::READ, Mode::Level), |_, display, state| {
                // SAFETY: the display is never dropped while the source is alive.
                if let Err(error) = unsafe { display.get_mut().dispatch_clients(state) } {
                    // Not a client's error (that ends the client): the display itself cannot be read any
                    // more, so no request would ever arrive again. End the session in order.
                    tracing::error!("cannot read the Wayland display: {error}; ending the session");
                    state.loop_signal.stop();
                }
                Ok(PostAction::Continue)
            })
            .expect("display source");

        // Hidden surfaces get their throttled frame callbacks even while no output redraws.
        loop_handle
            .insert_source(Timer::from_duration(crate::layers::HIDDEN_FRAME_TIMER), |_, _, state: &mut State| {
                state.send_overdue_frames();
                TimeoutAction::ToDuration(crate::layers::HIDDEN_FRAME_TIMER)
            })
            .expect("frame callback timer");

        let desktop = Desktop::new(config.workspace_outputs.clone(), config.gaming_output.clone(), config.appearance.layout());
        let primary_selection_state = PrimarySelectionState::new::<State>(&dh);
        let mut state = Self {
            start_time: Instant::now(),
            socket_name,
            display_handle: dh.clone(),
            loop_signal: event_loop.get_signal(),
            space: Space::default(),
            popups: PopupManager::default(),
            compositor_state: CompositorState::new::<State>(&dh),
            xdg_shell_state: XdgShellState::new::<State>(&dh),
            shm_state: ShmState::new::<State>(&dh, vec![]),
            output_manager_state: OutputManagerState::new_with_xdg_output::<State>(&dh),
            seat_state,
            data_device_state: DataDeviceState::new::<State>(&dh),
            seat,
            pointer_location: (0.0, 0.0).into(),
            gamma: Default::default(),
            gamma_global: None,
            shortcuts_inhibit: smithay::wayland::keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitState::new::<State>(&dh),
            activation_state: smithay::wayland::xdg_activation::XdgActivationState::new::<State>(&dh),
            xdg_foreign_state: smithay::wayland::xdg_foreign::XdgForeignState::new::<State>(&dh),
            selecting: None,
            picking: None,
            overview: None,
            pending_shots: Vec::new(),
            effect_shaders: None,
            effect_shaders_failed: false,
            blur: Default::default(),
            blur_programs: None,
            blur_failed: false,
            wallpaper: crate::wallpaper::Wallpaper::new(&loop_handle, &config),
            wallpaper_effects: crate::wallpaper_effects::WallpaperEffects::new(
                crate::wallpaper_effects::load_chosen(),
                crate::wallpaper_effects::load_glitch_chosen(),
            ),
            foreign_toplevels: smithay::wayland::foreign_toplevel_list::ForeignToplevelListState::new::<State>(&dh),
            image_capture: Default::default(),
            output_management: Default::default(),
            cursor_output: None,
            desktop,
            outputs: Vec::new(),
            next_output_id: 1,
            bindings: Vec::new(),
            cursor_status: CursorImageStatus::default_named(),
            cursor_assets: CursorAssets::new(),
            udev: None,
            session: None,
            dmabuf_state: DmabufState::new(),
            // Clipboard managers and wl-copy/wl-paste use this; SPLICE_NO_DATA_CONTROL=1 hides it
            // so the plain focus-based clipboard path can be tested.
            data_control_state: DataControlState::new::<State, _>(&dh, Some(&primary_selection_state), |_| {
                std::env::var_os("SPLICE_NO_DATA_CONTROL").is_none()
            }),
            layer_shell_state: WlrLayerShellState::new::<State>(&dh),
            pending_copies: Vec::new(),
            xwayland_shell_state: XWaylandShellState::new::<State>(&dh),
            xwm: None,
            x11_focus: None,
            xdisplay: None,
            xwayland: None,
            override_redirect: Vec::new(),
            lock_manager_state: SessionLockManagerState::new::<State, _>(&dh, |_| true),
            session_lock: SessionLock::new(),
            idle_notifier_state: IdleNotifierState::new(&dh, loop_handle.clone()),
            input_activity: false,
            idle_inhibitors: HashMap::new(),
            output_power_objects: Vec::new(),
            layer_focus: None,
            primary_selection_state,
            syncobj_state: None,
            presentation_state: None,
            loop_handle: loop_handle.clone(),
            _protocols: vec![
                Box::new(ViewporterState::new::<State>(&dh)),
                Box::new(FractionalScaleManagerState::new::<State>(&dh)),
                Box::new(CursorShapeManagerState::new::<State>(&dh)),
                Box::new(ContentTypeState::new::<State>(&dh)),
                Box::new(FifoManagerState::new::<State>(&dh)),
                Box::new(CommitTimingManagerState::new::<State>(&dh)),
                Box::new(RelativePointerManagerState::new::<State>(&dh)),
                Box::new(PointerConstraintsState::new::<State>(&dh)),
                Box::new(XdgDecorationState::new::<State>(&dh)),
                Box::new(IdleInhibitManagerState::new::<State>(&dh)),
                Box::new(State::create_screencopy_global(&dh)),
                Box::new(State::create_output_power_global(&dh)),
                Box::new(State::create_output_management_global(&dh)),
                Box::new(State::create_image_capture_globals(&dh)),
            ],
            pointer_focus_surface: None,
            dmabuf_global: None,
            ipc: None,
            ipc_dirty: false,
            ipc_idle_inhibitors: Default::default(),
            config_error: keyboard_error,
            floating_memory: crate::floating_memory::load(),
            last_screencopy: None,
            cast_target: Default::default(),
            cast_followers: Default::default(),
            cast_unsent: Vec::new(),
            pointer_modifiers: Modifiers::default(),
            suppressed_keys: Vec::new(),
            client_buttons: Vec::new(),
            remap_super,
            shell: crate::shell::Shell::new(&config),
            config,
        };
        state.install_bindings();
        state.wallpaper_effects_reload();
        state
    }

    /// Derive key bindings from the config; nested, Super is mapped to Alt.
    pub fn install_bindings(&mut self) {
        let remap = |mut m: Modifiers| -> Option<Modifiers> {
            if self.remap_super && m.logo {
                if m.alt {
                    return None;
                }
                m.logo = false;
                m.alt = true;
            }
            Some(m)
        };
        self.bindings = self
            .config
            .keybindings()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|b| Some(Binding { modifiers: remap(b.modifiers)?, ..b }))
            .collect();
        self.pointer_modifiers = remap(self.config.pointer_modifiers().unwrap_or_default()).unwrap_or_default();
    }

    /// Re-read the config file; on error keep the running configuration.
    pub fn reload_config(&mut self) {
        let new = match Config::load() {
            Ok(new) => new,
            Err(error) => {
                tracing::error!("config reload failed: {error}");
                self.config_error = Some(splice_config::one_line(&error.to_string()));
                self.ipc_dirty = true;
                return;
            }
        };
        self.config_error = None;
        self.ipc_dirty = true;
        for note in &new.outdated {
            tracing::warn!("configuration: {note}");
        }
        let xkb = XkbConfig {
            layout: &new.keyboard.layout,
            variant: &new.keyboard.variant,
            options: (!new.keyboard.options.is_empty()).then(|| new.keyboard.options.clone()),
            ..Default::default()
        };
        if let Some(keyboard) = self.seat.get_keyboard()
            && let Err(error) = keyboard.set_xkb_config(self, xkb)
        {
            let error = format!("{}; the previous keymap stays", keymap_error(&new.keyboard, &error));
            tracing::warn!("{error}");
            self.config_error = Some(error);
        }
        // The palette's strength depends on the style: generate the theme again (it reloads the config once done).
        let restyled = self.config.appearance.style != new.appearance.style;
        let relocated = self.config.night_light.location != new.night_light.location;
        // Monitor and session settings and the choice of shell need a restart; everything else applies live.
        let Config { workspace_outputs, gaming_output, idle, vrr, builtin_shell, .. } = std::mem::take(&mut self.config);
        self.config = Config { workspace_outputs, gaming_output, idle, vrr, builtin_shell, ..new };
        self.desktop.appearance = self.config.appearance.layout();
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.change_repeat_info(self.config.input.repeat_rate, self.config.input.repeat_delay);
        }
        if let Some(udev) = &mut self.udev {
            udev.late_margin = crate::udev::late_margin(&self.config.render);
            udev.reset_all_buffers();
            udev.apply_input_config(&self.config.input);
        }
        self.blur_reset();
        self.blur_failed = false;
        self.wallpaper_reload();
        self.wallpaper_effects_reload();
        self.shell_reload_theme();
        self.install_bindings();
        self.refresh();
        if restyled {
            self.regenerate_theme();
        }
        if relocated && self.shell.control.night_light == splice_ui::control::NightLight::Sun {
            self.gammastep_start();
        }
        tracing::info!("configuration reloaded");
    }

    /// Start a program without a shell; the child is reaped in the background.
    pub fn spawn_command(&self, command: &[String]) {
        self.spawn_program(command, None);
    }

    /// `spawn_command` in `directory` (else the compositor's own).
    pub fn spawn_program(&self, command: &[String], directory: Option<&std::path::Path>) {
        let Some((program, args)) = command.split_first() else { return };
        let mut cmd = std::process::Command::new(program);
        cmd.args(args);
        if let Some(directory) = directory {
            cmd.current_dir(directory);
        }
        cmd.env("WAYLAND_DISPLAY", &self.socket_name);
        if let Some(display) = self.x11_display_env() {
            cmd.env("DISPLAY", display);
        }
        Self::spawn_reaped(cmd, &format!("{program:?}"));
    }

    /// Run the login screen (`--greeter`) and stop when it ends, whether it started a session or failed.
    pub fn spawn_greeter(&mut self, command: &str) {
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", command]).env("WAYLAND_DISPLAY", &self.socket_name);
        if let Some(primary) = self.primary_output_name() {
            cmd.env("SPLICE_PRIMARY_OUTPUT", primary);
        }
        let (sender, ended) = calloop::channel::channel();
        let watched = self.loop_handle.insert_source(ended, |event, _, state: &mut State| {
            if let calloop::channel::Event::Msg(status) = event {
                tracing::info!("the login screen ended ({status})");
                state.loop_signal.stop();
            }
        });
        match (watched, cmd.spawn()) {
            (Ok(_), Ok(mut child)) => {
                std::thread::spawn(move || {
                    let status = child.wait().map_or_else(|e| e.to_string(), |s| s.to_string());
                    let _ = sender.send(status);
                });
            }
            (Err(error), _) => {
                tracing::error!("cannot watch the login screen: {}", error.error);
                self.loop_signal.stop();
            }
            (_, Err(error)) => {
                tracing::error!("cannot start the login screen: {error}");
                self.loop_signal.stop();
            }
        }
    }

    pub(crate) fn spawn_reaped(mut cmd: std::process::Command, what: &str) {
        match cmd.spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(error) => tracing::warn!("cannot start {what}: {error}"),
        }
    }
}

/// Why `keyboard`'s keymap is not in use, for the log and the bar.
fn keymap_error(keyboard: &splice_config::KeyboardConfig, error: &smithay::input::keyboard::Error) -> String {
    format!("[keyboard] layout {:?}, variant {:?}, options {:?}: {error}", keyboard.layout, keyboard.variant, keyboard.options)
}
