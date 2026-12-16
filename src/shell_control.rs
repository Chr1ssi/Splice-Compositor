//! The command center's own parts in the built-in shell: its pages, the night light (gammastep keeps the warm
//! screen as long as it runs, always or following the sun; the choice is kept across logins in
//! `$XDG_STATE_HOME/splice/night-light`), the wallpaper's particles and glitches (`wallpaper_effects`), the local
//! IPv4 addresses
//! (asked of `ip` every five seconds while the command center is open) and copying one
//! of them, what its clicks do, and the way to the settings app.
use std::time::Duration;

use smithay::reexports::calloop::{
    channel,
    timer::{TimeoutAction, Timer},
};
use splice_config::Particles;
use splice_shell_protocol::{Bluetooth, Command};
use splice_ui::{
    bar::Panel,
    control::{AdapterView, ControlModel, ControlPage, ControlTarget, DeviceBusy, DeviceView, NightLight},
};

use crate::State;

/// The settings editor (`splice-settings`), found on `PATH` like the other helpers.
const SETTINGS: &str = "splice-settings";
/// How long "Kopiert" stands instead of the address.
const COPIED: Duration = Duration::from_millis(1500);
const ADDRESSES_EVERY: Duration = Duration::from_secs(5);
/// The particles of the command center's buttons, in their order (`ControlModel::particles`).
const PARTICLES: [Particles; 4] = [Particles::None, Particles::Dust, Particles::Rain, Particles::Snow];

#[derive(Default)]
pub struct Control {
    pub night_light: NightLight,
    /// The running gammastep and which start it was (an exit of an earlier one is no failure).
    gammastep: Option<u32>,
    starts: u64,
    /// Device and address, as `ip` said last.
    addresses: Vec<(String, String)>,
    copied: Option<String>,
    copies: u64,
    /// Tells the address timer of this opening of the command center apart from earlier ones.
    asking: u64,
}

fn night_light_file() -> Option<std::path::PathBuf> {
    Some(splice_config::state_dir()?.join("night-light"))
}

/// The saved night light: "off", "on" or "auto" (following the sun). Before there were modes the file held "1"
/// and "0", and "1" followed the sun whenever `located` (a `night_light.location` is set).
pub fn parse_night_light(text: &str, located: bool) -> NightLight {
    match text.trim() {
        "on" => NightLight::On,
        "auto" => NightLight::Sun,
        "1" if located => NightLight::Sun,
        "1" => NightLight::On,
        _ => NightLight::Off,
    }
}

fn night_light_token(mode: NightLight) -> &'static str {
    match mode {
        NightLight::Off => "off",
        NightLight::On => "on",
        NightLight::Sun => "auto",
    }
}

/// What a click on the night light tile switches to: off, on, following the sun (only with a location), off.
pub fn next_night_light(mode: NightLight, located: bool) -> NightLight {
    match mode {
        NightLight::Off => NightLight::On,
        NightLight::On if located => NightLight::Sun,
        NightLight::On | NightLight::Sun => NightLight::Off,
    }
}

/// `ip -4 -o addr show scope global`: "2: eno1    inet 192.168.178.56/24 brd … scope global …".
pub fn parse_addresses(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            (fields.len() > 3 && fields[2] == "inet")
                .then(|| (fields[1].to_owned(), fields[3].split('/').next().unwrap_or_default().to_owned()))
        })
        .collect()
}

impl State {
    /// The night light as chosen last.
    pub fn night_light_restore(&mut self) {
        let located = self.config.night_light.location.is_some();
        let text = night_light_file().and_then(|file| std::fs::read_to_string(file).ok()).unwrap_or_default();
        let chosen = parse_night_light(&text, located);
        if chosen != NightLight::Off {
            self.shell.control.night_light = chosen;
            self.gammastep_start();
        }
    }

    /// The night light tile: switch, and keep the choice for the next login.
    fn night_light_set(&mut self, mode: NightLight) {
        self.shell.control.night_light = mode;
        if let Some(file) = night_light_file() {
            let written = file
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&file, format!("{}\n", night_light_token(mode))));
            if let Err(error) = written {
                tracing::warn!("night light: cannot keep the choice in {}: {error}", file.display());
            }
        }
        if mode == NightLight::Off {
            self.gammastep_stop();
        } else {
            self.gammastep_start();
        }
        self.shell_changed();
    }

    pub fn gammastep_start(&mut self) {
        self.gammastep_stop();
        let control = &mut self.shell.control;
        control.starts += 1;
        let start = control.starts;
        let mut command = std::process::Command::new("gammastep");
        command.args(["-m", "wayland"]).env("WAYLAND_DISPLAY", &self.socket_name);
        match (self.shell.control.night_light, &self.config.night_light.location) {
            // Follows the sun: neutral by day, warm by night, fading at dusk and dawn.
            (NightLight::Sun, Some(location)) => command.args(["-l", location, "-t", "6500:4000"]),
            // One-shot mode keeps running on Wayland: the warm ramp lasts as long as the process. Also for a saved
            // "auto" whose location was taken out of the config (the choice stays saved).
            _ => command.args(["-O", "4000"]),
        };
        crate::shell_services::end_with_parent(&mut command);
        let (sender, ended) = channel::channel();
        let watched = self.loop_handle.insert_source(ended, move |event, _, state: &mut State| {
            let control = &mut state.shell.control;
            if let channel::Event::Msg(code) = event
                && control.starts == start
                && control.night_light != NightLight::Off
            {
                // Not switched off: it failed (no gamma control). The saved choice stays for the next login.
                tracing::warn!("night light: gammastep exited with {code}");
                control.night_light = NightLight::Off;
                control.gammastep = None;
                state.shell_changed();
            }
        });
        let started = watched.is_ok().then(|| command.spawn());
        match started {
            Some(Ok(mut child)) => {
                self.shell.control.gammastep = Some(child.id());
                std::thread::spawn(move || {
                    let code = child.wait().map_or(-1, |status| status.code().unwrap_or(-1));
                    let _ = sender.send(code);
                });
            }
            Some(Err(error)) => {
                tracing::warn!("night light: cannot start gammastep: {error}");
                self.shell.control.night_light = NightLight::Off;
            }
            None => self.shell.control.night_light = NightLight::Off,
        }
    }

    fn gammastep_stop(&mut self) {
        let control = &mut self.shell.control;
        // A later start (or none) makes this one's end expected.
        control.starts += 1;
        if let Some(pid) = control.gammastep.take().and_then(|pid| i32::try_from(pid).ok()) {
            // SAFETY: a plain signal to the child this process started.
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
    }

    /// The command center opened: ask for the addresses now and every few seconds while it is open.
    pub fn addresses_follow(&mut self) {
        let control = &mut self.shell.control;
        control.asking += 1;
        let asking = control.asking;
        let (sender, answers) = channel::channel();
        let answered = self.loop_handle.insert_source(answers, |event, _, state: &mut State| {
            if let channel::Event::Msg(addresses) = event
                && addresses != state.shell.control.addresses
            {
                // Unchanged addresses keep their rows.
                state.shell.control.addresses = addresses;
                state.shell_changed();
            }
        });
        if let Err(error) = answered {
            return tracing::warn!("cannot follow the addresses: {}", error.error);
        }
        let ask = move || {
            let sender = sender.clone();
            std::thread::spawn(move || {
                let output = std::process::Command::new("ip").args(["-4", "-o", "addr", "show", "scope", "global"]).output();
                match output {
                    Ok(output) => {
                        let _ = sender.send(parse_addresses(&String::from_utf8_lossy(&output.stdout)));
                    }
                    Err(error) => tracing::warn!("cannot ask ip for the addresses: {error}"),
                }
            });
        };
        ask();
        let timer = self.loop_handle.insert_source(Timer::from_duration(ADDRESSES_EVERY), move |_, _, state: &mut State| {
            let open = state.shell.panel.as_ref().is_some_and(|p| p.kind == Panel::Control);
            if state.shell.control.asking != asking || !open {
                return TimeoutAction::Drop;
            }
            ask();
            TimeoutAction::ToDuration(ADDRESSES_EVERY)
        });
        if let Err(error) = timer {
            tracing::warn!("cannot follow the addresses: {}", error.error);
        }
    }

    fn address_copy(&mut self, address: String) {
        let mut command = std::process::Command::new("wl-copy");
        command.arg(&address).env("WAYLAND_DISPLAY", &self.socket_name);
        match command.spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
            }
            Err(error) => return tracing::warn!("cannot copy the address: {error}"),
        }
        let control = &mut self.shell.control;
        control.copied = Some(address);
        control.copies += 1;
        let copy = control.copies;
        let reset = self.loop_handle.insert_source(Timer::from_duration(COPIED), move |_, _, state: &mut State| {
            if state.shell.control.copies == copy {
                state.shell.control.copied = None;
                state.shell_changed();
            }
            TimeoutAction::Drop
        });
        if let Err(error) = reset {
            tracing::warn!("cannot time the copy note: {}", error.error);
        }
        self.shell_changed();
    }

    pub fn control_clicked(&mut self, target: ControlTarget) {
        let bluetooth = self.shell.services.status.bluetooth.clone();
        match target {
            ControlTarget::Bluetooth => {
                if let Some(adapter) = bluetooth {
                    self.services_send(Command::BluetoothPower { on: !adapter.powered });
                }
            }
            ControlTarget::NightLight => {
                let located = self.config.night_light.location.is_some();
                self.night_light_set(next_night_light(self.shell.control.night_light, located));
            }
            ControlTarget::Page(page) => self.control_page_set(page),
            ControlTarget::Back => self.control_page_set(ControlPage::Main),
            ControlTarget::Glitch(index) => self.wallpaper_glitch_choose(index),
            ControlTarget::Particles(index) => {
                if let Some(&particles) = PARTICLES.get(index) {
                    self.wallpaper_particles_choose(particles);
                }
            }
            ControlTarget::Address(index) => {
                if let Some((_, address)) = self.shell.control.addresses.get(index).cloned() {
                    self.address_copy(address);
                }
            }
            ControlTarget::Search => {
                if let Some(adapter) = bluetooth {
                    self.services_send(Command::BluetoothDiscover { on: !adapter.discovering });
                }
            }
            ControlTarget::Device(index) => {
                let Some(device) = bluetooth.as_ref().and_then(|b| b.listed().get(index).map(|d| (*d).clone())) else { return };
                let path = device.path;
                // A device paired from here should reconnect by itself later: the services trust it first.
                let command = if device.connected {
                    Command::DeviceDisconnect { path }
                } else if device.paired {
                    Command::DeviceConnect { path }
                } else {
                    Command::DevicePair { path }
                };
                self.services_send(command);
            }
            ControlTarget::DeviceRow(_) => {}
            ControlTarget::Settings => {
                self.spawn_command(&[SETTINGS.to_owned()]);
                // The app's window takes the keyboard, which closes the panel anyway.
                self.panel_close();
            }
        }
    }

    pub fn control_model(&self, page: ControlPage) -> ControlModel {
        let adapter = self.shell.services.status.bluetooth.as_ref().map(adapter_view);
        let control = &self.shell.control;
        let particles = self.wallpaper_particles_shown().and_then(|shown| PARTICLES.iter().position(|&p| p == shown));
        ControlModel {
            page,
            adapter,
            night_light: control.night_light,
            particles,
            glitch: self.wallpaper_glitch_shown(),
            addresses: control.addresses.clone(),
            copied: control.copied.clone(),
        }
    }
}

fn adapter_view(bluetooth: &Bluetooth) -> AdapterView {
    let devices = bluetooth
        .listed()
        .into_iter()
        .map(|d| DeviceView {
            name: d.name.clone(),
            paired: d.paired,
            connected: d.connected,
            battery: d.battery,
            busy: d.busy.map(|busy| match busy {
                splice_shell_protocol::Busy::Pairing => DeviceBusy::Pairing,
                splice_shell_protocol::Busy::Connecting => DeviceBusy::Connecting,
                splice_shell_protocol::Busy::Disconnecting => DeviceBusy::Disconnecting,
            }),
        })
        .collect();
    AdapterView { powered: bluetooth.powered, discovering: bluetooth.discovering, devices }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_night_light_keeps_following_the_sun_after_the_modes_came() {
        use super::{NightLight, next_night_light, parse_night_light};
        // "1" from before the modes followed the sun when a location was set.
        assert_eq!(parse_night_light("1\n", true), NightLight::Sun);
        assert_eq!(parse_night_light("1\n", false), NightLight::On);
        assert_eq!(parse_night_light("0\n", true), NightLight::Off);
        assert_eq!(parse_night_light("on\n", true), NightLight::On);
        assert_eq!(parse_night_light("auto\n", false), NightLight::Sun);
        assert_eq!(parse_night_light("", true), NightLight::Off);
        // Without a location the tile skips the sun.
        assert_eq!(next_night_light(NightLight::Off, true), NightLight::On);
        assert_eq!(next_night_light(NightLight::On, true), NightLight::Sun);
        assert_eq!(next_night_light(NightLight::Sun, true), NightLight::Off);
        assert_eq!(next_night_light(NightLight::On, false), NightLight::Off);
    }

    #[test]
    fn addresses_come_from_ip() {
        let text = "2: eno1    inet 192.168.178.56/24 brd 192.168.178.255 scope global dynamic eno1\\       valid_lft 1sec\n\
                    3: wlan0    inet 10.0.0.2/8 scope global wlan0\n";
        assert_eq!(super::parse_addresses(text), [("eno1".into(), "192.168.178.56".into()), ("wlan0".into(), "10.0.0.2".into())]);
        assert!(super::parse_addresses("").is_empty());
    }
}
