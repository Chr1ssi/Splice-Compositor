//! Animated wallpaper (`[wallpaper_effects]`): particles drifting over it and short glitches.
//!
//! Both are shaders on top of the still wallpaper, so the picture is decoded and uploaded once as
//! before. The particles are one pixel-shader element per output, added onto the wallpaper (alpha 0
//! with the renderer's premultiplied blending). Their clock advances only in their own timer, at a
//! fixed rate, which also queues the redraws: a cursor move or a client commit repaints without
//! moving them, so they never run at an output's full refresh rate. A glitch is a calloop timer that
//! fires at random moments and draws a few frames with the wallpaper through a texture shader;
//! between glitches nothing is redrawn for it.
//!
//! Neither is drawn on an output showing a fullscreen window (games keep direct scanout and their
//! frame pacing) or while the session is locked, and neither feeds the blur (`background_elements`).
//!
//! The particles chosen in the command center are kept per wallpaper file in
//! `$XDG_STATE_HOME/splice/wallpaper-particles` and come before `[[wallpaper_rules]]`; the glitch level chosen
//! there (`wallpaper-glitch`) comes before `wallpaper_effects.glitch`.
use std::{
    collections::HashMap,
    hash::BuildHasher,
    path::PathBuf,
    time::{Duration, Instant},
};

use calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};
use smithay::{
    backend::renderer::{
        element::Kind,
        gles::{GlesPixelProgram, GlesRenderer, GlesTexProgram, Uniform, UniformName, UniformType, element::PixelShaderElement},
    },
    output::Output,
    utils::{Logical, Rectangle},
};
use splice_config::Particles;

use crate::{State, render::OutputElement};

/// How often the particles move.
/// shortcut: a fixed 30 per second, not aligned with any output's vblank; upgrade to per-output vblank-aligned
/// updates if rain looks uneven on the 144 Hz monitor.
const PARTICLE_TICK: Duration = Duration::from_millis(33);
/// Particles repeat after this many seconds (the shader's LOOP); the clock is wrapped to it so the shader's
/// f32 time keeps its precision however long the session runs.
const LOOP_SECONDS: f64 = 120.0;
/// A new glitch picture this often while a glitch runs.
const GLITCH_STEP: Duration = Duration::from_millis(80);

pub struct WallpaperEffects {
    programs: Option<Programs>,
    failed: bool,
    start: Instant,
    /// One element per output (by name): a stable id, so damage tracking sees one element change per tick.
    particles: HashMap<String, PixelShaderElement>,
    tick: Option<RegistrationToken>,
    glitch_timer: Option<RegistrationToken>,
    glitch: Option<Glitch>,
    random: u64,
    /// The particles chosen in the command center, by wallpaper file name.
    chosen: HashMap<String, Particles>,
    /// The glitch level chosen in the command center (an index into `GLITCH_LEVELS`).
    glitch_chosen: Option<usize>,
}

struct Programs {
    particles: GlesPixelProgram,
    glitch: GlesTexProgram,
}

/// A glitch running now, on `outputs`, until `end`.
struct Glitch {
    end: Instant,
    seed: f32,
    outputs: Vec<Output>,
}

impl WallpaperEffects {
    /// `chosen`, `glitch_chosen`: the saved choices (`load_chosen`, `load_glitch_chosen`).
    pub fn new(chosen: HashMap<String, Particles>, glitch_chosen: Option<usize>) -> Self {
        Self {
            programs: None,
            failed: false,
            start: Instant::now(),
            particles: HashMap::new(),
            tick: None,
            glitch_timer: None,
            glitch: None,
            // No rand crate for this: std's per-process random hasher keys are enough to vary the moments.
            random: std::collections::hash_map::RandomState::new().hash_one(0u8),
            chosen,
            glitch_chosen,
        }
    }

    /// A number in [0, 1) (splitmix64).
    fn random(&mut self) -> f64 {
        self.random = self.random.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.random;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Wait until the next glitch: on average from 40 s (`glitch` near 0) down to 3 s (`glitch` = 1), varied.
fn glitch_interval(glitch: f32, random: f64) -> Duration {
    let mean = 40.0 + (3.0 - 40.0) * f64::from(glitch.clamp(0.0, 1.0));
    Duration::from_secs_f64(mean * (0.4 + 1.2 * random))
}

fn particles_name(particles: Particles) -> &'static str {
    match particles {
        Particles::None => "none",
        Particles::Dust => "dust",
        Particles::Rain => "rain",
        Particles::Snow => "snow",
    }
}

fn chosen_path() -> Option<PathBuf> {
    Some(splice_config::state_dir()?.join("wallpaper-particles"))
}

/// One line per wallpaper: `kind file name` (the name last, it may hold spaces). Lines that do not parse are left out.
fn parse_chosen(text: &str) -> HashMap<String, Particles> {
    text.lines()
        .filter_map(|line| {
            let (kind, name) = line.split_once(' ')?;
            let particles =
                [Particles::None, Particles::Dust, Particles::Rain, Particles::Snow].into_iter().find(|p| particles_name(*p) == kind)?;
            (!name.is_empty()).then(|| (name.to_owned(), particles))
        })
        .collect()
}

fn format_chosen(chosen: &HashMap<String, Particles>) -> String {
    let mut entries: Vec<_> = chosen.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    entries.iter().map(|(name, particles)| format!("{} {name}\n", particles_name(**particles))).collect()
}

/// The particles chosen in the command center in earlier sessions.
pub fn load_chosen() -> HashMap<String, Particles> {
    chosen_path().and_then(|path| std::fs::read_to_string(path).ok()).map(|text| parse_chosen(&text)).unwrap_or_default()
}

fn save_chosen(chosen: &HashMap<String, Particles>) {
    save_state(chosen_path(), &format_chosen(chosen), "wallpaper particles");
}

/// The glitch levels of the command center, in the order of its buttons: name in the state file and
/// `wallpaper_effects.glitch` value. "medium" is the value the shipped config used.
pub const GLITCH_LEVELS: [(&str, f32); 4] = [("off", 0.0), ("rare", 0.15), ("medium", 0.4), ("often", 0.85)];

/// The level nearest to `glitch` (what the command center marks for a config value).
fn glitch_level_nearest(glitch: f32) -> usize {
    (0..GLITCH_LEVELS.len())
        .min_by(|&a, &b| (GLITCH_LEVELS[a].1 - glitch).abs().total_cmp(&(GLITCH_LEVELS[b].1 - glitch).abs()))
        .unwrap_or(0)
}

fn glitch_path() -> Option<PathBuf> {
    Some(splice_config::state_dir()?.join("wallpaper-glitch"))
}

fn parse_glitch(text: &str) -> Option<usize> {
    GLITCH_LEVELS.iter().position(|(name, _)| *name == text.trim())
}

/// The glitch level chosen in the command center in an earlier session.
pub fn load_glitch_chosen() -> Option<usize> {
    parse_glitch(&std::fs::read_to_string(glitch_path()?).ok()?)
}

/// Write `text` to `path` beside it first and rename it over, so a crash never leaves half a file.
fn save_state(path: Option<PathBuf>, text: &str, what: &str) {
    let Some(path) = path else { return };
    let partial = path.with_extension("new");
    let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&partial, text));
    if let Err(error) = written.and_then(|()| std::fs::rename(&partial, &path)) {
        tracing::warn!("cannot keep the {what} in {}: {error}", path.display());
    }
}

/// How the shader tells the particles apart.
fn kind_uniform(particles: Particles) -> f32 {
    match particles {
        Particles::None | Particles::Dust => 0.0,
        Particles::Rain => 1.0,
        Particles::Snow => 2.0,
    }
}

const PRECISION: &str = "
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
";

const HASH: &str = "
float hash(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}
";

/// Particles in desktop coordinates (`origin`: the output's place on the desktop), so they run on across
/// monitors. Positions repeat every `rows` cells along the fall axis and a layer moves a whole number of those
/// periods per loop, so the pattern is the same at time 0 and LOOP. The color goes out with alpha 0: added
/// onto what is below.
fn particle_shader() -> String {
    format!(
        "{PRECISION}
uniform vec2 size;
uniform float alpha;
varying vec2 v_coords;
uniform vec2 origin;
uniform float time;
uniform float kind;
uniform float strength;
uniform float px;
uniform vec3 accent;
const float LOOP = {LOOP_SECONDS:.1};
const float TAU = 6.2831853;
{HASH}
float particle_layer(vec2 d, float layer) {{
    float cs;
    float laps;
    float density;
    float period;
    vec2 p = d;
    if (kind > 1.5) {{
        cs = 90.0 + 70.0 * layer;
        laps = -(2.0 + 2.0 * layer);
        density = 0.55;
        period = 2700.0;
    }} else if (kind > 0.5) {{
        float a = 0.18;
        p = vec2(p.x * cos(a) - p.y * sin(a), p.x * sin(a) + p.y * cos(a));
        cs = 42.0 + 33.0 * layer;
        laps = -(30.0 + 8.0 * layer);
        density = 0.18;
        period = 3200.0;
    }} else {{
        cs = 70.0 + 55.0 * layer;
        laps = 1.0 + layer;
        density = 0.28;
        period = 2700.0;
    }}
    float rows = ceil(period / cs);
    p.y += sign(laps) * fract(abs(laps) * time / LOOP) * rows * cs;
    vec2 cell = floor(p / cs);
    vec2 f = fract(p / cs);
    vec2 key = vec2(cell.x + layer * 97.0, mod(cell.y, rows));
    float on = step(1.0 - density, hash(key));
    vec2 at = vec2(hash(key + 3.1), hash(key + 7.7));
    vec2 off = (f - at) * cs;
    if (kind > 1.5) {{
        off.x += sin(TAU * time / LOOP * (6.0 + 3.0 * layer) + at.y * TAU) * cs * 0.22;
        float r = max(1.4 + 1.6 * at.x + 1.3 * layer, 1.2 * px);
        return on * smoothstep(r, r * 0.25, length(off)) * (0.45 + 0.2 * layer);
    }}
    if (kind > 0.5) {{
        float len = 26.0 + 30.0 * layer;
        float w = max(0.8, 0.9 * px);
        float m = smoothstep(w, 0.0, abs(off.x)) * smoothstep(len, 0.0, abs(off.y)) * smoothstep(1.5, 0.0, off.y);
        return on * m * (0.35 + 0.25 * layer);
    }}
    off.x += sin(TAU * time / LOOP * (3.0 + layer) + at.y * TAU) * cs * 0.15;
    float r = max(0.9 + 1.4 * at.x + layer * 0.6, 1.2 * px);
    float twinkle = 0.55 + 0.45 * sin(TAU * time / LOOP * (5.0 + 2.0 * layer) + at.x * TAU);
    return on * smoothstep(r, 0.0, length(off)) * twinkle * (0.5 + 0.25 * layer);
}}
void main() {{
    vec2 d = origin + v_coords * size;
    float p = 0.0;
    for (int l = 0; l < 3; l++) {{
        p += particle_layer(d, float(l));
    }}
    vec3 tint = kind < 0.5 ? mix(vec3(1.0), accent, 0.45) : vec3(0.92, 0.95, 1.0);
    gl_FragColor = vec4(tint * (p * strength * alpha), 0.0);
}}
"
    )
}

/// The wallpaper torn into horizontal bands of random height (`seed`): some slide sideways, all split their
/// color channels. In texture pixels (`tex_size`), since `v_coords` cover the whole texture.
fn glitch_shader() -> String {
    format!(
        "#version 100
//_DEFINES_
#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif
{PRECISION}
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif
uniform float alpha;
varying vec2 v_coords;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif
uniform vec2 tex_size;
uniform float seed;
uniform float strength;
{HASH}
vec4 pick(vec2 q) {{
    vec4 color = texture2D(tex, clamp(q / tex_size, 0.0, 1.0));
#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0);
#endif
    return color;
}}
void main() {{
    vec2 p = v_coords * tex_size;
    float band = floor(p.y / (30.0 + 220.0 * hash(vec2(seed, 1.0))));
    float h = hash(vec2(band, seed));
    vec2 q = p + vec2(step(0.55, h) * (h - 0.75) * 260.0 * strength, 0.0);
    float split = (6.0 + 10.0 * h) * strength;
    vec4 middle = pick(q);
    vec4 color = vec4(pick(q + vec2(split, 0.0)).r, middle.g, pick(q - vec2(split, 0.0)).b, middle.a) * alpha;
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif
    gl_FragColor = color;
}}
"
    )
}

fn compile(renderer: &mut GlesRenderer) -> Result<Programs, smithay::backend::renderer::gles::GlesError> {
    let particles = renderer.compile_custom_pixel_shader(
        particle_shader(),
        &[
            UniformName::new("origin", UniformType::_2f),
            UniformName::new("time", UniformType::_1f),
            UniformName::new("kind", UniformType::_1f),
            UniformName::new("strength", UniformType::_1f),
            UniformName::new("px", UniformType::_1f),
            UniformName::new("accent", UniformType::_3f),
        ],
    )?;
    let glitch = renderer.compile_custom_texture_shader(
        glitch_shader(),
        &[
            UniformName::new("tex_size", UniformType::_2f),
            UniformName::new("seed", UniformType::_1f),
            UniformName::new("strength", UniformType::_1f),
        ],
    )?;
    Ok(Programs { particles, glitch })
}

impl State {
    /// The particles for the current wallpaper and their brightness (0 for none).
    fn wallpaper_particles(&self) -> (Particles, f32) {
        let effects = &self.config.wallpaper_effects;
        let particles = match self.wallpaper_file_name() {
            Some(name) => match self.wallpaper_effects.chosen.get(name) {
                Some(&chosen) => chosen,
                None => splice_config::wallpaper_particles(&self.config.wallpaper_rules, effects.particles, name),
            },
            None => effects.particles,
        };
        (particles, effects.strength(particles))
    }

    /// The particles of the current wallpaper, for the command center; `None` without a picture (a choice is
    /// kept per wallpaper file).
    pub fn wallpaper_particles_shown(&self) -> Option<Particles> {
        self.wallpaper_file_name()?;
        Some(self.wallpaper_particles().0)
    }

    /// How often glitches come: the command center's choice, else `wallpaper_effects.glitch`.
    fn glitch_level(&self) -> f32 {
        match self.wallpaper_effects.glitch_chosen {
            Some(index) => GLITCH_LEVELS[index].1,
            None => self.config.wallpaper_effects.glitch,
        }
    }

    /// The glitch level the command center marks (an index into `GLITCH_LEVELS`).
    pub fn wallpaper_glitch_shown(&self) -> usize {
        self.wallpaper_effects.glitch_chosen.unwrap_or_else(|| glitch_level_nearest(self.config.wallpaper_effects.glitch))
    }

    /// The command center chose the glitch level `index` of `GLITCH_LEVELS`: keep it and plan the glitches anew.
    pub fn wallpaper_glitch_choose(&mut self, index: usize) {
        let Some((name, _)) = GLITCH_LEVELS.get(index) else { return };
        if self.wallpaper_effects.glitch_chosen != Some(index) {
            self.wallpaper_effects.glitch_chosen = Some(index);
            save_state(glitch_path(), &format!("{name}\n"), "glitch level");
        }
        self.glitch_reschedule();
        // A redraw compiles the shaders if nothing needed them before.
        self.queue_redraw_all();
        self.shell_changed();
    }

    /// The command center chose `particles` for the current wallpaper: keep it for this file and show it.
    pub fn wallpaper_particles_choose(&mut self, particles: Particles) {
        let Some(name) = self.wallpaper_file_name().map(str::to_owned) else { return };
        if self.wallpaper_effects.chosen.insert(name, particles) != Some(particles) {
            save_chosen(&self.wallpaper_effects.chosen);
        }
        // A redraw builds the particle element and starts the timer, or (switched off) takes the last
        // particles off the screen: the timer stops without another frame.
        self.queue_redraw_all();
        self.shell_changed();
    }

    /// Whether `output` shows the wallpaper in a way effects may run on: not locked, no fullscreen window there.
    fn wallpaper_effects_allowed(&self, output: &Output) -> bool {
        if self.session_lock.is_active() {
            return false;
        }
        let Some(monitor) = self.outputs.iter().position(|e| &e.output == output) else { return false };
        // Windows on hidden workspaces are unmapped from the space.
        !self
            .desktop
            .windows
            .iter()
            .any(|m| m.shown_fullscreen && self.space.element_location(&m.window).is_some() && self.monitor_of_window(m) == Some(monitor))
    }

    fn particles_shown(&self, output: &Output) -> bool {
        self.wallpaper_effects.programs.is_some() && self.wallpaper_particles().1 > 0.0 && self.wallpaper_effects_allowed(output)
    }

    /// Where the particle element of `output` goes (output-relative) and its uniforms at the current time.
    fn particle_state(&self, output: &Output) -> Option<(Rectangle<i32, Logical>, Vec<Uniform<'static>>)> {
        let geo = self.space.output_geometry(output)?;
        let (particles, strength) = self.wallpaper_particles();
        let time = (self.wallpaper_effects.start.elapsed().as_secs_f64() % LOOP_SECONDS) as f32;
        let scale = output.current_scale().fractional_scale();
        let [r, g, b, _] = self.desktop.appearance.active_border.0;
        let uniforms = vec![
            Uniform::new("origin", (geo.loc.x as f32, geo.loc.y as f32)),
            Uniform::new("time", time),
            Uniform::new("kind", kind_uniform(particles)),
            Uniform::new("strength", strength),
            Uniform::new("px", (1.0 / scale) as f32),
            Uniform::new("accent", (r, g, b)),
        ];
        Some((Rectangle::from_size(geo.size), uniforms))
    }

    /// Before the elements of `output` are built: compile the shaders when an effect is configured, make sure
    /// the output has its particle element, and keep the particle timer running while some output shows them.
    pub fn wallpaper_effects_prepare(&mut self, renderer: &mut GlesRenderer, output: &Output) {
        let wanted = self.glitch_level() > 0.0 || self.wallpaper_particles().1 > 0.0;
        if !wanted {
            return;
        }
        if self.wallpaper_effects.programs.is_none() && !self.wallpaper_effects.failed {
            match compile(renderer) {
                Ok(programs) => self.wallpaper_effects.programs = Some(programs),
                Err(error) => {
                    tracing::warn!("wallpaper effect shaders failed to compile, the wallpaper stays still: {error}");
                    self.wallpaper_effects.failed = true;
                }
            }
        }
        if !self.particles_shown(output) {
            return;
        }
        let Some((area, uniforms)) = self.particle_state(output) else { return };
        let Some(program) = self.wallpaper_effects.programs.as_ref().map(|p| p.particles.clone()) else { return };
        // An existing element keeps its uniforms: only the timer moves the particles.
        self.wallpaper_effects
            .particles
            .entry(output.name())
            .and_modify(|element| element.resize(area, None))
            .or_insert_with(|| PixelShaderElement::new(program, area, None, 1.0, uniforms, Kind::Unspecified));
        if self.wallpaper_effects.tick.is_none() {
            let inserted =
                self.loop_handle.insert_source(Timer::from_duration(PARTICLE_TICK), |_, _, state: &mut State| state.particles_tick());
            match inserted {
                Ok(token) => self.wallpaper_effects.tick = Some(token),
                Err(error) => tracing::warn!("cannot start the wallpaper particles: {}", error.error),
            }
        }
    }

    /// Move the particles on every output that shows them and redraw those; stop when none does.
    fn particles_tick(&mut self) -> TimeoutAction {
        let shown: Vec<Output> = self.outputs.iter().map(|e| e.output.clone()).filter(|o| self.particles_shown(o)).collect();
        if shown.is_empty() {
            self.wallpaper_effects.tick = None;
            return TimeoutAction::Drop;
        }
        for output in shown {
            let Some((area, uniforms)) = self.particle_state(&output) else { continue };
            if let Some(element) = self.wallpaper_effects.particles.get_mut(&output.name()) {
                element.resize(area, None);
                element.update_uniforms(uniforms);
            }
            self.queue_redraw_output(&output);
        }
        TimeoutAction::ToDuration(PARTICLE_TICK)
    }

    /// The wallpaper of `output` with its effects, front to back: the particles, then the picture (through the
    /// glitch shader while a glitch runs there).
    pub fn wallpaper_scene_elements(&self, renderer: &GlesRenderer, output: &Output) -> Vec<OutputElement> {
        let mut elements = Vec::new();
        if self.particles_shown(output)
            && let Some(element) = self.wallpaper_effects.particles.get(&output.name())
        {
            elements.push(OutputElement::from(element.clone()));
        }
        let glitched = match (&self.wallpaper_effects.glitch, &self.wallpaper_effects.programs) {
            (Some(glitch), Some(programs)) if glitch.outputs.contains(output) && self.wallpaper_effects_allowed(output) => self
                .wallpaper_glitch_element(
                    renderer,
                    output,
                    programs.glitch.clone(),
                    glitch.seed,
                    self.config.wallpaper_effects.glitch_strength,
                ),
            _ => None,
        };
        match glitched {
            Some(element) => elements.push(element),
            None => elements.extend(self.wallpaper_elements(renderer, output)),
        }
        elements
    }

    /// Apply `[wallpaper_effects]` (at start and after a config reload): drop what was built for the old
    /// settings and plan the next glitch.
    pub fn wallpaper_effects_reload(&mut self) {
        let effects = &mut self.wallpaper_effects;
        effects.particles.clear();
        effects.failed = false;
        self.glitch_reschedule();
    }

    /// End a running glitch and plan the next one at the current level (none at 0).
    fn glitch_reschedule(&mut self) {
        if let Some(glitch) = self.wallpaper_effects.glitch.take() {
            for output in glitch.outputs {
                self.queue_redraw_output(&output);
            }
        }
        if let Some(token) = self.wallpaper_effects.glitch_timer.take() {
            self.loop_handle.remove(token);
        }
        let glitch = self.glitch_level();
        if glitch <= 0.0 {
            return;
        }
        let wait = glitch_interval(glitch, self.wallpaper_effects.random());
        let inserted = self.loop_handle.insert_source(Timer::from_duration(wait), |_, _, state: &mut State| state.glitch_fire());
        match inserted {
            Ok(token) => self.wallpaper_effects.glitch_timer = Some(token),
            Err(error) => tracing::warn!("cannot start the wallpaper glitches: {}", error.error),
        }
    }

    /// The glitch timer: start a glitch, show its next picture, or end it and wait for the next one.
    fn glitch_fire(&mut self) -> TimeoutAction {
        let now = Instant::now();
        let seed = (self.wallpaper_effects.random() * 1000.0).floor() as f32;
        match &mut self.wallpaper_effects.glitch {
            Some(glitch) if now < glitch.end => {
                glitch.seed = seed;
                let outputs = glitch.outputs.clone();
                for output in &outputs {
                    self.queue_redraw_output(output);
                }
                return TimeoutAction::ToDuration(GLITCH_STEP);
            }
            Some(_) => {
                // The last redraw shows the plain wallpaper again.
                if let Some(glitch) = self.wallpaper_effects.glitch.take() {
                    for output in &glitch.outputs {
                        self.queue_redraw_output(output);
                    }
                }
            }
            None => {
                let outputs: Vec<Output> = if self.wallpaper_effects.programs.is_some() && !self.wallpaper_fading() {
                    self.outputs.iter().map(|e| e.output.clone()).filter(|o| self.wallpaper_effects_allowed(o)).collect()
                } else {
                    Vec::new()
                };
                if !outputs.is_empty() {
                    let length = Duration::from_millis(120 + (330.0 * self.wallpaper_effects.random()) as u64);
                    for output in &outputs {
                        self.queue_redraw_output(output);
                    }
                    self.wallpaper_effects.glitch = Some(Glitch { end: now + length, seed, outputs });
                    return TimeoutAction::ToDuration(GLITCH_STEP);
                }
            }
        }
        let wait = glitch_interval(self.glitch_level(), self.wallpaper_effects.random());
        TimeoutAction::ToDuration(wait)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glitch_intervals_follow_the_setting() {
        let secs = |glitch, random| glitch_interval(glitch, random).as_secs_f64();
        // Shortest and longest wait for the rarest and the most frequent setting.
        assert!((secs(0.0, 0.0) - 16.0).abs() < 1e-9);
        assert!((secs(0.0, 1.0) - 64.0).abs() < 1e-9);
        assert!((secs(1.0, 0.0) - 1.2).abs() < 1e-9);
        assert!(secs(1.0, 0.999) < 5.0);
    }

    #[test]
    fn random_numbers_stay_in_range() {
        let mut effects = WallpaperEffects::new(HashMap::new(), None);
        let numbers: Vec<f64> = (0..1000).map(|_| effects.random()).collect();
        assert!(numbers.iter().all(|n| (0.0..1.0).contains(n)));
        // Spread over the range, not stuck.
        assert!(numbers.iter().any(|&n| n < 0.1) && numbers.iter().any(|&n| n > 0.9));
    }

    #[test]
    fn glitch_levels_are_read_by_name_and_config_values_marked_nearest() {
        assert_eq!(parse_glitch("often\n"), Some(3));
        assert_eq!(parse_glitch("off"), Some(0));
        assert_eq!(parse_glitch("sometimes"), None);
        assert_eq!(parse_glitch(""), None);
        assert_eq!(glitch_level_nearest(0.0), 0);
        assert_eq!(glitch_level_nearest(0.4), 2);
        assert_eq!(glitch_level_nearest(1.0), 3);
        assert_eq!(glitch_level_nearest(0.2), 1);
    }

    #[test]
    fn chosen_particles_survive_the_file() {
        let chosen = HashMap::from([("night city.jpg".to_owned(), Particles::Rain), ("a.png".to_owned(), Particles::None)]);
        let text = format_chosen(&chosen);
        assert_eq!(text, "none a.png\nrain night city.jpg\n");
        assert_eq!(parse_chosen(&text), chosen);
        // Unknown kinds, missing names and junk are left out.
        let parsed = parse_chosen("hail x.png\nsnow \nsnow\n\ndust b.jpg\n");
        assert_eq!(parsed, HashMap::from([("b.jpg".to_owned(), Particles::Dust)]));
    }
}
