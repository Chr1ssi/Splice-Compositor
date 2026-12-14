//! Painting a `Scene` into pixels: premultiplied RGBA (byte order R, G, B, A), `scale` physical pixels per
//! logical one.
use std::sync::atomic::{AtomicBool, Ordering};

use tiny_skia::{FillRule, FilterQuality, LineCap, Mask, Paint, Path, PathBuilder, Pattern, Pixmap, SpreadMode, Stroke, Transform};

use crate::{Align, Color, Measure, Node, Rect, Scene, Shape, text::Fonts};

/// Whether `paint` chamfers the corners it would round. The compositor sets it with the theme (a reload repaints
/// every scene), so the scene builders keep naming radii.
static CHAMFER: AtomicBool = AtomicBool::new(false);

pub fn set_shape(shape: Shape) {
    CHAMFER.store(shape == Shape::Chamfer, Ordering::Relaxed);
}

/// The scene's pixels in the shape set with `set_shape`; `None` if it is empty or absurdly large.
pub fn paint<T>(scene: &Scene<T>, fonts: &mut Fonts, scale: f32) -> Option<Pixmap> {
    let shape = if CHAMFER.load(Ordering::Relaxed) { Shape::Chamfer } else { Shape::Round };
    paint_with(scene, fonts, scale, shape)
}

/// The scene's pixels with its rounded corners drawn as `shape` says.
pub fn paint_with<T>(scene: &Scene<T>, fonts: &mut Fonts, scale: f32, shape: Shape) -> Option<Pixmap> {
    let (width, height) = pixel_size(scene.width, scene.height, scale);
    let mut pixmap = Pixmap::new(width, height)?;
    let transform = Transform::from_scale(scale, scale);
    // The current clip: for shapes as a mask, for text as physical bounds.
    let everything = (0, 0, width as i32, height as i32);
    let mut clip: Option<(Mask, crate::text::Clip)> = None;
    for node in &scene.nodes {
        let mask = clip.as_ref().map(|(mask, _)| mask);
        let bounds = clip.as_ref().map_or(everything, |(_, bounds)| *bounds);
        match node {
            Node::Rect { rect, radius, fill, border } => {
                let corner = corner_of(shape, radius.min(rect.w / 2.0).min(rect.h / 2.0).max(0.0));
                match border {
                    Some((width, color)) if *width > 0.0 && rect.w > 2.0 * width && rect.h > 2.0 * width => {
                        let inner = rect.inset(*width);
                        let inner_corner = inner_corner_of(shape, corner, *width);
                        fill_path(&mut pixmap, outlined(shape, &inner, inner_corner), *fill, FillRule::Winding, transform, mask);
                        // The ring between the outline and the inner edge, so a translucent fill and border do
                        // not add up where they would overlap.
                        let mut ring = PathBuilder::new();
                        push_outline(shape, &mut ring, rect, corner);
                        push_outline(shape, &mut ring, &inner, inner_corner);
                        if let Some(ring) = ring.finish() {
                            fill_path(&mut pixmap, Some(ring), *color, FillRule::EvenOdd, transform, mask);
                        }
                    }
                    _ => fill_path(&mut pixmap, outlined(shape, rect, corner), *fill, FillRule::Winding, transform, mask),
                }
            }
            Node::Label { rect, text, style, color, align } => {
                if color.a == 0 || text.is_empty() {
                    continue;
                }
                let text = fonts.elided(text, *style, rect.w);
                let width = fonts.width(&text, *style);
                let x = match align {
                    Align::Left => rect.x,
                    Align::Center => rect.x + (rect.w - width) / 2.0,
                };
                let top = rect.y + (rect.h - fonts.line_height(*style)) / 2.0;
                fonts.draw_line(&mut pixmap, &text, *style, *color, (x, top), scale, bounds);
            }
            Node::Paragraph { rect, text, style, color, align } => {
                if color.a > 0 && !text.is_empty() {
                    fonts.draw_paragraph(&mut pixmap, text, *style, *color, (rect.x, rect.y), (rect.w, *align), scale, bounds);
                }
            }
            Node::Arc { center, radius, width, color, start, sweep } => {
                let Some(path) = arc(*center, *radius, *start, *sweep) else { continue };
                let stroke = Stroke { width: *width, line_cap: LineCap::Round, ..Stroke::default() };
                pixmap.stroke_path(&path, &paint_of(*color), &stroke, transform, mask);
            }
            Node::RichText { rect, spans, style, color, max_lines } => {
                if color.a > 0 && !spans.is_empty() {
                    fonts.draw_rich(&mut pixmap, spans, *style, *color, (rect.x, rect.y), (rect.w, *max_lines), scale, bounds);
                }
            }
            Node::Image { rect, picture } => {
                let (pw, ph) = (picture.0.width() as f32, picture.0.height() as f32);
                let Some(area) = tiny_skia::Rect::from_xywh(rect.x, rect.y, rect.w, rect.h) else { continue };
                // Fill the rectangle and cut off what sticks out, around the middle.
                let cover = (rect.w / pw).max(rect.h / ph);
                let offset = (rect.x + (rect.w - pw * cover) / 2.0, rect.y + (rect.h - ph * cover) / 2.0);
                let place = Transform::from_translate(offset.0, offset.1).pre_scale(cover, cover);
                let shader = Pattern::new((*picture.0).as_ref(), SpreadMode::Pad, FilterQuality::Bicubic, 1.0, place);
                let paint = Paint { shader, anti_alias: true, ..Paint::default() };
                pixmap.fill_rect(area, &paint, transform, mask);
            }
            Node::Clip(area) => {
                clip = area.and_then(|area| {
                    let mut mask = Mask::new(width, height)?;
                    let path = PathBuilder::from_rect(tiny_skia::Rect::from_xywh(area.x, area.y, area.w.max(0.0), area.h.max(0.0))?);
                    mask.fill_path(&path, FillRule::Winding, false, transform);
                    let edge = |v: f32| (v * scale).round() as i32;
                    Some((mask, (edge(area.x), edge(area.y), edge(area.right()), edge(area.bottom()))))
                });
            }
        }
    }
    Some(pixmap)
}

/// The size in pixels of something `width` × `height` logical pixels large at `scale`.
pub fn pixel_size(width: f32, height: f32, scale: f32) -> (u32, u32) {
    let pixels = |logical: f32| (logical * scale).ceil().clamp(0.0, 16384.0) as u32;
    (pixels(width), pixels(height))
}

fn paint_of(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color.r, color.g, color.b, color.a);
    paint.anti_alias = true;
    paint
}

fn fill_path(pixmap: &mut Pixmap, path: Option<Path>, color: Color, rule: FillRule, transform: Transform, mask: Option<&Mask>) {
    if let Some(path) = path.filter(|_| color.a > 0) {
        pixmap.fill_path(&path, &paint_of(color), rule, transform, mask);
    }
}

/// What `shape` draws for a corner `radius`: the radius itself, or the length of the cut that stands for it.
fn corner_of(shape: Shape, radius: f32) -> f32 {
    match shape {
        Shape::Round => radius,
        Shape::Chamfer => chamfer_of(radius),
    }
}

/// The corner of the inner edge of a border `width` wide inside an outline with `corner`. A cut moves in by less
/// than the width, so the ring along it is as wide as along the straight edges: (2 - sqrt 2) × width less.
fn inner_corner_of(shape: Shape, corner: f32, width: f32) -> f32 {
    match shape {
        Shape::Round => (corner - width).max(0.0),
        Shape::Chamfer => (corner - (2.0 - std::f32::consts::SQRT_2) * width).max(0.0),
    }
}

/// The outline of `rect` with corners as `corner_of` gives them for `shape`.
fn outlined(shape: Shape, rect: &Rect, corner: f32) -> Option<Path> {
    let mut builder = PathBuilder::new();
    push_outline(shape, &mut builder, rect, corner);
    builder.finish()
}

fn push_outline(shape: Shape, builder: &mut PathBuilder, rect: &Rect, corner: f32) {
    match shape {
        Shape::Round => push_rounded(builder, rect, corner),
        Shape::Chamfer => push_chamfered(builder, rect, corner),
    }
}

/// The cut that stands for a corner `radius`. Three sizes, so that the shapes share a few cuts rather than one per
/// radius: rows and buttons 4 pixels, cards and the bar's islands 6, panels and other cards on their own 8. Radii
/// below 3 (marks, bars) stay square.
pub(crate) fn chamfer_of(radius: f32) -> f32 {
    match radius {
        r if r < 3.0 => 0.0,
        r if r < 16.0 => 4.0,
        r if r < 20.0 => 6.0,
        _ => 8.0,
    }
}

/// A rectangle with its top left and bottom right corner cut off by `cut` (at most half of a side).
fn push_chamfered(builder: &mut PathBuilder, rect: &Rect, cut: f32) {
    let (x, y, r, b) = (rect.x, rect.y, rect.right(), rect.bottom());
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let cut = cut.min(rect.w / 2.0).min(rect.h / 2.0);
    builder.move_to(x + cut, y);
    builder.line_to(r, y);
    builder.line_to(r, b - cut);
    builder.line_to(r - cut, b);
    builder.line_to(x, b);
    builder.line_to(x, y + cut);
    builder.close();
}

/// The control points of a quarter circle drawn as one cubic curve lie this far along the tangents.
const KAPPA: f32 = 0.552_284_8;

fn push_rounded(builder: &mut PathBuilder, rect: &Rect, radius: f32) {
    let (x, y, r, b) = (rect.x, rect.y, rect.right(), rect.bottom());
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let k = radius * KAPPA;
    builder.move_to(x + radius, y);
    builder.line_to(r - radius, y);
    builder.cubic_to(r - radius + k, y, r, y + radius - k, r, y + radius);
    builder.line_to(r, b - radius);
    builder.cubic_to(r, b - radius + k, r - radius + k, b, r - radius, b);
    builder.line_to(x + radius, b);
    builder.cubic_to(x + radius - k, b, x, b - radius + k, x, b - radius);
    builder.line_to(x, y + radius);
    builder.cubic_to(x, y + radius - k, x + radius - k, y, x + radius, y);
    builder.close();
}

/// A circular arc from `start` over `sweep` radians, as cubic curves of at most a quarter circle each.
fn arc((cx, cy): (f32, f32), radius: f32, start: f32, sweep: f32) -> Option<Path> {
    if radius <= 0.0 || sweep.abs() < 1e-4 {
        return None;
    }
    let segments = (sweep.abs() / std::f32::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = sweep / segments as f32;
    // Tangent length for a segment of `step` radians.
    let k = 4.0 / 3.0 * (step / 4.0).tan() * radius;
    let point = |angle: f32| (cx + radius * angle.cos(), cy + radius * angle.sin());
    let mut builder = PathBuilder::new();
    let (x, y) = point(start);
    builder.move_to(x, y);
    for segment in 0..segments {
        let a0 = start + step * segment as f32;
        let a1 = a0 + step;
        let (x0, y0) = point(a0);
        let (x1, y1) = point(a1);
        builder.cubic_to(x0 - k * a0.sin(), y0 + k * a0.cos(), x1 + k * a1.sin(), y1 - k * a1.cos(), x1, y1);
    }
    builder.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(pixmap: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let c = pixmap.pixel(x, y).expect("inside");
        [c.red(), c.green(), c.blue(), c.alpha()]
    }

    #[test]
    fn rectangles_have_their_border_inside_and_round_corners() {
        let mut scene: Scene<()> = Scene::new(40.0, 20.0);
        scene.push(Node::Rect {
            rect: Rect::new(0.0, 0.0, 40.0, 20.0),
            radius: 10.0,
            fill: Color::rgba(0, 0, 255, 255),
            border: Some((1.0, Color::rgba(255, 0, 0, 255))),
        });
        let mut fonts = Fonts::load();
        let pixmap = paint(&scene, &mut fonts, 1.0).expect("pixels");
        assert_eq!(pixel(&pixmap, 20, 10), [0, 0, 255, 255]);
        assert_eq!(pixel(&pixmap, 20, 0), [255, 0, 0, 255]);
        // The corner is cut off.
        assert_eq!(pixel(&pixmap, 0, 0)[3], 0);
        // Twice the scale: twice the pixels, same picture.
        let pixmap = paint(&scene, &mut fonts, 2.0).expect("pixels");
        assert_eq!((pixmap.width(), pixmap.height()), (80, 40));
        assert_eq!(pixel(&pixmap, 40, 20), [0, 0, 255, 255]);
    }

    #[test]
    fn chamfered_rectangles_cut_the_top_left_and_bottom_right_corner() {
        let mut scene: Scene<()> = Scene::new(40.0, 20.0);
        scene.push(Node::Rect {
            rect: Rect::new(0.0, 0.0, 40.0, 20.0),
            radius: 16.0,
            fill: Color::rgba(0, 0, 255, 255),
            border: Some((1.0, Color::rgba(255, 0, 0, 255))),
        });
        let pixmap = paint_with(&scene, &mut Fonts::load(), 1.0, Shape::Chamfer).expect("pixels");
        assert_eq!(pixel(&pixmap, 20, 10), [0, 0, 255, 255]);
        // The straight edges carry the line, also at the corners that stay square.
        assert_eq!(pixel(&pixmap, 20, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&pixmap, 39, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&pixmap, 0, 19), [255, 0, 0, 255]);
        // The cut corners show nothing (radius 10 after the clamp: a cut of 4).
        assert_eq!(pixel(&pixmap, 0, 0)[3], 0);
        assert_eq!(pixel(&pixmap, 39, 19)[3], 0);
        assert_eq!(pixel(&pixmap, 1, 1)[3], 0);
        assert_eq!(pixel(&pixmap, 5, 5), [0, 0, 255, 255]);
    }

    #[test]
    fn radii_fall_into_three_cuts() {
        assert_eq!([2.0, 3.0, 13.0, 14.0, 16.0, 18.0, 20.0, 28.0].map(chamfer_of), [0.0, 4.0, 4.0, 4.0, 6.0, 6.0, 8.0, 8.0]);
    }

    #[test]
    fn a_chamfered_border_is_as_wide_along_the_cut_as_along_the_edges() {
        // A 2 pixel border around a cut of 8, drawn 8 times as large: along the diagonal x = y the ring is
        // crossed at 45 degrees, so it spans width / sqrt 2 pixels there, against the full width at the top.
        let mut scene: Scene<()> = Scene::new(60.0, 60.0);
        let red = Color::rgba(255, 0, 0, 255);
        scene.push(Node::Rect {
            rect: Rect::new(0.0, 0.0, 60.0, 60.0),
            radius: 24.0,
            fill: Color::rgba(0, 0, 255, 255),
            border: Some((2.0, red)),
        });
        let pixmap = paint_with(&scene, &mut Fonts::load(), 8.0, Shape::Chamfer).expect("pixels");
        let red_at = |x: u32, y: u32| pixel(&pixmap, x, y)[0] > 127;
        let straight = (0..80).filter(|&y| red_at(240, y)).count() as f32;
        let diagonal = (0..120).filter(|&i| red_at(i, i)).count() as f32;
        assert_eq!(straight, 16.0);
        assert!((diagonal - straight / std::f32::consts::SQRT_2).abs() <= 1.5, "diagonal {diagonal}, straight {straight}");
    }

    #[test]
    fn small_radii_stay_square_when_chamfering() {
        let mut scene: Scene<()> = Scene::new(10.0, 10.0);
        scene.push(Node::Rect { rect: Rect::new(0.0, 0.0, 10.0, 10.0), radius: 2.0, fill: Color::rgba(0, 255, 0, 255), border: None });
        let pixmap = paint_with(&scene, &mut Fonts::load(), 1.0, Shape::Chamfer).expect("pixels");
        assert_eq!(pixel(&pixmap, 0, 0), [0, 255, 0, 255]);
        assert_eq!(pixel(&pixmap, 9, 9), [0, 255, 0, 255]);
    }

    #[test]
    fn clips_cut_shapes_and_pictures_fill_their_box() {
        let mut scene: Scene<()> = Scene::new(20.0, 10.0);
        let red = Color::rgba(255, 0, 0, 255);
        scene.push(Node::Clip(Some(Rect::new(0.0, 0.0, 10.0, 10.0))));
        scene.push(Node::Rect { rect: Rect::new(0.0, 0.0, 20.0, 10.0), radius: 0.0, fill: red, border: None });
        scene.push(Node::Clip(None));
        // A 2×1 picture (blue, green) in a square: cut to its middle, both halves show.
        let picture = crate::scene::Picture::from_rgba(2, 1, &[0, 0, 255, 255, 0, 255, 0, 255]).unwrap();
        scene.push(Node::Image { rect: Rect::new(10.0, 0.0, 10.0, 10.0), picture });
        let pixmap = paint(&scene, &mut Fonts::load(), 1.0).expect("pixels");
        assert_eq!(pixel(&pixmap, 5, 5), [255, 0, 0, 255]);
        assert_eq!(pixel(&pixmap, 10, 5)[3], 255);
        assert!(pixel(&pixmap, 11, 5)[2] > 200, "{:?}", pixel(&pixmap, 11, 5));
        assert!(pixel(&pixmap, 18, 5)[1] > 200, "{:?}", pixel(&pixmap, 18, 5));
    }

    #[test]
    fn arcs_cover_only_their_sweep() {
        let mut scene: Scene<()> = Scene::new(20.0, 20.0);
        let color = Color::rgba(255, 255, 255, 255);
        // The right half, clockwise from the top.
        let start = -std::f32::consts::FRAC_PI_2;
        scene.push(Node::Arc { center: (10.0, 10.0), radius: 8.0, width: 2.0, color, start, sweep: std::f32::consts::PI });
        let pixmap = paint(&scene, &mut Fonts::load(), 1.0).expect("pixels");
        assert!(pixel(&pixmap, 18, 10)[3] > 200, "right {:?}", pixel(&pixmap, 18, 10));
        assert_eq!(pixel(&pixmap, 1, 10)[3], 0);
    }
}
