//! What gets drawn on an output, independent of the backend that presents it.
use smithay::{
    backend::renderer::{
        element::{
            AsRenderElements, Element, Id, Kind, render_elements,
            solid::SolidColorRenderElement,
            surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            utils::{CropRenderElement, RescaleRenderElement},
        },
        gles::{GlesRenderer, element::PixelShaderElement},
        utils::CommitCounter,
    },
    desktop::layer_map_for_output,
    output::Output,
    utils::{Logical, Physical, Rectangle, Scale},
    wayland::shell::wlr_layer::Layer,
};

use smithay::wayland::{
    compositor::{TraversalAction, with_surface_tree_downward},
    seat::WaylandFocus,
};

use crate::{
    State,
    cursor::CursorElement,
    desktop::{Managed, WindowId},
    leaving::{Part, Picture, Remnant},
    pages::Page,
};

/// A managed window's surface cut off at `clip`. With `shape` its corners are rounded: the shader, the window
/// geometry as it is drawn (output pixels), the corners' size in output pixels and their cut.
fn window_element<E: Element>(
    element: E,
    shape: Option<(&crate::effects::Shaders, Rectangle<f64, Physical>, f64, crate::effects::Corners)>,
    clip: Rectangle<i32, Physical>,
    scale: f64,
) -> Option<OutputElement>
where
    OutputElement: From<CropRenderElement<E>> + From<crate::effects::Rounded<CropRenderElement<E>>>,
{
    // Pixels of the surface's buffer per physical pixel on screen.
    let (buf, dst) = (element.src().size, element.geometry(Scale::from(scale)).size);
    let factor = (buf.w / f64::from(dst.w.max(1)), buf.h / f64::from(dst.h.max(1)));
    let (src, origin) = (element.src().loc, element.geometry(Scale::from(scale)).loc.to_f64());
    let cropped = CropRenderElement::from_element(element, scale, clip)?;
    let Some((shaders, shape, corner, corners)) = shape else { return Some(OutputElement::from(cropped)) };
    // The geometry relative to this surface's own buffer (a subsurface sits elsewhere).
    let geo_px = [
        (src.x + (shape.loc.x - origin.x) * factor.0) as f32,
        (src.y + (shape.loc.y - origin.y) * factor.1) as f32,
        (shape.size.w * factor.0) as f32,
        (shape.size.h * factor.1) as f32,
    ];
    let radius = (corner * factor.0) as f32;
    let rounded = crate::effects::Rounded::new(cropped, shaders.tex.clone(), (buf.w as f32, buf.h as f32), geo_px, radius, corners);
    Some(OutputElement::from(rounded.with_opaque_shape(shape, corner)))
}

/// A window kept out of captures, as just drawn on an output: its elements, the area they cover (with
/// popups and menus), and the id of the black area that stands in for it.
pub struct Blank {
    ids: Vec<Id>,
    area: Rectangle<i32, Physical>,
    id: Id,
}

render_elements! {
    pub OutputElement<=GlesRenderer>;
    Cursor=CursorElement,
    Border=CropRenderElement<SolidColorRenderElement>,
    /// The rounded border ring of a window.
    Ring=CropRenderElement<PixelShaderElement>,
    /// Screenshot selection dimming; never captured.
    Overlay=SolidColorRenderElement,
    /// The part of the wallpaper on an output.
    Wallpaper=smithay::backend::renderer::element::texture::TextureRenderElement<smithay::backend::renderer::gles::GlesTexture>,
    /// The wallpaper during a glitch (`wallpaper_effects`).
    Glitch=smithay::backend::renderer::gles::element::TextureShaderElement,
    /// Particles drifting over the wallpaper (`wallpaper_effects`).
    Particles=PixelShaderElement,
    /// The blurred wallpaper behind a translucent window.
    Backdrop=crate::effects::Rounded<CropRenderElement<smithay::backend::renderer::element::texture::TextureRenderElement<smithay::backend::renderer::gles::GlesTexture>>>,
    /// A managed window with rounded corners.
    Rounded=crate::effects::Rounded<CropRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>>,
    /// Panels, popups of unmanaged windows and lock screens.
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    /// A managed window, cut off at the edge of its own output.
    Window=CropRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>,
    /// A new managed window with rounded corners while it grows in.
    GrowingRounded=crate::effects::Rounded<CropRenderElement<RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>>>,
    /// A window shrunk into a workspace thumbnail of the overview, or a new one with square corners while it grows in.
    Thumbnail=CropRenderElement<RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>>,
    /// A closed window that shrinks and fades out.
    Remnant=CropRenderElement<Remnant>,
    RoundedRemnant=crate::effects::Rounded<CropRenderElement<Remnant>>,
    /// A picture of the built-in shell (bar, power menu, notices); captures show it.
    Shell=smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement<GlesRenderer>,
    /// A leaning tile of the wallpaper picker, cut off at the sides of its carousel.
    Tile=CropRenderElement<crate::shell_wallpaper::TileElement>,
}

impl OutputElement {
    /// What the element is, for the log.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Cursor(_) => "cursor",
            Self::Border(_) => "border",
            Self::Ring(_) => "border ring",
            Self::Overlay(_) => "screenshot overlay",
            Self::Wallpaper(_) => "wallpaper",
            Self::Glitch(_) => "glitched wallpaper",
            Self::Particles(_) => "wallpaper particles",
            Self::Backdrop(_) => "blurred backdrop",
            Self::Rounded(_) => "rounded window",
            Self::Surface(_) => "surface",
            Self::Window(_) => "window",
            Self::GrowingRounded(_) => "growing rounded window",
            Self::Thumbnail(_) => "shrunk window",
            Self::Remnant(_) | Self::RoundedRemnant(_) => "closed window",
            Self::Shell(_) => "shell",
            Self::Tile(_) => "wallpaper picker tile",
            _ => "element",
        }
    }
}

impl State {
    /// The elements to draw on `output`, front to back. Notes which of them captures must not show.
    pub fn output_elements(&mut self, renderer: &mut GlesRenderer, output: &Output) -> Vec<OutputElement> {
        self.overview_tick();
        self.open_windows();
        self.move_pages(output);
        let (mut blanks, mut pictures) = (Vec::new(), Vec::new());
        let elements = self.draw_output(renderer, output, &mut blanks, &mut pictures);
        for (id, picture) in pictures {
            if let Some(m) = self.desktop.get_mut(id) {
                m.picture = Some(picture);
            }
        }
        if let Some(entry) = self.outputs.iter_mut().find(|e| &e.output == output) {
            entry.capture_blanks = blanks;
        }
        elements
    }

    /// Note the elements just `drawn` for `m` if a rule keeps it out of captures.
    pub fn note_blank(&self, m: &Managed, drawn: &[OutputElement], scale: f64, blanks: &mut Vec<Blank>) {
        if !self.blocks_capture(m) {
            return;
        }
        let Some(area) = drawn.iter().map(|e| e.geometry(Scale::from(scale))).reduce(|a, b| a.merge(b)) else { return };
        blanks.push(Blank { ids: drawn.iter().map(|e| e.id().clone()).collect(), area, id: m.capture_blank.clone() });
    }

    /// The black areas for the windows kept out of captures of `output`, in the order `capture_view` takes.
    pub fn capture_blanks(&self, output: &Output) -> Vec<Option<OutputElement>> {
        let Some(entry) = self.outputs.iter().find(|e| &e.output == output) else { return Vec::new() };
        let Some(geometry) = self.capture_geometry(output) else { return Vec::new() };
        let full = Rectangle::<i32, Physical>::from_size(geometry.size);
        let scale = output.current_scale().fractional_scale();
        entry
            .capture_blanks
            .iter()
            .map(|blank| {
                let color = [0.0, 0.0, 0.0, 1.0];
                // A stable id: a capture's damage tracking sees the area change only when it moves.
                let element =
                    SolidColorRenderElement::new(blank.id.clone(), blank.area, CommitCounter::default(), color, Kind::Unspecified);
                CropRenderElement::from_element(element, scale, full).map(OutputElement::from)
            })
            .collect()
    }

    /// What a capture of `output` shows: `elements` with every window kept out of captures replaced, where its
    /// frontmost element was, by its black area (so windows in front of it still cover it).
    pub fn capture_view<'a>(
        &self,
        output: &Output,
        elements: &'a [OutputElement],
        blanks: &'a [Option<OutputElement>],
    ) -> Vec<&'a OutputElement> {
        let noted = self.outputs.iter().find(|e| &e.output == output).map_or(&[][..], |e| &e.capture_blanks[..]);
        if noted.is_empty() {
            return elements.iter().collect();
        }
        let mut placed = vec![false; noted.len()];
        let mut view = Vec::with_capacity(elements.len());
        for element in elements {
            match noted.iter().position(|blank| blank.ids.contains(element.id())) {
                Some(index) => {
                    if !placed[index] {
                        placed[index] = true;
                        view.extend(blanks.get(index).and_then(Option::as_ref));
                    }
                }
                None => view.push(element),
            }
        }
        view
    }

    fn draw_output(
        &mut self,
        renderer: &mut GlesRenderer,
        output: &Output,
        blanks: &mut Vec<Blank>,
        pictures: &mut Vec<(WindowId, Picture)>,
    ) -> Vec<OutputElement> {
        let mut elements: Vec<OutputElement> = self.cursor_elements(renderer, output).into_iter().map(OutputElement::from).collect();
        elements.extend(self.magnifier_elements(output).into_iter().map(OutputElement::from));
        elements.extend(self.overlay_elements(output).into_iter().map(OutputElement::from));
        self.wallpaper_prepare(renderer);
        self.wallpaper_effects_prepare(renderer, output);
        self.wallpaper_picker_prepare(renderer);
        if self.session_lock.is_own() {
            self.lock_prepare(renderer);
            elements.extend(self.shell_lock_elements(renderer, output));
            return elements;
        }
        if self.session_lock.is_active() {
            // A locked session shows the locker's surface (or plain black) and nothing else.
            if let Some(surface) = self.lock_surface_for(output) {
                let scale = output.current_scale().fractional_scale();
                elements.extend(render_elements_from_surface_tree(renderer, surface.wl_surface(), (0, 0), scale, 1.0, Kind::Unspecified));
            }
            return elements;
        }
        elements.extend(self.shell_power_elements(renderer, output));
        if let Some(overview) = self.overview_elements(renderer, output, blanks) {
            // The top layer stays on top: notifications, and what to do while picking what to share.
            elements.extend(layer_elements(renderer, output, &[Layer::Overlay]));
            elements.extend(self.shell_notice_elements(renderer, output));
            elements.extend(overview);
            let markers = self.edge_marker_elements(output);
            elements.extend(self.scene_elements(renderer, output, false, Vec::new(), markers, Vec::new(), blanks, pictures));
            return elements;
        }
        let markers = self.edge_marker_elements(output);
        let borders = self.border_elements(renderer, output);
        let mut shadows = self.blur_elements(renderer, output);
        shadows.extend(self.shadow_elements(renderer, output));
        elements.extend(self.scene_elements(renderer, output, true, shadows, markers, borders, blanks, pictures));
        elements
    }

    /// Layer surfaces and windows of `output`, front to back.
    ///
    /// Windows are drawn only on the output their workspace is on and are cut off at its edge.
    /// Tiles scrolled out of view lie beyond the edge in the shared coordinate space, where the
    /// neighbouring monitor would otherwise show them.
    /// Stacking, front to back: `Overlay` layer, the shell's notices, popups and menus of unmanaged windows,
    /// fullscreen windows, `Top` layer, the shell's bar, the edge `markers`, the other windows each behind its
    /// own border (so a dialog in front covers the border of the window behind it), `behind` (shadows,
    /// blur), `Bottom` and `Background` layers, the wallpaper. (The power menu is in front of all of it.)
    /// A closed window stays behind the windows it was behind, and a tile in front of the other tiles: they take its
    /// room at once and would hide it.
    #[allow(clippy::too_many_arguments)]
    fn scene_elements(
        &self,
        renderer: &mut GlesRenderer,
        output: &Output,
        with_windows: bool,
        behind: Vec<OutputElement>,
        markers: Vec<OutputElement>,
        mut borders: Vec<(WindowId, OutputElement)>,
        blanks: &mut Vec<Blank>,
        pictures: &mut Vec<(WindowId, Picture)>,
    ) -> Vec<OutputElement> {
        let Some(geo) = self.space.output_geometry(output) else { return Vec::new() };
        let Some(this_monitor) = self.outputs.iter().position(|e| &e.output == output) else { return Vec::new() };
        let scale = output.current_scale().fractional_scale();
        let visible_area = Rectangle::<i32, Physical>::from_size(geo.size.to_physical_precise_round(scale));
        let layer_elements = |renderer: &mut GlesRenderer, layers: &[Layer]| layer_elements(renderer, output, layers);
        let timings = crate::desktop::Timings::of(&self.config.effects);
        let corner_radius = f64::from(self.config.effects.corner_radius) * scale;
        let corners = crate::effects::Corners::of(self.config.appearance.style);

        // With the overview the `Overlay` layer is drawn in front of it (see `draw_output`).
        let mut elements = if with_windows { layer_elements(renderer, &[Layer::Overlay]) } else { Vec::new() };
        if with_windows {
            elements.extend(self.shell_notice_elements(renderer, output));
        }
        let (mut unmanaged, mut fullscreen, mut regular) = (Vec::new(), Vec::new(), Vec::new());
        // Closed windows still to be drawn, the frontmost first.
        let mut closing: Vec<&Managed> =
            self.desktop.closing.iter().rev().filter(|m| with_windows && self.monitor_of_window(m) == Some(this_monitor)).collect();
        // Behind the windows on the screen those that move out with their workspace, beside it.
        let on_screen = self.space.elements().rev().map(|window| (window, self.desktop.windows.iter().find(|m| &m.window == window)));
        let departing = self.desktop.departing(output).map(|m| (&m.window, Some(m)));
        for (window, managed) in on_screen.chain(departing).filter(|_| with_windows) {
            let departs = managed.is_some_and(|m| matches!(m.page, Page::Departing { .. }));
            // Windows of other monitors say nothing about the order on this one.
            if let Some(next) = managed.filter(|m| !departs && self.monitor_of_window(m) == Some(this_monitor)) {
                let in_front = |m: &mut &Managed| {
                    (!m.floating && !next.floating) || m.leaving.as_ref().is_some_and(|leaving| !leaving.above.contains(&next.id))
                };
                for m in closing.extract_if(.., in_front) {
                    self.draw_leaving(m, geo, scale, &mut borders, &mut regular);
                }
            }
            if !departs && !self.space.element_bbox(window).is_some_and(|bbox| bbox.overlaps(geo)) {
                continue;
            }
            let owner = managed.map(|m| self.monitor_of_window(m));
            // Managed windows belong to one monitor; unmanaged ones (X11 menus) show wherever they are.
            if owner.is_some_and(|monitor| monitor != Some(this_monitor)) {
                continue;
            }
            // Where its frame is drawn now: an animated window's content is off its place, and smaller while it grows.
            let drawn = managed.and_then(|m| m.drawn_frame(timings));
            let location = drawn.map(|(frame, b)| (frame.x + b, frame.y + b).into()).or_else(|| self.space.element_location(window));
            let Some(location) = location else { continue };
            let size = managed.map_or((1.0, 1.0), |m| m.content_size(timings));
            let render_location = (location - window.geometry().loc - geo.loc).to_physical_precise_round(scale);
            // Opacity: the window's rule, dimmed further while it has no focus. Not in fullscreen.
            let opacity = managed.map_or(1.0, |m| self.window_opacity(m));
            let alpha = opacity * managed.map_or(1.0, |m| m.fade(timings));
            let surfaces = AsRenderElements::<GlesRenderer>::render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(
                window,
                renderer,
                render_location,
                Scale::from(scale),
                alpha,
            );
            let bucket: &mut Vec<OutputElement> = match managed {
                None => &mut unmanaged,
                Some(m) if m.shown_fullscreen => &mut fullscreen,
                Some(_) => &mut regular,
            };
            if let Some(m) = managed {
                // Before `start`: a window kept out of captures is blanked, its border still shows (as before).
                bucket.extend(borders.extract_if(.., |(id, _)| *id == m.id).map(|(_, border)| border));
            }
            let start = bucket.len();
            if owner.is_some() {
                let rounded = managed.is_some_and(|m| !m.fullscreen && !m.overlay) && self.config.effects.corner_radius > 0;
                // The toplevel's own surface and its subsurfaces (Firefox draws its content into one), not its popups.
                let mut tree = Vec::new();
                if let Some(surface) = window.wl_surface() {
                    with_surface_tree_downward(
                        &surface,
                        (),
                        |_, _, ()| TraversalAction::DoChildren(()),
                        |surface, _, ()| tree.push(Id::from_wayland_resource(surface)),
                        |_, _, ()| true,
                    );
                }
                let geometry = window.geometry();
                // The window geometry in output pixels: where the shader keeps the surfaces' pixels.
                let corner = render_location.to_f64() + geometry.loc.to_f64().to_physical(scale);
                let full = geometry.size.to_f64().to_physical(scale);
                // In case it is closed before the next frame. Its client may have taken the content away already.
                if let Some(m) = managed.filter(|m| m.frame.is_some() && timings.close > 0 && alpha > 0.0 && !m.fullscreen && !m.overlay) {
                    let seen = surfaces.iter().filter(|e| tree.contains(e.id()));
                    let parts: Vec<Part> = seen.map(|e| Part::of(e, corner, alpha, scale)).collect();
                    if !parts.is_empty() {
                        pictures.push((m.id, Picture { parts, opacity }));
                    }
                }
                let visible_area = managed.map_or(visible_area, |m| m.visible_area(visible_area, scale));
                for element in surfaces {
                    let shader = self.effect_shaders.as_ref().filter(|_| rounded && tree.contains(element.id()));
                    if size == (1.0, 1.0) {
                        let shape = shader.map(|shader| (shader, Rectangle::new(corner, full), corner_radius, corners));
                        bucket.extend(window_element(element, shape, visible_area, scale));
                    } else {
                        // Laid out at full size and then shrunk about its top left corner, which is in place already.
                        let origin = corner.to_i32_round();
                        let element = RescaleRenderElement::from_element(element, origin, size);
                        let shrunk = Rectangle::new(origin.to_f64(), full.upscale(size));
                        let shape = shader.map(|shader| (shader, shrunk, corner_radius, corners));
                        bucket.extend(window_element(element, shape, visible_area, scale));
                    }
                }
            } else {
                bucket.extend(surfaces.into_iter().map(OutputElement::from));
            }
            if let Some(m) = managed {
                self.note_blank(m, &bucket[start..], scale, blanks);
            }
        }
        for m in closing {
            self.draw_leaving(m, geo, scale, &mut borders, &mut regular);
        }
        elements.extend(unmanaged);
        elements.extend(fullscreen);
        elements.extend(layer_elements(renderer, &[Layer::Top]));
        elements.extend(self.shell_bar_elements(renderer, output));
        elements.extend(markers);
        elements.extend(regular);
        elements.extend(behind);
        elements.extend(layer_elements(renderer, &[Layer::Bottom, Layer::Background]));
        // With its effects; `background_elements` (the blur's source) keeps the still picture.
        elements.extend(self.wallpaper_scene_elements(renderer, output));
        elements
    }

    /// Add the closed window `m` behind its border to the windows drawn on the output at `geo`.
    fn draw_leaving(
        &self,
        m: &Managed,
        geo: Rectangle<i32, Logical>,
        scale: f64,
        borders: &mut Vec<(WindowId, OutputElement)>,
        windows: &mut Vec<OutputElement>,
    ) {
        windows.extend(borders.extract_if(.., |(id, _)| *id == m.id).map(|(_, border)| border));
        let timings = crate::desktop::Timings::of(&self.config.effects);
        let (Some((frame, b)), Some(picture)) = (m.drawn_frame(timings), &m.picture) else { return };
        let visible_area = Rectangle::<i32, Physical>::from_size(geo.size.to_physical_precise_round(scale));
        let place = Rectangle::<i32, Logical>::new(
            (frame.x + b - geo.loc.x, frame.y + b - geo.loc.y).into(),
            (frame.width - 2 * b, frame.height - 2 * b).into(),
        );
        let place = place.to_f64().to_physical(scale);
        let radius = f64::from(self.config.effects.corner_radius) * scale;
        let corners = crate::effects::Corners::of(self.config.appearance.style);
        for part in &picture.parts {
            let element = part.element(place.loc, m.content_size(timings).into(), picture.opacity * m.fade(timings));
            let shape = self.effect_shaders.as_ref().filter(|_| radius > 0.0).map(|shaders| (shaders, place, radius, corners));
            windows.extend(window_element(element, shape, visible_area, scale));
        }
    }

    /// Opacity of a window from its rule (or the default) and focus (1.0 in fullscreen, for overlays and
    /// for video).
    pub fn window_opacity(&self, m: &crate::desktop::Managed) -> f32 {
        if m.fullscreen || m.overlay {
            return 1.0;
        }
        if m.leaving.is_some() {
            return m.picture.as_ref().map_or(1.0, |picture| picture.opacity);
        }
        let effects = &self.config.effects;
        let base = splice_config::opacity(&self.config.rules, m.subject()).unwrap_or(effects.window_opacity);
        let focus = if m.looks_focused(self.desktop.focused()) { 1.0 } else { effects.inactive_opacity };
        let opacity = base * focus;
        // Only a window that would be see-through needs the (costlier) video check.
        if opacity < 1.0 && self.is_video(m) { 1.0 } else { opacity }
    }

    /// The layers below the windows and the wallpaper, front to back.
    pub fn background_elements(&self, renderer: &mut GlesRenderer, output: &Output) -> Vec<OutputElement> {
        let scale = output.current_scale().fractional_scale();
        let map = layer_map_for_output(output);
        let mut elements: Vec<OutputElement> = map
            .layers()
            .rev()
            .filter(|surface| matches!(surface.layer(), Layer::Bottom | Layer::Background))
            .filter_map(|surface| map.layer_geometry(surface).map(|geo| (geo.loc, surface)))
            .flat_map(|(loc, surface)| {
                AsRenderElements::<GlesRenderer>::render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(
                    surface,
                    renderer,
                    loc.to_physical_precise_round(scale),
                    Scale::from(scale),
                    1.0,
                )
            })
            .map(OutputElement::from)
            .collect();
        elements.extend(self.wallpaper_elements(renderer, output));
        elements
    }

    /// Background color: the palette's, or black while locked.
    pub fn clear_color(&self) -> [f32; 4] {
        if self.session_lock.is_active() { [0.0, 0.0, 0.0, 1.0] } else { self.desktop.appearance.background.0 }
    }
}

/// The surfaces of `output`'s layer shell `layers`, front to back.
fn layer_elements(renderer: &mut GlesRenderer, output: &Output, layers: &[Layer]) -> Vec<OutputElement> {
    let scale = output.current_scale().fractional_scale();
    let map = layer_map_for_output(output);
    map.layers()
        .rev()
        .filter(|surface| layers.contains(&surface.layer()))
        .filter_map(|surface| map.layer_geometry(surface).map(|geo| (geo.loc, surface)))
        .flat_map(|(loc, surface)| {
            AsRenderElements::<GlesRenderer>::render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(
                surface,
                renderer,
                loc.to_physical_precise_round(scale),
                Scale::from(scale),
                1.0,
            )
        })
        .map(OutputElement::from)
        .collect()
}
