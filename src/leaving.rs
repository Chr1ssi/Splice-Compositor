//! Closed windows on their way off the screen.
//!
//! When the compositor hears that a window is closed, its client may have taken the content away already (toolkits
//! detach it first) or be gone altogether. So every frame remembers what it drew for a window, and a closed one
//! shrinks and fades out as it was last seen.
use smithay::{
    backend::renderer::{
        Color32F, Frame,
        element::{
            Element, Id, Kind, RenderElement,
            surface::{WaylandSurfaceRenderElement, WaylandSurfaceTexture},
        },
        gles::{GlesError, GlesFrame, GlesRenderer, GlesTexture},
        utils::CommitCounter,
    },
    output::Output,
    utils::{Buffer, Physical, Point, Rectangle, Scale, Size, Transform, user_data::UserDataMap},
};
use std::time::Instant;

use crate::desktop::WindowId;

/// A closed window on its way off the screen: when it left, where from, and how it looked then.
pub struct Leaving {
    pub since: Instant,
    pub output: Output,
    /// The workspace shown there: the window does not appear over another one.
    pub workspace: usize,
    /// It had the focus, whose marks fade out with it.
    pub focused: bool,
    /// The windows in front of it.
    pub above: Vec<WindowId>,
    /// Opacity factor and size to go on from: it may have been closed while it still grew in.
    pub fade: f32,
    pub size: f64,
}

/// The content of a window as last drawn.
///
/// It holds the textures, not the client's buffers, which would come back to the client late.
/// shortcut: a client that draws into a buffer it got back just before it closes changes the picture while it
/// fades out; copy the picture into a texture of our own if that ever shows.
pub struct Picture {
    pub parts: Vec<Part>,
    /// The window's opacity, without animations.
    pub opacity: f32,
}

/// One surface of the window.
pub struct Part {
    /// Not the surface's: captures and the damage tracking know that one.
    id: Id,
    content: Content,
    src: Rectangle<f64, Buffer>,
    /// Relative to the corner of the window's geometry, in output pixels at full size.
    place: Rectangle<f64, Physical>,
    transform: Transform,
    alpha: f32,
}

#[derive(Clone)]
enum Content {
    Texture(GlesTexture),
    Color(Color32F),
}

impl Part {
    /// What `element` shows of a window drawn with `alpha` whose geometry has its `corner` there.
    pub fn of(element: &WaylandSurfaceRenderElement<GlesRenderer>, corner: Point<f64, Physical>, alpha: f32, scale: f64) -> Self {
        let geometry = element.geometry(Scale::from(scale)).to_f64();
        Self {
            id: Id::new(),
            content: match element.texture() {
                WaylandSurfaceTexture::Texture(texture) => Content::Texture(texture.clone()),
                WaylandSurfaceTexture::SolidColor(color) => Content::Color(*color),
            },
            src: element.src(),
            place: Rectangle::new(geometry.loc - corner, geometry.size),
            transform: element.transform(),
            alpha: element.alpha() / alpha,
        }
    }

    /// The part drawn with the window's `corner` there, at `size` of its width and height.
    pub fn element(&self, corner: Point<f64, Physical>, size: Scale<f64>, alpha: f32) -> Remnant {
        Remnant {
            id: self.id.clone(),
            content: self.content.clone(),
            src: self.src,
            place: shrunk_place(self.place, corner, size),
            transform: self.transform,
            alpha: self.alpha * alpha,
        }
    }
}

/// `place` (relative to a window's corner) with that `corner` on the output and at `size`, on whole pixels: parts that
/// touch keep touching.
fn shrunk_place(place: Rectangle<f64, Physical>, corner: Point<f64, Physical>, size: Scale<f64>) -> Rectangle<i32, Physical> {
    let start = (corner + place.loc.upscale(size)).to_i32_round();
    let end: Point<i32, Physical> = (corner + (place.loc + Point::from((place.size.w, place.size.h))).upscale(size)).to_i32_round();
    Rectangle::new(start, Size::from(((end.x - start.x).max(0), (end.y - start.y).max(0))))
}

/// A surface of a closed window, drawn from its last picture.
pub struct Remnant {
    id: Id,
    content: Content,
    src: Rectangle<f64, Buffer>,
    place: Rectangle<i32, Physical>,
    transform: Transform,
    alpha: f32,
}

impl Element for Remnant {
    fn id(&self) -> &Id {
        &self.id
    }

    /// The picture stays the same.
    fn current_commit(&self) -> CommitCounter {
        CommitCounter::default()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.src
    }

    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.place
    }

    fn transform(&self) -> Transform {
        self.transform
    }

    fn alpha(&self) -> f32 {
        self.alpha
    }

    fn kind(&self) -> Kind {
        Kind::Unspecified
    }
}

impl RenderElement<GlesRenderer> for Remnant {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        _cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        match &self.content {
            Content::Texture(texture) => {
                Frame::render_texture_from_to(frame, texture, src, dst, damage, opaque_regions, self.transform, self.alpha)
            }
            Content::Color(color) => Frame::draw_solid(frame, dst, damage, *color * self.alpha),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_that_touch_keep_touching_while_the_window_shrinks() {
        let (left, right) = (Rectangle::from_size((333.0, 200.0).into()), Rectangle::new((333.0, 0.0).into(), (334.0, 200.0).into()));
        for step in 0..=100 {
            let size = Scale::from(1.0 - f64::from(step) / 1000.0);
            let (a, b) = (shrunk_place(left, (10.3, 7.0).into(), size), shrunk_place(right, (10.3, 7.0).into(), size));
            assert_eq!(a.loc.x + a.size.w, b.loc.x, "at {size:?}");
        }
        assert_eq!(shrunk_place(right, (10.0, 7.0).into(), Scale::from(1.0)), Rectangle::new((343, 7).into(), (334, 200).into()));
    }
}
