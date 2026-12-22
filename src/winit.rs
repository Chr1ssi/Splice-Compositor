//! Nested backend for development: renders into a window of the host compositor or X server.
use std::time::Duration;

use smithay::{
    backend::{
        renderer::{damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEvent},
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::calloop::{
        EventLoop,
        timer::{TimeoutAction, Timer},
    },
    utils::{Rectangle, Transform},
};

use crate::State;

fn new_output(name: &str, model: &str, mode: Mode) -> Output {
    let output = Output::new(
        name.to_string(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "Splice".into(),
            model: model.into(),
            serial_number: String::new(),
        },
    );
    output.set_preferred(mode);
    output
}

pub fn init(event_loop: &mut EventLoop<State>, state: &mut State) -> Result<(), Box<dyn std::error::Error>> {
    let (mut backend, winit) = winit::init::<GlesRenderer>()?;
    // The renderer belongs to the window and is only at hand while it redraws.
    state.image_capture.finish_in_redraw = true;

    let mode = Mode { size: backend.window_size(), refresh: 60_000 };
    let output = new_output("winit", "Winit", mode);
    output.change_current_state(Some(mode), Some(Transform::Flipped180), None, Some((0, 0).into()));
    state.add_output(output.clone(), Some((0, 0).into()));

    // Extra outputs without a picture, to exercise multi-monitor logic (workspaces, focus,
    // the bar protocol) without a second screen: SPLICE_VIRTUAL_OUTPUTS=<count>.
    let virtual_count: usize = std::env::var("SPLICE_VIRTUAL_OUTPUTS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    for index in 1..=virtual_count {
        let mode = Mode { size: (1280, 800).into(), refresh: 60_000 };
        let extra = new_output(&format!("virtual-{index}"), "Virtual", mode);
        extra.change_current_state(Some(mode), Some(Transform::Normal), None, None);
        state.add_output(extra, None);
    }
    state.announce_outputs();
    // SPLICE_VIRTUAL_UNPLUG=<seconds>: the last virtual output is unplugged after that time.
    if let Some(seconds) = std::env::var("SPLICE_VIRTUAL_UNPLUG").ok().and_then(|v| v.parse().ok()).filter(|_| virtual_count > 0) {
        event_loop
            .handle()
            .insert_source(Timer::from_duration(Duration::from_secs(seconds)), |_, _, state| {
                if let Some(output) = state.outputs.last().map(|e| e.output.clone()) {
                    state.remove_output(&output);
                }
                TimeoutAction::Drop
            })
            .map_err(|e| e.error)?;
    }

    let mut damage_tracker = OutputDamageTracker::from_output(&output);
    // Says for captures whether the picture changed. The window's own damage does not: a capture renders
    // offscreen, after which the window's buffer age is unknown and the next frame counts as damaged in full. A
    // stream of a still picture would keep itself going that way.
    let mut change_tracker = OutputDamageTracker::from_output(&output);
    let mut last_clear = None;

    event_loop
        .handle()
        .insert_source(winit, move |event, _, state| match event {
            WinitEvent::Resized { size, .. } => {
                output.change_current_state(Some(Mode { size, refresh: 60_000 }), None, None, None);
                state.refresh();
            }
            WinitEvent::Input(event) => state.process_input_event(event, Some(&output)),
            WinitEvent::Redraw => {
                let size = backend.window_size();
                let damage = Rectangle::from_size(size);
                let elements;
                let had_damage;
                {
                    let age = backend.buffer_age().unwrap_or(0);
                    let (renderer, mut framebuffer) = backend.bind().expect("bind");
                    elements = state.output_elements(renderer, &output);
                    let clear = state.clear_color();
                    let result = damage_tracker.render_output(renderer, &mut framebuffer, age, &elements, clear).expect("render");
                    state.update_primary_outputs(&output, &result.states);
                    // Age 1: compared with the frame before.
                    let changed = change_tracker.damage_output(1, &elements).is_ok_and(|(damage, _)| damage.is_some());
                    had_damage = last_clear.replace(clear) != Some(clear) || changed;
                }
                // Under Xvfb, presenting fails now and then (EGL cannot recreate the window surface while the
                // old one exists); the old surface stays usable, so the next frame presents again.
                if let Err(error) = backend.submit(Some(&[damage])) {
                    tracing::warn!("cannot present the nested window: {error}");
                }

                // Captures render offscreen, which must not happen while the window is being drawn.
                if had_damage {
                    state.note_damage(&output);
                }
                state.fulfill_screencopy(backend.renderer(), &output, &elements);
                state.fulfill_image_captures(backend.renderer(), &output, &elements);
                state.fulfill_screenshots(backend.renderer(), &output, &elements);
                state.sample_color(backend.renderer(), &output, &elements);
                let outputs: Vec<_> = state.outputs.iter().map(|e| e.output.clone()).collect();
                let lit: Vec<_> = state.outputs.iter().filter(|e| e.powered).map(|e| e.output.clone()).collect();
                // Virtual outputs have no window of their own, but can still be captured.
                for other in outputs.iter().filter(|o| *o != &output) {
                    if state.pending_copies.iter().any(|p| p.output() == other)
                        || state.has_image_captures_for(other)
                        || state.pending_shots.iter().any(|p| p.output() == other)
                    {
                        let renderer = backend.renderer();
                        let elements = state.output_elements(renderer, other);
                        // Never drawn otherwise, so nothing says whether they changed.
                        state.note_damage(other);
                        state.fulfill_screencopy(renderer, other, &elements);
                        state.fulfill_image_captures(renderer, other, &elements);
                        state.fulfill_screenshots(renderer, other, &elements);
                        state.sample_color(renderer, other, &elements);
                    }
                }
                for other in &outputs {
                    if other == &output {
                        state.send_frames(other);
                    } else {
                        state.send_frames_unpresented(other);
                    }
                }
                for output in &lit {
                    // Outputs without a picture have nothing to hide: count them as showing the lock. One that is
                    // off draws no frame on hardware either.
                    state.note_locked_frame(output);
                }
                backend.window().request_redraw();
            }
            WinitEvent::CloseRequested => state.loop_signal.stop(),
            _ => {}
        })
        .map_err(|e| e.error)?;
    Ok(())
}
